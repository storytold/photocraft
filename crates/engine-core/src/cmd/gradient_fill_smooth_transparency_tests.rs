//! #27126: a gradient fill layer that fades out with the Smooth method follows the measured opacity curve, the
//! Gradient tool's, and still counts as the few stops the user gave it. Layer effects keep their own ramp.

use craft_psd::descriptor::{Id, Value, VersionedDescriptor};
use photocraft_color::Color;
use photocraft_doc::effects::{Effect, FxCommon, Gradient, GradientInterpolation};
use photocraft_doc::{BlendMode, Document, Fill, LayerContent};
use photocraft_io::gradient_bake::{
    bake_fill_opacity, bake_interpolation, bake_interpolation_opacity, bake_smooth_opacity, interpolation_matches, try_prepare_interpolation,
};
use serde_json::json;

use super::{CREATE, GET, LayerId, SET};
use crate::Session;

/// Where the black to transparent ramp from x 50 to x 350 was read, and what it showed there over white.
const MEASURED: [(usize, f32); 7] = [(75, 22.0), (100, 49.0), (150, 105.0), (200, 156.0), (250, 200.0), (300, 237.0), (325, 249.0)];
/// The same places on a straight ramp.
const STRAIGHT: [(usize, f32); 7] = [(75, 21.0), (100, 42.0), (150, 85.0), (200, 128.0), (250, 170.0), (300, 213.0), (325, 234.0)];

fn white(depth: u32) -> Session {
    white_of_height(depth, 20)
}

fn white_of_height(depth: u32, height: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": height, "depth": depth, "background": "white"})).unwrap();
    s.tools.foreground = [0.0, 0.0, 0.0, 1.0];
    s.tools.background = [1.0, 1.0, 1.0, 1.0];
    s
}

/// Black to transparent dragged over a white 400 x 20 document.
fn faded(depth: u32) -> (Session, LayerId) {
    let mut s = white(depth);
    let r = s.execute(CREATE, json!({"from": [50, 10], "to": [350, 10], "gradient": "Foreground to Transparent", "dither": false})).unwrap();
    (s, LayerId(r["layer"].as_u64().unwrap()))
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn fill(doc: &Document, id: LayerId) -> &Fill {
    match &doc.layer(id).unwrap().content {
        LayerContent::Fill(f) => f,
        other => panic!("not a fill layer: {other:?}"),
    }
}

fn gradient_layer(doc: &Document) -> LayerId {
    doc.layers.iter().find(|l| matches!(l.content, LayerContent::Fill(Fill::Gradient { .. }))).expect("a gradient fill layer").id
}

fn rgb_at(doc: &Document, x: i32, y: i32) -> [f32; 3] {
    let px = photocraft_compose::render(doc, photocraft_geom::Rect::new(x, y, x + 1, y + 1)).px[0];
    [px[0] * 255.0, px[1] * 255.0, px[2] * 255.0]
}

fn assert_red(doc: &Document, wanted: &[(usize, f32)], within: f32, what: &str) {
    let flat = photocraft_compose::flatten(doc);
    for (x, want) in wanted {
        let got = flat.px[10 * doc.size.width as usize + x][0] * 255.0;
        assert!((got - want).abs() <= within, "{what}: red at x {x} is {got}, want {want}");
    }
}

/// `f` as the only change of the fill layer `id`.
fn with_fill(s: &Session, id: LayerId, f: Fill) -> Document {
    let mut d = doc(s).clone();
    d.layer_mut(id).unwrap().content = LayerContent::Fill(f);
    d
}

fn record(method: &str, smoothness: f32, opacity: &[(f32, f32)], mids: &[f32]) -> GradientInterpolation {
    let mut src = GradientInterpolation::new(method, smoothness, vec![(0.0, Color::BLACK), (1.0, Color::BLACK)]);
    src.opacity_stops = opacity.to_vec();
    src.opacity_midpoints = mids.to_vec();
    src
}

/// The opacity stops a fill layer holding `src` renders after it was written to a PSD and read back.
fn read_as_a_fill_layer(src: &GradientInterpolation) -> (Vec<(f32, f32)>, GradientInterpolation) {
    let (s, id) = faded(8);
    let mut f = fill(doc(&s), id).clone();
    let Fill::Gradient { stops, opacity_stops, interpolation, .. } = &mut f else { panic!("not a gradient fill") };
    *stops = bake_interpolation(src);
    *opacity_stops = bake_interpolation_opacity(src).unwrap_or_default();
    *interpolation = Some(Box::new(src.clone()));
    let (key, data) = photocraft_io::blocks::write_fill(&f);
    match photocraft_io::blocks::parse_fill(&key, &data) {
        Some(Fill::Gradient { opacity_stops, interpolation: Some(back), .. }) => (opacity_stops, *back),
        other => panic!("the gradient lost its record: {other:?}"),
    }
}

const FADE: [(f32, f32); 2] = [(0.0, 1.0), (1.0, 0.0)];

#[test]
fn a_drawn_fade_follows_the_measured_curve_at_every_integer_depth() {
    for depth in [8, 16] {
        let (s, _) = faded(depth);
        assert_red(doc(&s), &MEASURED, 2.0, &format!("{depth}-bit"));
    }
}

#[test]
fn the_new_fill_layer_command_fades_as_measured_with_the_smooth_method() {
    // The fade runs down the page, so it needs the height it was measured with.
    let mut s = white_of_height(8, 300);
    s.tools.foreground = [1.0, 128.0 / 255.0, 0.0, 1.0];
    s.execute("layer.newFillLayer.gradient", json!({"method": "smooth"})).unwrap();
    let got = rgb_at(doc(&s), 200, 150);
    for (g, want) in got.iter().zip([255.0, 206.0, 156.0]) {
        assert!((g - want).abs() <= 2.0, "the middle of the document is {got:?}");
    }
}

#[test]
fn a_smooth_fade_read_from_a_psd_block_follows_the_same_curve() {
    let (opacity, back) = read_as_a_fill_layer(&record("smooth", 100.0, &FADE, &[]));
    assert_eq!((back.smoothness, back.opacity_stops.as_slice()), (100.0, &FADE[..]), "the record holds the file's own stops");
    let (s, id) = faded(8);
    let mut f = fill(doc(&s), id).clone();
    let Fill::Gradient { opacity_stops, interpolation, .. } = &mut f else { panic!("not a gradient fill") };
    (*opacity_stops, *interpolation) = (opacity, Some(Box::new(back)));
    assert_red(&with_fill(&s, id, f), &MEASURED, 2.0, "read from a PSD");
}

#[test]
fn the_layer_still_shows_its_own_two_opacity_stops() {
    let (mut s, id) = faded(8);
    for _ in 0..2 {
        let v = s.execute(GET, json!({"layer": id.0})).unwrap();
        assert_eq!(v["method"], "smooth", "{v}");
        let stops: Vec<(f64, f64)> = v["transparency"].as_array().unwrap().iter().map(|s| (s[0].as_f64().unwrap(), s[1].as_f64().unwrap())).collect();
        assert_eq!(stops, [(0.0, 100.0), (1.0, 0.0)], "{v}");
        // An edit of the geometry leaves both the stops and the curve alone.
        s.execute(SET, json!({"layer": id.0, "reverse": true})).unwrap();
        s.execute(SET, json!({"layer": id.0, "reverse": false})).unwrap();
        assert_red(doc(&s), &MEASURED, 2.0, "after an edit");
    }
}

#[test]
fn undo_and_redo_keep_the_curve() {
    let (mut s, id) = faded(8);
    let before = fill(doc(&s), id).clone();
    s.execute(SET, json!({"layer": id.0, "transparency": [[0, 50], [1, 0]]})).unwrap();
    assert_ne!(fill(doc(&s), id), &before);
    assert!(s.undo());
    assert_eq!(fill(doc(&s), id), &before);
    assert!(s.redo());
    assert!(s.undo());
    assert_red(doc(&s), &MEASURED, 2.0, "after undo, redo and undo");
}

#[test]
fn saving_and_reopening_keeps_method_stops_and_pixels() {
    for (mode, smoothness) in [("rgb", 0), ("rgb", 100), ("gray", 100), ("cmyk", 0)] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 400, "height": 20, "mode": mode, "background": "white"})).unwrap();
        s.tools.foreground = [0.0, 0.0, 0.0, 1.0];
        s.execute(CREATE, json!({"from": [50, 10], "to": [350, 10], "gradient": "Foreground to Transparent", "dither": false})).unwrap();
        s.execute(SET, json!({"smoothness": smoothness})).unwrap();
        let original = doc(&s);
        let native = photocraft_format::load_from_bytes(&photocraft_format::save_to_bytes(original, &Default::default()).unwrap()).unwrap();
        let psd = photocraft_io::export(original, "fade.psd", &Default::default()).unwrap();
        let psd = photocraft_io::import("fade.psd", &psd.bytes).unwrap().document;
        for (what, back) in [("pcraft", &native), ("psd", &psd)] {
            let what = format!("{mode}, Smoothness {smoothness}, {what}");
            let Fill::Gradient { opacity_stops, interpolation: Some(src), .. } = fill(back, gradient_layer(back)) else { panic!("{what}: no record") };
            assert_eq!((src.method.as_str(), src.smoothness), ("smooth", smoothness as f32), "{what}");
            assert_eq!(src.opacity_stops, FADE, "{what}");
            let Fill::Gradient { opacity_stops: rendered, .. } = fill(original, gradient_layer(original)) else { panic!("not a gradient fill") };
            assert_eq!(opacity_stops, rendered, "{what}: the baked ramp comes back sample for sample");
            // Without the pixels a PSD brings along, so the layer is drawn from its stops.
            let mut drawn = back.clone();
            drawn.layer_mut(gradient_layer(back)).unwrap().fill_cache = None;
            for x in [75, 150, 200, 300] {
                let (a, b) = (rgb_at(&drawn, x, 10), rgb_at(original, x, 10));
                assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 1.0), "{what}: x {x} is {a:?}, was {b:?}");
            }
        }
    }
}

/// A layer saved before the curve existed holds the straight ramp in its file; opening it must not redraw it.
#[test]
fn a_layer_saved_with_the_straight_ramp_keeps_it_until_its_gradient_is_edited() {
    let (s, id) = faded(8);
    let mut old = fill(doc(&s), id).clone();
    let Fill::Gradient { opacity_stops, interpolation: Some(src), stops, .. } = &mut old else { panic!("not a gradient fill") };
    *opacity_stops = bake_interpolation_opacity(src).unwrap();
    assert!(interpolation_matches(src, stops, opacity_stops), "a save must still find the record it belongs to");
    let saved = with_fill(&s, id, old.clone());
    let back = photocraft_format::load_from_bytes(&photocraft_format::save_to_bytes(&saved, &Default::default()).unwrap()).unwrap();
    assert_eq!(fill(&back, id), &old);
    assert_red(&back, &STRAIGHT, 1.0, "as it was saved");
    let mut s = crate::session();
    s.add_document(back, None);
    s.execute(SET, json!({"layer": id.0, "reverse": true})).unwrap();
    s.execute(SET, json!({"layer": id.0, "reverse": false})).unwrap();
    assert_red(doc(&s), &STRAIGHT, 1.0, "a change of the geometry");
    s.execute(SET, json!({"layer": id.0, "transparency": [[0, 100], [0.5, 60], [1, 0]]})).unwrap();
    s.execute(SET, json!({"layer": id.0, "transparency": [[0, 100], [1, 0]]})).unwrap();
    assert_red(doc(&s), &MEASURED, 2.0, "a change of the gradient");
}

/// A document saved before the curve existed holds the straight ramp beside the file's own block. Without an edit an export
/// writes that block as it came, with the entries PhotoCraft doesn't know.
#[test]
fn an_older_document_exports_its_own_fill_block_until_the_gradient_is_edited() {
    let (mut s, id) = faded(8);
    let (key, data) = photocraft_io::blocks::write_fill(fill(doc(&s), id));
    let mut block = VersionedDescriptor::from_bytes(&data).unwrap();
    block.descriptor.items.push((Id::new("notKnownHere"), Value::Integer(7)));
    let data = block.to_bytes();
    let mut old = photocraft_io::blocks::parse_fill(&key, &data).unwrap();
    let Fill::Gradient { opacity_stops, interpolation: Some(src), .. } = &mut old else { panic!("not a gradient fill") };
    *opacity_stops = bake_interpolation_opacity(src).unwrap();
    s.edit("As an older version saved it", |d, _| {
        let layer = d.layer_mut(id).unwrap();
        layer.content = LayerContent::Fill(old);
        layer.psd_blocks.push((key, std::sync::Arc::new(data.clone())));
        Ok(())
    })
    .unwrap();
    let exported = |s: &Session| {
        let psd = photocraft_io::export(doc(s), "old.psd", &Default::default()).unwrap();
        let back = photocraft_io::import("old.psd", &psd.bytes).unwrap().document;
        let layer = back.layer(gradient_layer(&back)).unwrap();
        layer.psd_blocks.iter().find(|(k, _)| *k == key).expect("a fill block").1.to_vec()
    };
    // The file pads a block to an even length.
    assert!(exported(&s).starts_with(&data), "the block is written as it came");
    s.execute(SET, json!({"layer": id.0, "reverse": true})).unwrap();
    assert!(!exported(&s).starts_with(&data), "an edited gradient gets a new block");
}

/// Two opacity stops at one place are a hard edge: neither the samples of the curve nor a save softens it.
#[test]
fn a_hard_transparency_edge_stays_hard_and_the_fades_beside_it_follow_the_curve() {
    let saw = [(0.0, 1.0), (0.5, 0.0), (0.5, 1.0), (1.0, 0.0)];
    for smoothness in [0, 100] {
        let (mut s, id) = faded(8);
        s.execute(SET, json!({"layer": id.0, "smoothness": smoothness, "transparency": [[0, 100], [0.5, 0], [0.5, 100], [1, 0]]})).unwrap();
        assert_red(doc(&s), &[(125, 156.0), (200, 255.0), (201, 1.0), (275, 156.0)], 2.0, &format!("Smoothness {smoothness}"));
        let Fill::Gradient { stops, opacity_stops, interpolation: Some(src), .. } = fill(doc(&s), id) else { panic!("no record") };
        assert_eq!(src.opacity_stops, saw);
        assert!(interpolation_matches(src, stops, opacity_stops), "a save would drop the record");
        assert!(try_prepare_interpolation(src, stops, opacity_stops, usize::MAX).unwrap().matches(), "a mode change would drop the record");
        let (read, _) = read_as_a_fill_layer(src);
        assert!(read.windows(2).any(|w| w == [(0.5, 0.0), (0.5, 1.0)]), "read from a PSD: {read:?}");
    }
}

/// The curve is sampled at 97 places. A stop between two of them keeps its opacity, and so does a band that every sample
/// passes over, whose layer would come back opaque.
#[test]
fn a_transparent_band_between_two_samples_of_the_curve_stays() {
    let dip = [(0.0, 1.0), (0.005, 0.0), (0.01, 1.0), (1.0, 1.0)];
    let band = [(0.0, 1.0), (0.002, 1.0), (0.002, 0.0), (0.008, 0.0), (0.008, 1.0), (1.0, 1.0)];
    for (what, opacity) in [("a dip", &dip[..]), ("a hard band", &band[..])] {
        for smoothness in [0.0, 100.0] {
            let src = record("smooth", smoothness, opacity, &[]);
            let drawn = bake_fill_opacity(&src).unwrap();
            assert!(interpolation_matches(&src, &bake_interpolation(&src), &drawn), "{what}, Smoothness {smoothness}: a save would drop the record");
            let (read, _) = read_as_a_fill_layer(&src);
            for (when, stops) in [("drawn", drawn), ("read from a PSD", read)] {
                let after = stops.partition_point(|s| s.0 < 0.005);
                let clear = after > 0 && stops.get(after - 1..=after).is_some_and(|beside| beside.iter().any(|s| s.1 < 1e-3));
                assert!(clear, "{what}, Smoothness {smoothness}, {when}: {:?}", stops.get(..8));
            }
        }
    }
}

#[test]
fn other_opacities_and_more_stops_use_the_gradient_tools_curve() {
    let three = [(0.0, 1.0), (0.4, 0.2), (1.0, 0.7)];
    let partial = [(0.1, 0.8), (0.9, 0.3)];
    for stops in [&three[..], &partial[..], &FADE[..]] {
        for smoothness in [0.0, 40.0, 100.0] {
            let (baked, _) = read_as_a_fill_layer(&record("smooth", smoothness, stops, &[]));
            let tool = bake_smooth_opacity(stops.to_vec(), &vec![0.5; stops.len() - 1]);
            // Beside the tool's samples there are the stops between them. A PSD holds locations in 1/4096 steps.
            let has = |at: &(f32, f32), within: f32| baked.iter().any(|b| (b.0 - at.0).abs() < within && (b.1 - at.1).abs() < 2e-3);
            assert!(tool.iter().all(|at| has(at, 1e-6)) && stops.iter().all(|at| has(at, 2e-4)), "{stops:?}, Smoothness {smoothness}: {baked:?}");
            let between = stops.iter().filter(|at| tool.iter().all(|t| (t.0 - at.0).abs() > 1e-6)).count();
            assert_eq!(baked.len(), tool.len() + between, "{stops:?}, Smoothness {smoothness}");
        }
    }
}

#[test]
fn opacity_midpoints_off_the_middle_and_the_other_methods_keep_their_ramp() {
    let smooth_mids = record("smooth", 100.0, &FADE, &[0.25]);
    let mut cases = vec![smooth_mids];
    for method in ["classic", "perceptual", "linear"] {
        for smoothness in [50.0, 100.0] {
            cases.push(record(method, smoothness, &FADE, &[]));
        }
    }
    for src in cases {
        let (baked, back) = read_as_a_fill_layer(&src);
        assert_eq!(back.method, src.method);
        assert_eq!(Some(baked), bake_interpolation_opacity(&back), "{} at {} %, midpoints {:?}", src.method, src.smoothness, src.opacity_midpoints);
    }
    // In numbers: Classic and Stripes without Smoothness fade in a straight line. A PSD has no Stripes.
    for method in ["classic", "stripes"] {
        let (mut s, id) = faded(8);
        s.execute(SET, json!({"layer": id.0, "method": method, "smoothness": 0})).unwrap();
        assert_red(doc(&s), &STRAIGHT, 1.0, method);
    }
}

#[test]
fn a_smooth_gradient_without_opacity_stops_stays_opaque() {
    let mut s = white(8);
    s.execute(CREATE, json!({"from": [50, 10], "to": [350, 10], "stops": [[0, "#000000"], [1, "#ffffff"]], "dither": false})).unwrap();
    let Fill::Gradient { opacity_stops, .. } = fill(doc(&s), gradient_layer(doc(&s))) else { panic!("not a gradient fill") };
    assert!(opacity_stops.is_empty(), "{opacity_stops:?}");
}

/// A PSD holds a fill layer with a vector mask as the fill's block beside the path, which opens as a shape. The fade
/// stays; the fill a shape stores itself keeps the shared ramp.
#[test]
fn a_vector_mask_keeps_the_fade_through_a_psd_and_a_shapes_own_fill_its_ramp() {
    let (s, id) = faded(8);
    let gradient = fill(doc(&s), id);
    let opacity = |f: Option<&Fill>| match f {
        Some(Fill::Gradient { opacity_stops, interpolation: Some(src), .. }) => (opacity_stops.clone(), bake_interpolation_opacity(src).unwrap()),
        other => panic!("no recorded gradient: {other:?}"),
    };
    let (curve, straight) = opacity(Some(gradient));
    assert_ne!(curve, straight);
    let mut masked = doc(&s).clone();
    let path = photocraft_doc::Path::new(vec![photocraft_doc::Subpath::polygon(&[(20.0, 2.0), (380.0, 2.0), (380.0, 18.0), (20.0, 18.0)])]);
    masked.layer_mut(id).unwrap().vector_mask = Some(photocraft_doc::VectorMask::new(path));
    let psd = photocraft_io::export(&masked, "masked.psd", &Default::default()).unwrap();
    let back = photocraft_io::import("masked.psd", &psd.bytes).unwrap().document;
    let shape = back.layers.iter().find_map(|l| if let LayerContent::Shape(shape) = &l.content { Some(shape) } else { None });
    assert_eq!(opacity(shape.expect("opens as a shape").fill.as_ref()).0, curve);
    let through = |fill: &Fill| photocraft_io::vector_map::fill_from_vscg(&photocraft_io::vector_map::vscg_bytes(fill)).unwrap();
    let mut own = gradient.clone();
    let Fill::Gradient { opacity_stops, .. } = &mut own else { panic!("not a gradient") };
    *opacity_stops = straight.clone();
    assert_eq!(opacity(Some(&through(&own))).0, straight);
    // The masked layer's fill pasted into such a shape: its record would come back with the straight ramp.
    let Fill::Gradient { opacity_stops, interpolation, .. } = through(gradient) else { panic!("not a gradient") };
    let same = |(a, b): (&(f32, f32), &(f32, f32))| (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3;
    assert!(interpolation.is_none() && opacity_stops.len() == curve.len() && opacity_stops.iter().zip(&curve).all(same), "{opacity_stops:?}");
}

/// A gradient's record brings a fade back that depends on where the file holds the fill: a fill layer's curve beside the
/// path of a shape without a block of its own, such as a drawn one, and the shared ramp in a shape's own block. A fill
/// pasted with the other fade is saved as its stops, and one that is the same all along keeps its record in both places.
#[test]
fn a_fill_pasted_into_a_shape_keeps_its_fade_through_a_psd() {
    let flat = [(0.0, 0.6), (1.0, 0.6)];
    let at = |stops: &[(f32, f32)], t: f32| {
        let k = stops.partition_point(|s| s.0 < t).clamp(1, stops.len() - 1);
        let ((a, from), (b, to)) = (stops[k - 1], stops[k]);
        from + (to - from) * ((t - a) / (b - a).max(1e-6)).clamp(0.0, 1.0)
    };
    // The opacity stops, whether the fill has a fill layer's curve, and where the record stays: beside the path, in the shape's own block.
    for (opacity, curve, beside, own) in [(FADE, false, false, true), (FADE, true, true, false), (flat, false, true, true), (flat, true, true, true)] {
        let src = record("smooth", 100.0, &opacity, &[]);
        let (mut s, id) = faded(8);
        let mut pasted = fill(doc(&s), id).clone();
        let want = if curve { bake_fill_opacity(&src) } else { bake_interpolation_opacity(&src) }.unwrap();
        let Fill::Gradient { stops, opacity_stops, interpolation, .. } = &mut pasted else { panic!("not a gradient fill") };
        (*stops, *opacity_stops, *interpolation) = (bake_interpolation(&src), want.clone(), Some(Box::new(src)));
        let own_block = photocraft_io::vector_map::fill_from_vscg(&photocraft_io::vector_map::vscg_bytes(&pasted)).unwrap();
        s.path_fill_clipboard = Some(pasted);
        s.execute("shape.create", json!({"kind": "rect", "rect": [20, 2, 380, 18]})).unwrap();
        s.execute("path.style.pasteFill", json!({})).unwrap();
        let psd = photocraft_io::export(doc(&s), "drawn.psd", &Default::default()).unwrap();
        let back = photocraft_io::import("drawn.psd", &psd.bytes).unwrap().document;
        let shape = back.layers.iter().find_map(|l| if let LayerContent::Shape(shape) = &l.content { shape.fill.clone() } else { None });
        for (place, read, kept) in [("beside the path", shape.expect("the shape comes back"), beside), ("own block", own_block, own)] {
            let Fill::Gradient { opacity_stops, interpolation, .. } = read else { panic!("not a gradient: {read:?}") };
            assert_eq!(interpolation.is_some(), kept, "{place}, {opacity:?}, fill layer's curve: {curve}");
            for t in (0..=50).map(|k| k as f32 / 50.0) {
                let (got, want) = (at(&opacity_stops, t), at(&want, t));
                assert!((got - want).abs() < 2e-3, "{place}, {opacity:?}, fill layer's curve: {curve}: {got} at {t}, was {want}");
            }
        }
    }
}

/// A white layer with the overlay `src`, drawn with the opacity stops `opacity`, written to a PSD and read back.
fn overlay_through_a_psd(src: &GradientInterpolation, opacity: Vec<(f32, f32)>) -> Document {
    let mut s = white(8);
    s.edit("overlay", |doc, _| {
        let gradient = Gradient { stops: bake_interpolation(src), opacity_stops: opacity, angle: 0.0, ..Gradient::default() };
        let mut layer = photocraft_doc::Layer::raster("overlay", doc.pixel_format());
        layer.surface_mut().unwrap().fill_rect(doc.bounds(), &[1.0; 4]);
        layer.effects.items =
            vec![Effect::GradientOverlay { common: FxCommon::new(BlendMode::Normal, 1.0), gradient, dither: false, interpolation: Some(src.clone()) }];
        doc.layers.push(layer);
        Ok(())
    })
    .unwrap();
    let psd = photocraft_io::export(doc(&s), "overlay.psd", &Default::default()).unwrap();
    photocraft_io::import("overlay.psd", &psd.bytes).unwrap().document
}

/// The record of an overlay brings the shared ramp back, so an overlay given a fill layer's curve is saved with its stops.
#[test]
fn an_overlay_with_a_fill_layers_curve_is_saved_with_its_stops() {
    let src = record("smooth", 0.0, &FADE, &[]);
    let curve = bake_fill_opacity(&src).unwrap();
    let back = overlay_through_a_psd(&src, curve.clone());
    let effect = back.layers.iter().flat_map(|l| &l.effects.items).next().expect("the overlay comes back");
    let Effect::GradientOverlay { gradient, .. } = effect else { panic!("not an overlay: {effect:?}") };
    let same = |(a, b): (&(f32, f32), &(f32, f32))| (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3;
    assert!(gradient.opacity_stops.len() == curve.len() && gradient.opacity_stops.iter().zip(&curve).all(same), "{:?}", gradient.opacity_stops);
}

#[test]
fn a_gradient_overlay_keeps_its_ramp_through_a_psd() {
    for smoothness in [0.0, 100.0] {
        let src = record("smooth", smoothness, &FADE, &[]);
        let back = overlay_through_a_psd(&src, bake_interpolation_opacity(&src).unwrap());
        let effect = back.layers.iter().flat_map(|l| &l.effects.items).next().expect("the overlay comes back");
        let Effect::GradientOverlay { gradient, interpolation: Some(kept), .. } = effect else { panic!("no record: {effect:?}") };
        assert_eq!((kept.method.as_str(), kept.smoothness), ("smooth", smoothness));
        assert_eq!(Some(&gradient.opacity_stops), bake_interpolation_opacity(&src).as_ref());
        if smoothness == 0.0 {
            assert_eq!(gradient.opacity_stops, FADE, "a straight ramp, as before");
            assert_red(&back, &[(100, 64.0), (200, 128.0), (300, 192.0)], 1.0, "the overlay's pixels");
        }
    }
}

/// The colour mode conversion compares a layer with its record through a second, allocation-free bake.
#[test]
fn both_ways_of_matching_a_record_accept_the_curve_and_nothing_else() {
    for smoothness in [0.0, 100.0] {
        for (stops, mids) in [(&FADE[..], &[][..]), (&[(0.0, 1.0), (0.5, 0.25), (1.0, 0.75)][..], &[0.5, 0.5][..]), (&[(0.0, 0.5), (1.0, 0.5)][..], &[][..])] {
            let src = record("smooth", smoothness, stops, mids);
            let colours = bake_interpolation(&src);
            let curve = bake_fill_opacity(&src).unwrap();
            let shared = bake_interpolation_opacity(&src).unwrap();
            let mut other = curve.clone();
            other[0].1 = 0.9;
            for (opacity, matches) in [(&curve, true), (&shared, true), (&other, false)] {
                assert_eq!(interpolation_matches(&src, &colours, opacity), matches, "{stops:?}, Smoothness {smoothness}");
                let prepared = try_prepare_interpolation(&src, &colours, opacity, usize::MAX).unwrap();
                assert_eq!(prepared.matches(), matches, "prepared: {stops:?}, Smoothness {smoothness}");
            }
        }
    }
    // A midpoint off the middle has no measured curve, so the Smooth one doesn't belong to such a record.
    let src = record("smooth", 100.0, &FADE, &[0.25]);
    let curve = bake_smooth_opacity(FADE.to_vec(), &[0.25]);
    assert!(!interpolation_matches(&src, &bake_interpolation(&src), &curve));
    assert!(!try_prepare_interpolation(&src, &bake_interpolation(&src), &curve, usize::MAX).unwrap().matches());
}

/// A PSD holds a midpoint in whole percent. The curve is chosen by that one, so a save leaves the fade as it was.
#[test]
fn a_midpoint_between_two_percent_keeps_its_curve_through_a_psd() {
    for (mid, halfway) in [(0.494, false), (0.496, true), (0.502, true), (0.506, false)] {
        let src = record("smooth", 100.0, &FADE, &[mid]);
        let before = bake_fill_opacity(&src).unwrap();
        assert_eq!(before != bake_interpolation_opacity(&src).unwrap(), halfway, "midpoint {mid}");
        assert!(interpolation_matches(&src, &bake_interpolation(&src), &before), "midpoint {mid}: a save would drop the record");
        let (after, _) = read_as_a_fill_layer(&src);
        let near = |(a, b): (&(f32, f32), &(f32, f32))| a.0 == b.0 && (a.1 - b.1).abs() < 0.01;
        assert!(before.len() == after.len() && before.iter().zip(&after).all(near), "midpoint {mid}: {before:?} became {after:?}");
    }
}

#[test]
fn converting_the_document_mode_keeps_the_record_and_the_fade() {
    let (mut s, id) = faded(8);
    let Fill::Gradient { opacity_stops: before, .. } = fill(doc(&s), id).clone() else { panic!("not a gradient fill") };
    s.execute("image.mode.cmyk", json!({})).unwrap();
    let Fill::Gradient { opacity_stops, stops, interpolation: Some(src), .. } = fill(doc(&s), id) else { panic!("the record is gone") };
    assert_eq!(opacity_stops, &before);
    assert!(interpolation_matches(src, stops, opacity_stops), "a save would drop the record");
    assert_eq!(s.execute(GET, json!({"layer": id.0})).unwrap()["method"], "smooth");
}
