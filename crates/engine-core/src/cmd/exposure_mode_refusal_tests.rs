//! Image > Adjustments > Exposure is refused in the CMYK, Lab, Indexed Color and Multichannel
//! documents measured in #14630, Bitmap stays refused, RGB and Grayscale keep working at 8, 16 and
//! 32 bit, and Duotone (not measured) keeps today's behaviour.

use crate::Session;
use photocraft_geom::Rect;
use serde_json::json;

const EXPOSURE: &str = "image.adjustments.exposure";

fn new_doc(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": depth, "background": "white"})).expect("file.new");
    s
}

fn pixel(s: &Session) -> [f32; 4] {
    photocraft_compose::render(&s.active().expect("an active document").doc, Rect::new(2, 2, 3, 3)).px[0]
}

fn assert_refused(mut s: Session, what: &str) {
    assert!(!s.is_enabled(EXPOSURE), "{what}: the menu entry is greyed out");
    let steps = s.active().expect("an active document").history.past_len();
    let before = pixel(&s);
    assert!(s.execute(EXPOSURE, json!({"exposure": -1})).is_err(), "{what}: running it is refused");
    assert_eq!(s.active().expect("an active document").history.past_len(), steps, "{what}: no history state");
    assert_eq!(pixel(&s), before, "{what}: no pixel changes");
}

#[test]
fn cmyk_and_lab_documents_refuse_exposure() {
    for depth in [8, 16] {
        assert_refused(new_doc("cmyk", depth), &format!("CMYK {depth} bit"));
        assert_refused(new_doc("lab", depth), &format!("Lab {depth} bit"));
    }
}

#[test]
fn indexed_multichannel_and_bitmap_documents_refuse_exposure() {
    let mut indexed = new_doc("rgb", 8);
    indexed.execute("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "forced": "none"})).expect("indexed color");
    assert_refused(indexed, "Indexed Color");

    let mut multi = new_doc("rgb", 8);
    multi.execute("image.mode.multichannel", json!({})).expect("multichannel");
    assert_refused(multi, "Multichannel");

    let mut bitmap = new_doc("grayscale", 8);
    bitmap.execute("image.mode.bitmap", json!({"method": "threshold"})).expect("test step");
    assert_refused(bitmap, "Bitmap");
}

#[test]
fn rgb_and_grayscale_documents_keep_exposure_at_every_depth() {
    for mode in ["rgb", "grayscale"] {
        for depth in [8, 16, 32] {
            let mut s = new_doc(mode, depth);
            assert!(s.is_enabled(EXPOSURE), "{mode} {depth} bit");
            let steps = s.active().expect("an active document").history.past_len();
            let before = pixel(&s);
            s.execute(EXPOSURE, json!({"exposure": -1})).expect("test step");
            assert_eq!(s.active().expect("an active document").history.past_len(), steps + 1, "{mode} {depth} bit: one history state");
            assert!(pixel(&s)[0] < before[0], "{mode} {depth} bit darkens: {:?} -> {:?}", before, pixel(&s));
        }
    }
}

#[test]
fn other_adjustments_are_unchanged_and_the_exposure_layer_follows_its_own_check() {
    let s = new_doc("cmyk", 8);
    // The Exposure adjustment layer is refused in CMYK by its own check (#25639), not by this one.
    assert!(!s.is_enabled("layer.newAdjustmentLayer.exposure"), "the adjustment layer is refused in CMYK too");
    assert!(s.is_enabled("image.adjustments.levels"), "other adjustments are not this item");
}

/// Duotone was not measured, so it keeps today's behaviour (the layer check alone).
#[test]
fn duotone_documents_keep_todays_behaviour() {
    let mut s = new_doc("grayscale", 8);
    s.edit("duotone", |d, _| {
        d.mode = photocraft_color::ColorMode::Duotone;
        Ok(())
    })
    .expect("test step");
    assert!(s.is_enabled(EXPOSURE), "Duotone is not refused by this item");
}

/// The refusal names the document's mode as the Image › Mode menu does.
#[test]
fn the_refusal_names_the_documents_mode() {
    let s = new_doc("cmyk", 8);
    let why = crate::adjust_cmds::exposure_enabled(&s).unwrap_err();
    assert!(why.contains("CMYK Color"), "{why}");
}

fn docs() -> Vec<(&'static str, Session)> {
    let mut indexed = new_doc("rgb", 8);
    indexed.execute("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "forced": "none"})).expect("indexed color");
    let mut multi = new_doc("rgb", 8);
    multi.execute("image.mode.multichannel", json!({})).expect("multichannel");
    vec![("cmyk", new_doc("cmyk", 8)), ("lab", new_doc("lab", 8)), ("indexed", indexed), ("multichannel", multi)]
}

#[test]
fn exposure_refuses_alpha_and_quick_mask_in_other_modes() {
    for (mode, mut s) in docs() {
        s.execute("channel.new", json!({"name": "A", "fill": "white"})).expect("create alpha");
        s.execute("channel.target", json!({"channel": 0})).expect("select alpha");
        assert!(!s.is_enabled(EXPOSURE), "{mode}: selected alpha");
        assert_channel_refused(&mut s, mode, json!({"exposure": -1}));
        s.execute("channel.target", json!({"channel": "composite"})).expect("leave alpha");
        assert_channel_refused(&mut s, mode, json!({"exposure": -1, "target": {"channel": 0}}));

        s.execute("select.editInQuickMaskMode", json!({"on": true})).expect("enter Quick Mask");
        assert!(!s.is_enabled(EXPOSURE), "{mode}: selected Quick Mask");
        assert_channel_refused(&mut s, mode, json!({"exposure": -1}));
        s.execute("channel.target", json!({"colors": [0]})).expect("show a color channel");
        assert_channel_refused(&mut s, mode, json!({"exposure": -1, "target": "quickMask"}));
    }
}

fn assert_channel_refused(s: &mut Session, mode: &str, params: serde_json::Value) {
    let active = s.active().unwrap();
    let before = active.doc.clone();
    let steps = active.history.past_len();
    let error = s.execute(EXPOSURE, params).unwrap_err().to_string();
    assert!(crate::adjust_cmds::exposure_mode_refusal_parts(&error).is_some(), "{mode}: {error}");
    let active = s.active().unwrap();
    assert_eq!(active.history.past_len(), steps, "{mode}: no history state");
    assert!(std::sync::Arc::ptr_eq(&before, &active.doc), "{mode}: the document and target plane are unchanged");
}

/// An explicit channel target on an RGB or Grayscale shape still needs an adjustable layer.
#[test]
fn an_explicit_channel_target_on_a_shape_layer_is_still_refused_in_rgb() {
    for mode in ["rgb", "grayscale"] {
        let mut s = new_doc(mode, 8);
        s.execute("channel.new", json!({"name": "A", "fill": "white"})).expect("test step");
        s.execute("channel.target", json!({"channel": "composite"})).expect("test step");
        s.execute("shape.create", json!({"kind": "rect", "rect": [1, 1, 4, 4], "fill": "#ff0000"})).expect("test step");
        let steps = s.active().expect("an active document").history.past_len();
        let r = s.execute(EXPOSURE, json!({"exposure": -1, "target": {"channel": 0}}));
        assert!(r.is_err(), "{mode}: a shape layer is not a pixel layer: {r:?}");
        assert_eq!(s.active().expect("an active document").history.past_len(), steps, "{mode}: no history state");
    }
}

/// Missing or out-of-range targets also report the document-mode refusal.
#[test]
fn a_target_naming_no_plane_keeps_the_mode_refusal() {
    let targets = [json!({"channel": 99}), json!({"channel": usize::MAX}), json!({"channel": u64::MAX}), json!("quickMask")];
    for (mode, mut s) in docs() {
        for t in &targets {
            let steps = s.active().expect("an active document").history.past_len();
            let e = s.execute(EXPOSURE, json!({"exposure": -1, "target": t})).expect_err("a missing plane is refused");
            assert!(e.to_string().contains("needs an RGB or Grayscale document"), "{mode} {t}: the document-mode refusal, got {e}");
            assert_eq!(s.active().expect("an active document").history.past_len(), steps, "{mode} {t}: no history state");
        }
    }
}

/// A present `target` key is explicit even when it is null or unrecognised: `target_of` reads it as Pixels, so
/// the panel (an existing alpha here) must not let Exposure edit layer pixels in these modes.
#[test]
fn a_null_or_typo_target_gets_the_mode_refusal_despite_the_panel() {
    for (mode, mut s) in docs() {
        s.execute("channel.new", json!({"name": "A", "fill": "white"})).expect("test step");
        s.execute("channel.target", json!({"channel": 0})).expect("test step");
        for t in [json!(null), json!("pixles"), json!(7), json!(true)] {
            let steps = s.active().expect("an active document").history.past_len();
            let e = s.execute(EXPOSURE, json!({"exposure": -1, "target": t})).expect_err("refused despite the panel");
            assert!(e.to_string().contains("needs an RGB or Grayscale document"), "{mode} {t}: the document-mode refusal, got {e}");
            assert_eq!(s.active().expect("an active document").history.past_len(), steps, "{mode} {t}: no history state");
        }
    }
}

/// The diagnostic stays the one English sentence for scripts; the app finds the mode in it to translate the sentence
/// and the mode name separately (#14746).
#[test]
fn the_refusal_keeps_its_english_text_and_names_its_mode_for_the_app() {
    for ((_, s), name) in docs().into_iter().zip(["CMYK Color", "Lab Color", "Indexed Color", "Multichannel"]) {
        let why = crate::adjust_cmds::exposure_enabled(&s).unwrap_err();
        assert_eq!(why, format!("Exposure needs an RGB or Grayscale document (this one is {name})"));
        assert_eq!(crate::adjust_cmds::exposure_mode_refusal_parts(&why), Some(("", name)));
    }
    assert_eq!(crate::adjust_cmds::exposure_mode_refusal_parts("Exposure needs a layer"), None);
    let run = new_doc("cmyk", 8).execute(EXPOSURE, json!({"exposure": -1})).unwrap_err().to_string();
    let (before, mode) = crate::adjust_cmds::exposure_mode_refusal_parts(&run).expect(&run);
    assert_eq!(mode, "CMYK Color");
    let mode_why = "Exposure needs an RGB or Grayscale document (this one is CMYK Color)";
    assert!(before.starts_with("command `") && before.ends_with(": "), "{run}");
    assert_eq!(
        crate::adjust_cmds::exposure_mode_refusal_parts(&format!("action `Inner` step 2 failed: {mode_why}")),
        Some(("action `Inner` step 2 failed: ", "CMYK Color"))
    );
    let batch_prefix = "Batch input `Exposure needs an RGB or Grayscale document (this one is sample).png`: ";
    assert_eq!(crate::adjust_cmds::exposure_mode_refusal_parts(&format!("{batch_prefix}{mode_why}")), Some((batch_prefix, "CMYK Color")));
    assert_eq!(crate::adjust_cmds::exposure_mode_refusal_parts("x Exposure needs an RGB or Grayscale document (this one is CMYK Color)"), None);
}
