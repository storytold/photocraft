//! #26545: Image › Adjustments › Selective Color works only in RGB and CMYK documents. In Lab,
//! Grayscale, Duotone, Indexed, Bitmap and Multichannel documents, on a hidden pixel layer, on a targeted
//! layer mask and on a single targeted colour channel it is greyed and refused ("The command
//! "Selective Color" is not currently available."), and on an empty pixel layer it stops with
//! "Could not complete the Selective Color command because the active layer is empty.", as the
//! reference application does. None of them adds a history state or changes a pixel. RGB 8/16/32
//! bit, CMYK, a visible pixel layer, the Background, a smart object, Lock Transparent Pixels and
//! Lock Position keep working, and the other adjustments keep their targets.

use serde_json::{Value, json};

use crate::adjust_cmds::{SELECTIVE_COLOR_EMPTY, SELECTIVE_COLOR_UNAVAILABLE};
use crate::channel_cmds::ChannelTarget;
use crate::{EngineError, Session};

const SELECTIVE: &str = "image.adjustments.selectiveColor";

/// Absolute: full cyan into the reds, half black into the whites, so a red square and a white
/// Background both change.
fn shift() -> Value {
    json!({"method": "absolute", "reds": [100, 0, 0, 0], "whites": [0, 0, 0, 50]})
}

/// A 16 x 16 document with a white Background and a pixel layer "Paint" holding a red square at
/// 4,4 to 12,12, the active layer.
fn session(depth: u32, mode: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "depth": depth, "mode": mode, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Paint"})).unwrap();
    // Painted directly, since Edit › Fill lives in photocraft-engine-paint.
    s.edit("red square", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let red = photocraft_raster::from_rgba(&surf.format(), [1.0, 0.0, 0.0, 1.0]);
        surf.fill_rect(photocraft_geom::Rect::new(4, 4, 12, 12), &red);
        Ok(())
    })
    .unwrap();
    s
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn active_rgba(s: &Session, x: i32, y: i32) -> [f32; 4] {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)
}

fn mask_value(s: &Session, x: i32, y: i32) -> f32 {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().mask.as_ref().unwrap().surface.sample_channel(x, y, 0)
}

/// Selective Color is greyed (for a refusal of the target itself), `execute` returns an error
/// holding `want`, no history state is added and the active layer's pixel at 6,6 is unchanged.
fn refused(s: &mut Session, want: &str, case: &str) {
    if want != SELECTIVE_COLOR_EMPTY {
        assert!(!s.is_enabled(SELECTIVE), "{case}: greyed");
    }
    let (before, px) = (steps(s), active_rgba(s, 6, 6));
    let err = s.execute(SELECTIVE, shift()).expect_err(case).to_string();
    assert!(err.contains(want), "{case}: {err}");
    assert_eq!(steps(s), before, "{case}: no history state");
    assert_eq!(active_rgba(s, 6, 6), px, "{case}: pixels unchanged");
}

/// Selective Color is enabled, runs, adds one history state and changes the active layer's pixel
/// at `at`.
fn works(s: &mut Session, at: (i32, i32), case: &str) {
    assert!(s.is_enabled(SELECTIVE), "{case}: enabled ({:?})", s.disabled_reason(SELECTIVE));
    let (before, px) = (steps(s), active_rgba(s, at.0, at.1));
    s.execute(SELECTIVE, shift()).unwrap_or_else(|e| panic!("{case}: {e}"));
    assert_eq!(steps(s), before + 1, "{case}: one history state");
    assert_ne!(active_rgba(s, at.0, at.1), px, "{case}: pixels changed");
}

#[test]
fn selective_color_is_unavailable_outside_rgb_and_cmyk() {
    for mode in ["lab", "gray"] {
        let mut s = session(8, mode);
        refused(&mut s, SELECTIVE_COLOR_UNAVAILABLE, mode);
    }

    let mut s = session(8, "gray");
    s.execute("image.mode.duotone", json!({"type": "monotone"})).unwrap();
    refused(&mut s, SELECTIVE_COLOR_UNAVAILABLE, "duotone");

    let mut s = session(8, "rgb");
    s.execute("image.mode.indexedColor", json!({})).unwrap();
    refused(&mut s, SELECTIVE_COLOR_UNAVAILABLE, "indexed");

    let mut s = session(8, "rgb");
    s.execute("layer.flattenImage", json!({})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    refused(&mut s, SELECTIVE_COLOR_UNAVAILABLE, "multichannel");

    // Bitmap keeps the refusal every Image › Adjustments command but Invert has there.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "mode": "gray", "background": "white"})).unwrap();
    s.execute("image.mode.bitmap", json!({})).unwrap();
    refused(&mut s, "not available in Bitmap mode", "bitmap");
}

#[test]
fn a_hidden_pixel_layer_refuses_selective_color() {
    let mut s = session(8, "rgb");
    s.execute("layer.setProps", json!({"visible": false})).unwrap();
    refused(&mut s, SELECTIVE_COLOR_UNAVAILABLE, "hidden layer");
}

#[test]
fn a_targeted_layer_mask_refuses_selective_color() {
    let mut s = session(8, "rgb");
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.active_mut().unwrap().channel_view.target = ChannelTarget::LayerMask;
    let mask = mask_value(&s, 6, 6);
    refused(&mut s, SELECTIVE_COLOR_UNAVAILABLE, "mask targeted in the Channels panel");
    assert_eq!(mask_value(&s, 6, 6), mask, "mask unchanged");

    s.active_mut().unwrap().channel_view.target = ChannelTarget::Composite;
    let mut p = shift();
    p["target"] = json!("mask");
    let before = steps(&s);
    let err = s.execute(SELECTIVE, p).expect_err("target mask").to_string();
    assert!(err.contains(SELECTIVE_COLOR_UNAVAILABLE), "target mask: {err}");
    assert_eq!(steps(&s), before, "target mask: no history state");
    assert_eq!(mask_value(&s, 6, 6), mask, "target mask: mask unchanged");
}

#[test]
fn a_single_targeted_colour_channel_refuses_selective_color() {
    let mut s = session(8, "rgb");
    s.active_mut().unwrap().channel_view.target = ChannelTarget::Color(0);
    refused(&mut s, SELECTIVE_COLOR_UNAVAILABLE, "red channel targeted");
}

#[test]
fn an_empty_pixel_layer_refuses_selective_color_with_the_empty_layer_message() {
    let mut s = session(8, "rgb");
    s.execute("layer.new.layer", json!({"name": "Empty"})).unwrap();
    // Enabled (the reference application only answers when it runs), then refused.
    assert!(s.is_enabled(SELECTIVE), "{:?}", s.disabled_reason(SELECTIVE));
    refused(&mut s, SELECTIVE_COLOR_EMPTY, "empty layer");
    // The reference application's words, checked apart from the constant that produces them.
    match s.execute(SELECTIVE, shift()) {
        Err(EngineError::Other(m)) => assert_eq!(m, "Could not complete the Selective Color command because the active layer is empty."),
        other => panic!("empty layer: {other:?}"),
    }
}

#[test]
fn selective_color_keeps_working_where_it_did() {
    for depth in [8, 16, 32] {
        let mut s = session(depth, "rgb");
        works(&mut s, (6, 6), &format!("rgb {depth}"));
    }
    let mut s = session(8, "cmyk");
    works(&mut s, (6, 6), "cmyk");

    // The Background (white, changed through the whites).
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    works(&mut s, (6, 6), "background");

    for (case, lock) in [("lock transparent pixels", json!({"transparency": true})), ("lock position", json!({"position": true}))] {
        let mut s = session(8, "rgb");
        s.execute("layer.lockLayers", lock).unwrap();
        works(&mut s, (6, 6), case);
    }

    // A smart object records a smart filter.
    let mut s = session(8, "rgb");
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    assert!(s.is_enabled(SELECTIVE), "smart object: {:?}", s.disabled_reason(SELECTIVE));
    let before = steps(&s);
    s.execute(SELECTIVE, shift()).unwrap();
    assert_eq!(steps(&s), before + 1, "smart object: one history state");
    let d = s.active().unwrap();
    let layer = d.doc.layer(d.active_layer.unwrap()).unwrap();
    let photocraft_doc::LayerContent::Smart(sm) = &layer.content else { panic!("smart object") };
    assert_eq!(sm.smart_filters.last().map(|f| f.command.as_str()), Some(SELECTIVE));
}

#[test]
fn unmeasured_targets_keep_todays_behaviour() {
    // An alpha channel target is still enabled.
    let mut s = session(8, "rgb");
    s.execute("channel.new", json!({"fill": "white"})).unwrap();
    s.active_mut().unwrap().channel_view.target = ChannelTarget::Alpha(0);
    assert!(s.is_enabled(SELECTIVE), "alpha channel target: {:?}", s.disabled_reason(SELECTIVE));
    // So is a pixel layer inside a hidden group.
    let mut s = session(8, "rgb");
    let paint = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.groupLayers", json!({})).unwrap();
    s.execute("layer.setProps", json!({"visible": false})).unwrap();
    s.execute("layer.select", json!({"layer": paint.0})).unwrap();
    assert_eq!(s.active().unwrap().active_layer, Some(paint), "the pixel layer is active");
    assert!(s.is_enabled(SELECTIVE), "layer in a hidden group: {:?}", s.disabled_reason(SELECTIVE));
}

#[test]
fn other_adjustments_keep_their_targets() {
    // Brightness/Contrast still runs on a targeted layer mask, and Invert in a Grayscale document.
    let mut s = session(8, "rgb");
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    let before = steps(&s);
    s.execute("image.adjustments.brightnessContrast", json!({"brightness": 50, "target": "mask"})).unwrap();
    assert_eq!(steps(&s), before + 1, "Brightness/Contrast on a mask");
    let mut s = session(8, "gray");
    let before = steps(&s);
    s.execute("image.adjustments.invert", json!({})).unwrap();
    assert_eq!(steps(&s), before + 1, "Invert in Grayscale");
}

fn selected(s: &Session) -> Vec<f32> {
    let sel = s.active().unwrap().doc.selection.as_ref().unwrap();
    (0..16).flat_map(|y| (0..16).map(move |x| (x, y))).map(|(x, y)| sel.rgba(x, y)[0]).collect()
}

/// The empty-layer refusal comes before the floating piece drops: dropping it would move the
/// selection and add a history state for a command that then does nothing.
#[test]
fn an_empty_layer_refusal_leaves_a_floating_selection_floating() {
    for start_job in [false, true] {
        let mut s = session(8, "rgb");
        s.execute("layer.new.layer", json!({"name": "Empty"})).unwrap();
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
        // `select.float` refuses a selection that covers only transparent pixels of the layer, so
        // the piece is the layer's mask: it has a value everywhere, and the layer's pixels stay empty.
        s.execute("select.float", json!({"dx": 1, "target": "mask"})).unwrap();
        let (before, selection) = (steps(&s), selected(&s));
        let err = if start_job { s.start(SELECTIVE, shift()).err() } else { s.execute(SELECTIVE, shift()).err() }.expect("empty layer is refused");
        assert_eq!(err.to_string(), SELECTIVE_COLOR_EMPTY);
        assert_eq!(steps(&s), before, "no history state");
        assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "the piece still floats");
        assert_eq!(selected(&s), selection, "the selection has not moved");
    }

    // On a layer with pixels the piece drops and the adjustment runs.
    let mut s = session(8, "rgb");
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 1})).unwrap();
    // The baseline: the same piece dropped, with no adjustment.
    let mut dropped = session(8, "rgb");
    dropped.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    dropped.execute("select.float", json!({"dx": 1})).unwrap();
    dropped.execute("select.drop", json!({})).unwrap();
    assert!(crate::float_cmds::floating(dropped.active().unwrap()).is_none(), "the baseline piece dropped");
    let before = steps(&s);
    s.execute(SELECTIVE, shift()).unwrap();
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_none(), "the piece dropped");
    assert_eq!(steps(&s), before + 2, "the Move step and the adjustment step");
    assert_eq!(steps(&s), steps(&dropped) + 1, "one step more than the drop alone");
    // The moved red square at 6,6 is shifted by the adjustment: cyan goes into the reds.
    assert_ne!(active_rgba(&s, 6, 6), active_rgba(&dropped, 6, 6), "the adjustment changed the dropped piece's pixels");
}

/// The layer passes admission, then loses all its visible pixels when the piece drops off canvas (#34355).
#[test]
fn a_selective_color_refusal_after_the_drop_restores_the_floating_piece() {
    for start_job in [false, true] {
        let mut s = session(8, "rgb");
        // With an opaque default, emptiness is judged inside the canvas even when the piece lands outside it.
        s.edit("opaque default, painted over", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            *surf = photocraft_raster::Surface::with_default(surf.format(), &[1.0, 1.0, 1.0, 1.0]);
            surf.fill_rect(photocraft_geom::Rect::new(0, 0, 16, 16), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
        s.execute("select.all", json!({})).unwrap();
        s.execute("select.float", json!({"dx": 16})).unwrap();
        let (before, pixel, selection) = (steps(&s), active_rgba(&s, 6, 6), selected(&s));
        let err = if start_job { s.start(SELECTIVE, shift()).err() } else { s.execute(SELECTIVE, shift()).err() }.expect("empty layer is refused");
        assert_eq!(err.to_string(), SELECTIVE_COLOR_EMPTY);
        assert_eq!(steps(&s), before, "no Move history state");
        assert_eq!(active_rgba(&s, 6, 6), pixel, "the layer is unchanged");
        assert_eq!(selected(&s), selection, "the selection has not moved");
        assert_eq!(crate::float_cmds::floating(s.active().unwrap()).unwrap().offset, (16, 0), "the piece still floats off canvas");
    }
}

/// A pixel layer without an alpha channel is opaque everywhere, so it is never the empty layer,
/// even when it stores no tile.
#[test]
fn an_opaque_layer_without_alpha_is_not_empty() {
    let mut s = session(8, "rgb");
    s.edit("Opaque zero default", |doc, active| {
        *doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap() =
            photocraft_raster::Surface::new(photocraft_color::PixelFormat::new(photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8, false));
        Ok(())
    })
    .unwrap();
    let before = steps(&s);
    s.execute(SELECTIVE, shift()).expect("opaque content is not an empty layer");
    assert_eq!(steps(&s), before + 1, "one history state");
}

/// A `"layer"` the document does not have is reported as that, not as a missing active layer and
/// not as what the active layer is, whether the active layer is a pixel layer or a group.
#[test]
fn a_missing_layer_is_not_judged_on_the_active_layer() {
    for group_active in [false, true] {
        let mut s = session(8, "rgb");
        if group_active {
            s.execute("layer.new.group", json!({})).unwrap();
            assert!(!s.is_enabled(SELECTIVE), "a group is not adjustable");
        }
        let before = steps(&s);
        let mut p = shift();
        p["layer"] = json!(999);
        let err = s.execute(SELECTIVE, p).expect_err("no layer 999").to_string();
        assert!(!err.contains("active layer"), "group active {group_active}: {err}");
        assert!(err.contains("999"), "group active {group_active}: {err}");
        let mut p = shift();
        p["layer"] = json!("Missing");
        let err = s.execute(SELECTIVE, p).expect_err("no layer named Missing").to_string();
        assert!(!err.contains("active layer"), "group active {group_active}: {err}");
        assert!(err.contains("Missing"), "group active {group_active}: {err}");
        assert_eq!(steps(&s), before, "no history state");
    }
}
