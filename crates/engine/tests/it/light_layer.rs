//! The Light adjustment layer through the commands (#6543): Layer › New Adjustment Layer › Light
//! makes a live layer in 8 and 16-bit RGB, a Brightness/Contrast layer where the document can't
//! hold one, `layer.setAdjustment` edits it, and mode changes convert it.

use photocraft_doc::{Adjustment, LayerContent};
use photocraft_engine::{EngineError, Session};
use serde_json::{Value, json};

const CREATE: &str = "layer.newAdjustmentLayer.light";

/// A 128 x 96 document: a dark left half and a light right one, each of two tones.
fn halves(mode: &str, depth: u32) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 128, "height": 96, "mode": mode, "depth": depth})).unwrap();
    for (x, y, w, h, color) in [(0, 0, 64, 96, "#1e1e1e"), (16, 24, 32, 48, "#303030"), (64, 0, 64, 96, "#c8c8c8"), (80, 24, 32, 48, "#b4b4b4")] {
        s.execute("select.rect", json!({"x": x, "y": y, "width": w, "height": h})).unwrap();
        s.execute("edit.fill", json!({"color": color})).unwrap();
    }
    s.execute("select.deselect", json!({})).unwrap();
    s
}

const DARK: (i32, i32) = (32, 48);
const LIGHT: (i32, i32) = (96, 48);

fn red(s: &Session, (x, y): (i32, i32)) -> f32 {
    photocraft_compose::flatten(&s.active().unwrap().doc).get(x, y)[0]
}

fn active(s: &Session) -> &photocraft_doc::Layer {
    let state = s.active().unwrap();
    state.doc.layer(state.active_layer.unwrap()).unwrap()
}

fn adjustment(s: &Session) -> &Adjustment {
    match &active(s).content {
        LayerContent::Adjustment(a) => a,
        other => panic!("not an adjustment layer: {other:?}"),
    }
}

fn light(v: [f32; 6]) -> Adjustment {
    Adjustment::Light { exposure: v[0], contrast: v[1], highlights: v[2], shadows: v[3], whites: v[4], blacks: v[5] }
}

/// (dark half, light half) with these settings, less what they were without the layer.
fn moved(p: Value) -> (f32, f32) {
    let mut s = halves("rgb", 8);
    let before = (red(&s, DARK), red(&s, LIGHT));
    s.execute(CREATE, p).unwrap();
    (red(&s, DARK) - before.0, red(&s, LIGHT) - before.1)
}

#[test]
fn each_setting_moves_its_part_of_the_picture() {
    let (dark, bright) = moved(json!({"exposure": 1}));
    assert!(dark > 0.0 && bright > 0.0, "Exposure lifts everything: {dark} {bright}");
    let (dark, bright) = moved(json!({"contrast": 60}));
    assert!(dark < 0.0 && bright > 0.0, "Contrast parts dark and light: {dark} {bright}");
    let (dark, bright) = moved(json!({"shadows": 80}));
    assert!(dark > 0.03 && bright.abs() < dark / 2.0, "Shadows lifts the dark half: {dark} {bright}");
    let (dark, bright) = moved(json!({"highlights": -80}));
    assert!(bright < -0.03 && dark.abs() < -bright / 2.0, "Highlights lowers the light half: {dark} {bright}");
    let (dark, bright) = moved(json!({"blacks": -80}));
    assert!(dark < 0.0 && dark < bright, "Blacks lowers the dark half most: {dark} {bright}");
    let (dark, bright) = moved(json!({"whites": 80}));
    assert!(bright > 0.0 && bright > dark, "Whites lifts the light half most: {dark} {bright}");
}

#[test]
fn a_new_layer_changes_nothing_and_values_are_rounded_and_clamped() {
    for depth in [8, 16] {
        let mut s = halves("rgb", depth);
        let (before, steps) = (photocraft_compose::flatten(&s.active().unwrap().doc), s.active().unwrap().history.past_len());
        s.execute(CREATE, json!({})).unwrap();
        assert_eq!(active(&s).name, "Light 1");
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "one history state");
        assert_eq!(adjustment(&s), &light([0.0; 6]));
        // Up to the rounding to the document's levels an adjustment layer's result gets.
        let after = photocraft_compose::flatten(&s.active().unwrap().doc);
        let same = after.px.iter().flatten().zip(before.px.iter().flatten()).all(|(a, b)| (a - b).abs() <= 1e-4);
        assert!(same, "{depth}: a new layer is neutral");
        s.execute("layer.setAdjustment", json!({"exposure": 50, "contrast": -1000, "highlights": 12.4, "blacks": 7})).unwrap();
        assert_eq!(adjustment(&s), &light([5.0, -100.0, 12.0, 0.0, 0.0, 7.0]));
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(adjustment(&s), &light([0.0; 6]));
    }
}

#[test]
fn wrong_params_are_refused_without_a_layer() {
    let mut s = halves("rgb", 8);
    let layers = s.active().unwrap().doc.layers.len();
    for p in [json!({"exposure": "x"}), json!({"blacks": [1]})] {
        match s.execute(CREATE, p.clone()) {
            Err(EngineError::BadParams { .. }) => {}
            other => panic!("{p}: expected BadParams, got {other:?}"),
        }
    }
    assert_eq!(s.active().unwrap().doc.layers.len(), layers, "no layer added");
}

/// Where the document can't hold a Light layer its Contrast is made as a Brightness/Contrast layer,
/// and the result says what was left out.
#[test]
fn other_documents_get_a_brightness_contrast_layer() {
    for (mode, depth) in [("grayscale", 8), ("cmyk", 8), ("lab", 16), ("rgb", 32)] {
        let mut s = halves(mode, depth);
        let r = s.execute(CREATE, json!({"exposure": 1, "contrast": 30})).unwrap();
        assert_eq!(adjustment(&s), &Adjustment::BrightnessContrast { brightness: 0.0, contrast: 30.0, legacy: false }, "{mode} {depth}");
        assert!(r.to_string().contains("Light"), "{mode} {depth}: {r}");
    }
}

/// `layer.replaceAdjustment` with Light makes what New Adjustment Layer makes in the same document.
#[test]
fn a_replaced_adjustment_is_light_only_where_the_document_holds_it() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("grayscale", 8), ("cmyk", 8), ("rgb", 32)] {
        let mut s = halves(mode, depth);
        s.execute(CREATE, json!({})).unwrap();
        let made = adjustment(&s).clone();
        s.execute("layer.newAdjustmentLayer.levels", json!({})).unwrap();
        let id = active(&s).id.0;
        s.execute("layer.replaceAdjustment", json!({"layer": id, "kind": "light"})).unwrap();
        assert_eq!(adjustment(&s), &made, "{mode} {depth}");
    }
}

#[test]
fn a_mode_change_keeps_or_converts_the_layer() {
    let settings = json!({"exposure": 0.5, "contrast": 40, "highlights": -20, "shadows": 30, "whites": 10, "blacks": -5});
    for (convert, keeps) in [("image.mode.bits16", true), ("image.mode.cmyk", false), ("image.mode.grayscale", false), ("image.mode.lab", false)] {
        let mut s = halves("rgb", 8);
        s.execute(CREATE, settings.clone()).unwrap();
        let before = adjustment(&s).clone();
        s.execute(convert, json!({})).unwrap();
        let want = if keeps { before } else { Adjustment::BrightnessContrast { brightness: 0.0, contrast: 40.0, legacy: false } };
        assert_eq!(adjustment(&s), &want, "{convert}");
    }
}

/// A 32-bit document has no Light layer: the change of depth merges it into the picture.
#[test]
fn a_change_to_32_bit_merges_the_layer() {
    let mut plain = halves("rgb", 8);
    plain.execute("image.mode.bits32", json!({})).unwrap();
    let mut s = halves("rgb", 8);
    s.execute(CREATE, json!({"shadows": 90})).unwrap();
    let r = s.execute("image.mode.bits32", json!({})).unwrap();
    assert!(r["warnings"].to_string().contains("Light 1"), "the layer is lost without a word: {r}");
    let doc = &s.active().unwrap().doc;
    assert!(!doc.walk().iter().any(|(_, _, l)| matches!(l.content, LayerContent::Adjustment(_))), "no adjustment layer is left");
    assert!(red(&s, DARK) > red(&plain, DARK), "its look is in the pixels");
}

/// Painting into the layer's mask changes only the tiles the dab touches; an edit beneath the layer can
/// change its look anywhere.
#[test]
fn a_mask_stroke_damages_its_tiles_and_an_edit_beneath_the_whole_canvas() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 1024, "height": 768, "background": "white"})).unwrap();
    let bounds = s.active().unwrap().doc.bounds();
    let pixels = s.active().unwrap().active_layer.unwrap();
    s.execute(CREATE, json!({"shadows": 60})).unwrap();
    let dab = |target: &str| json!({"points": [[20, 20, 1.0]], "size": 10, "hardness": 1.0, "color": "#000000", "target": target});
    let damage = |s: &Session| s.active().unwrap().last_damage;
    s.execute("paint.stroke", dab("mask")).unwrap();
    let mask = damage(&s).expect("a mask stroke has a bounded damage");
    assert!(!mask.is_empty() && mask.width() < bounds.width() && mask.height() < bounds.height(), "{mask:?}");
    let state = s.active().unwrap();
    let logged = state.damage_since(state.damage_from()).expect("the log keeps it bounded");
    assert!(logged.width() < bounds.width() && logged.height() < bounds.height(), "{logged:?}");
    s.execute("layer.select", json!({"layer": pixels.0})).unwrap();
    s.execute("paint.stroke", dab("pixels")).unwrap();
    assert!(damage(&s).is_none_or(|r| r.contains_rect(&bounds)), "{:?}", damage(&s));
}

/// The layer needs the whole picture, which the direct pixel path does not give it.
#[test]
fn there_is_no_destructive_command() {
    let mut s = halves("rgb", 8);
    assert!(s.execute("image.adjustments.light", json!({"contrast": 50})).is_err());
}

/// A conversion that turns a Light layer into Brightness/Contrast says which layer lost settings, with and
/// without dithering, and says nothing when only a contrast was set.
#[test]
fn a_conversion_reports_the_settings_it_drops() {
    let gray = |dither: bool| json!({"profile": "dot-gain-20-compat", "dither": dither});
    for (command, params) in [("image.mode.grayscale", json!({})), ("edit.convertToProfile", gray(false)), ("edit.convertToProfile", gray(true))] {
        let cases = [(json!({"exposure": 1, "contrast": 20}), 20.0, true), (json!({"contrast": 20}), 20.0, false), (json!({"contrast": -100}), -50.0, true)];
        for (settings, contrast, warns) in cases {
            let mut s = halves("rgb", 8);
            s.execute(CREATE, settings.clone()).unwrap();
            let r = s.execute(command, params.clone()).unwrap();
            assert_eq!(adjustment(&s), &Adjustment::BrightnessContrast { brightness: 0.0, contrast, legacy: false }, "{command} {params}");
            assert_eq!(r["warnings"].to_string().contains("Light 1"), warns, "{command} {params} {settings}: {r}");
        }
    }
}

/// Match Color reads a group with a Light layer as the document shows it.
#[test]
fn a_group_with_a_light_layer_is_sampled_as_it_looks() {
    for depth in [8, 16] {
        let matched = |exposure: f64| {
            let mut s = halves("rgb", depth);
            let pixels = s.active().unwrap().active_layer.unwrap();
            s.execute("layer.duplicate", json!({})).unwrap();
            s.execute(CREATE, json!({"exposure": exposure})).unwrap();
            let doc = std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut());
            let below = doc.layers.len() - 2;
            let children = doc.layers.split_off(below);
            let group = photocraft_doc::Layer::group("lit", children);
            let id = group.id;
            doc.layers.push(group);
            s.execute("layer.select", json!({"layer": pixels.0})).unwrap();
            s.execute("image.adjustments.matchColor", json!({"source": 0, "sourceLayer": id.0})).unwrap();
            s.active().unwrap().doc.layer(pixels).unwrap().surface().unwrap().pixel(DARK.0, DARK.1)[0]
        };
        assert!(matched(1.0) > matched(0.0) + 0.02, "{depth} bit: the group's Exposure is not in what Match Color read");
    }
}
