//! The Levels eyedroppers in CMYK and Lab documents (#25748), through the `eyedropper` param of
//! `image.adjustments.levels`.
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Adjustment, Document, Layer, LayerContent};
use photocraft_engine::{Session, adjust_params};
use photocraft_geom::Size;
use photocraft_raster::Surface;
use serde_json::{Value, json};

/// A one-layer document of `mode` whose every pixel stores `values` (inks, or stored L, a, b).
fn session(mode: ColorMode, depth: SampleType, values: &[f32]) -> Session {
    let mut doc = Document::new("Levels eyedroppers", Size::new(16, 16), mode, depth);
    let mut pixels = Surface::new(PixelFormat::new(mode, depth, true));
    let mut stored = values.to_vec();
    stored.push(1.0);
    pixels.fill_rect(doc.bounds(), &stored);
    let layer = Layer::new("Pixels", LayerContent::Raster(pixels));
    let id = layer.id;
    doc.layers.push(layer);
    let mut s = Session::new();
    s.add_document(doc, None);
    s.select_layer(id).unwrap();
    s
}

fn pick(point: &str) -> Value {
    json!({"eyedropper": {"point": point, "at": [8, 8]}})
}

/// The Levels the command's eyedropper resolves to: `[row; 3]` and the black ink row.
fn rows(s: &Session, point: &str) -> ([photocraft_doc::adjust::LevelsChannel; 3], photocraft_doc::adjust::LevelsChannel) {
    match adjust_params::eyedropper_from_params(s, "levels", &pick(point)).unwrap() {
        Some(Adjustment::Levels { per_channel, black, .. }) => (per_channel, black),
        other => panic!("not Levels: {other:?}"),
    }
}

fn pixel(s: &mut Session) -> [f32; 3] {
    let v = s.execute("document.pixel", json!({"x": 8, "y": 8})).unwrap();
    let a: Vec<f32> = v.as_array().unwrap().iter().map(|c| c.as_f64().unwrap() as f32).collect();
    [a[0], a[1], a[2]]
}

fn spread(c: [f32; 3]) -> f32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

/// The values the layer stores at the sampled pixel (inks, or stored L, a, b), without alpha.
fn stored(s: &Session) -> Vec<f32> {
    let LayerContent::Raster(pixels) = &s.active().unwrap().doc.layers[0].content else { panic!("not a pixel layer") };
    let mut values = pixels.pixel(8, 8);
    values.pop();
    values
}

/// Inks no separation of a display colour gives (light colour inks under heavy black), so rows
/// read from the display colour instead of the document's inks would miss them.
const INKS: [f32; 4] = [0.2, 0.4, 0.6, 0.5];

/// One level of the ink brightness scale, for values that pass through an integer channel.
const LEVEL: f32 = 1.0 / 255.0;

#[test]
fn cmyk_black_and_white_points_take_the_colour_ink_rows_from_the_sampled_inks() {
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let s = session(ColorMode::Cmyk, depth, &INKS);
        let (white, white_key) = rows(&s, "white");
        let (black, black_key) = rows(&s, "black");
        for (i, ink) in INKS.iter().take(3).enumerate() {
            assert!((white[i].in_white - (1.0 - ink)).abs() <= LEVEL, "{depth:?} ink {i}: input white {} for ink {ink}", white[i].in_white);
            assert!((black[i].in_black - (1.0 - ink)).abs() <= LEVEL, "{depth:?} ink {i}: input black {} for ink {ink}", black[i].in_black);
        }
        assert_eq!((white_key, black_key), Default::default(), "{depth:?}: the black ink row stays");
    }
}

/// The command applies the pick: the picked colour gets lighter at the white point and darker at
/// the black point.
#[test]
fn cmyk_white_point_lightens_the_sample_and_black_point_darkens_it() {
    for (point, lighter) in [("white", true), ("black", false)] {
        let mut s = session(ColorMode::Cmyk, SampleType::U8, &INKS);
        let before = pixel(&mut s);
        s.execute("image.adjustments.levels", pick(point)).unwrap();
        let after = pixel(&mut s);
        assert!(after.iter().zip(before).all(|(after, before)| if lighter { *after > before } else { *after < before }), "{point}: {before:?} -> {after:?}");
    }
}

#[test]
fn cmyk_gray_point_moves_the_colour_ink_midtones_and_removes_the_cast() {
    let mut s = session(ColorMode::Cmyk, SampleType::U8, &[0.2, 0.4, 0.6, 0.1]);
    let (colour, key) = rows(&s, "gray");
    assert!(colour.iter().any(|row| (row.gamma - 1.0).abs() > 0.05), "the colour ink gammas move: {colour:?}");
    assert_eq!(key, Default::default(), "the black ink row stays");
    assert!(colour.iter().all(|row| row.in_black == 0.0 && row.in_white == 1.0), "the input ends stay: {colour:?}");
    let before = pixel(&mut s);
    s.execute("image.adjustments.levels", pick("gray")).unwrap();
    let after = pixel(&mut s);
    assert!(spread(after) < spread(before) / 2.0, "the cast shrinks: {before:?} -> {after:?}");
}

/// The CMYK points set the cyan, magenta and yellow rows only: a pick on a target with just the black
/// ink would change nothing, so it is refused; one that includes a colour ink goes through.
#[test]
fn cmyk_pick_on_the_black_ink_target_is_refused() {
    for point in ["black", "gray", "white"] {
        let mut s = session(ColorMode::Cmyk, SampleType::U8, &INKS);
        let before = s.active().unwrap().doc.clone();
        let p = json!({"target": {"color": 3}, "eyedropper": {"point": point, "at": [8, 8]}});
        let error = s.execute("image.adjustments.levels", p).unwrap_err().to_string();
        assert!(error.contains("cyan, magenta and yellow"), "{point}: {error}");
        assert_eq!(s.active().unwrap().doc.layers, before.layers, "{point}: a refused pick changes nothing");
    }
    let mut s = session(ColorMode::Cmyk, SampleType::U8, &INKS);
    let before = stored(&s);
    let p = json!({"target": {"colors": [0, 3]}, "eyedropper": {"point": "white", "at": [8, 8]}});
    s.execute("image.adjustments.levels", p).unwrap();
    assert!(stored(&s)[0] < before[0], "the cyan ink lightens: {before:?} -> {:?}", stored(&s));
}

/// A refused pick leaves a floating selection floating: no drop, so no Move step in History.
#[test]
fn a_refused_pick_leaves_a_floating_selection_floating() {
    let cases = [
        (ColorMode::Cmyk, INKS.to_vec(), json!({"target": {"color": 3}, "eyedropper": {"point": "white", "at": [8, 8]}})),
        (ColorMode::Lab, LAB.to_vec(), json!({"target": {"color": 1}, "eyedropper": {"point": "white", "at": [8, 8]}})),
        (ColorMode::Lab, LAB.to_vec(), json!({"eyedropper": {"point": "gray", "at": [8, 8]}})),
    ];
    for (mode, values, p) in cases {
        let mut s = session(mode, SampleType::U8, &values);
        s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
        s.execute("select.float", json!({"dx": 1})).unwrap();
        let (steps, revision) = (s.active().unwrap().history.past_len(), s.active().unwrap().revision);
        s.execute("image.adjustments.levels", p.clone()).unwrap_err();
        let st = s.active().unwrap();
        assert_eq!((st.history.past_len(), st.revision), (steps, revision), "{mode:?} {p}: nothing dropped, no step");
    }
}

/// Stored Lab values with a and b away from neutral, so a pick that moved them would show.
const LAB: [f32; 3] = [0.4, 0.6, 0.3];

/// Measured: the Lab black and white points move the Lightness row alone, so the picked colour
/// goes to full or no Lightness and the a and b rows stay as they were.
#[test]
fn lab_black_and_white_points_move_the_lightness_row_only() {
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let ((white, _), (black, _)) = (rows(&session(ColorMode::Lab, depth, &LAB), "white"), rows(&session(ColorMode::Lab, depth, &LAB), "black"));
        assert!((white[0].in_white - LAB[0]).abs() <= LEVEL, "{depth:?}: input white {} for {}", white[0].in_white, LAB[0]);
        assert!((black[0].in_black - LAB[0]).abs() <= LEVEL, "{depth:?}: input black {} for {}", black[0].in_black, LAB[0]);
        for row in 1..3 {
            assert_eq!((&white[row], &black[row]), (&Default::default(), &Default::default()), "{depth:?}: row {row} stays");
        }
        for (point, lighter) in [("white", true), ("black", false)] {
            let mut s = session(ColorMode::Lab, depth, &LAB);
            let before = stored(&s);
            s.execute("image.adjustments.levels", pick(point)).unwrap();
            let after = stored(&s);
            assert!(if lighter { after[0] > 0.9 } else { after[0] < 0.1 }, "{depth:?} {point}: Lightness {} -> {}", before[0], after[0]);
        }
    }
}

#[test]
fn lab_gray_point_is_refused_and_changes_nothing() {
    let mut s = session(ColorMode::Lab, SampleType::U8, &LAB);
    let before = s.active().unwrap().doc.clone();
    for eyedropper in [json!({"point": "gray", "at": [8, 8]}), json!({"point": "gray", "color": [0.4, 0.5, 0.6]})] {
        let error = s.execute("image.adjustments.levels", json!({"eyedropper": eyedropper})).unwrap_err().to_string();
        assert!(error.contains("Lab"), "{error}");
    }
    assert_eq!(s.active().unwrap().doc.layers, before.layers);
}

/// A given `color` has no inks of its own: it is taken into the rows' space instead of refused.
#[test]
fn a_given_colour_sets_the_rows_in_cmyk_and_lab() {
    for (mode, values) in [(ColorMode::Cmyk, vec![0.0; 4]), (ColorMode::Lab, vec![1.0, 0.5, 0.5])] {
        let s = session(mode, SampleType::U8, &values);
        let p = json!({"eyedropper": {"point": "white", "color": [0.5, 0.6, 0.7]}});
        let Some(Adjustment::Levels { per_channel, .. }) = adjust_params::eyedropper_from_params(&s, "levels", &p).unwrap() else { panic!("not Levels") };
        assert!(per_channel[0].in_white < 0.95, "{mode:?}: {per_channel:?}");
    }
}

/// A pick on a Lab colour-component target moves Lightness when the target has it, on top of the
/// Levels the same call gives for it, and is refused when the target leaves Lightness out.
#[test]
fn lab_pick_on_a_colour_component_target_moves_lightness_or_is_refused() {
    let out_black = 64.0 / 255.0;
    // Lightness alone: the top-level record is its row, with `gray` over it. With b: the top-level
    // record is the set's combined one, applied once, and Lightness takes the pick on a row of its own.
    for settings in [
        json!({"target": {"color": 0}, "outBlack": 64}),
        json!({"target": {"color": 0}, "gray": {"outBlack": 64}}),
        json!({"target": {"colors": [0, 2]}, "outBlack": 64}),
    ] {
        let mut s = session(ColorMode::Lab, SampleType::U8, &LAB);
        let before = stored(&s);
        let target = settings["target"].clone();
        let mut p = settings;
        p["eyedropper"] = json!({"point": "black", "at": [8, 8]});
        s.execute("image.adjustments.levels", p).unwrap();
        let after = stored(&s);
        assert!((after[0] - out_black).abs() <= 2.0 * LEVEL, "{target}: the sampled Lightness {} lands on the output black, got {}", before[0], after[0]);
        assert!((after[1] - before[1]).abs() <= LEVEL, "{target}: a is outside the target: {before:?} -> {after:?}");
    }
    for component in [1, 2] {
        let mut s = session(ColorMode::Lab, SampleType::U8, &LAB);
        let before = s.active().unwrap().doc.clone();
        let p = json!({"target": {"color": component}, "eyedropper": {"point": "white", "at": [8, 8]}});
        let error = s.execute("image.adjustments.levels", p).unwrap_err().to_string();
        assert!(error.contains("Lightness"), "component {component}: {error}");
        assert_eq!(s.active().unwrap().doc.layers, before.layers, "component {component}: a refused pick changes nothing");
    }
}
