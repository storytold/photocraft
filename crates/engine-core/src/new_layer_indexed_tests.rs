//! Layer › New › Layer per colour mode (#17370).
//!
//! The reference greys the command in Indexed Color documents (Shift+Ctrl+N and Alt+Shift+Ctrl+N
//! do nothing there), and its new-layer event fails in Bitmap and Multichannel documents. RGB,
//! Grayscale, CMYK, Lab and Duotone make the layer as before.

use crate::Session;
use photocraft_color::ColorMode;
use serde_json::json;

const CMD: &str = "layer.new.layer";

/// A white document of `mode` (as `file.new` names it) at `depth` bits.
fn session(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 40, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s
}

fn layer_count(s: &Session) -> usize {
    s.active().unwrap().doc.layers.len()
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

/// Every New Layer call fails and the document and its history stay as they were.
fn assert_refused(s: &mut Session, what: &str) {
    let (n, h) = (layer_count(s), steps(s));
    for p in [json!({}), json!({"name": "Shade", "mode": "Overlay", "fillNeutral": true}), json!({"position": "below"})] {
        let err = s.execute(CMD, p.clone()).expect_err(&format!("{what}: {p} is refused"));
        assert!(err.to_string().contains("not available"), "{what}: {p}: {err}");
    }
    assert_eq!(layer_count(s), n, "{what}: no layer made");
    assert_eq!(steps(s), h, "{what}: no history step");
}

#[test]
fn indexed_greys_new_layer_and_refuses_it() {
    let mut s = session("rgb", 8);
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": false})).unwrap();
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Indexed);
    // The menu entry, and with it Shift+Ctrl+N and Alt+Shift+Ctrl+N (the same command), is greyed.
    assert!(!s.is_enabled(CMD), "greyed in Indexed Color");
    let why = s.disabled_reason(CMD).unwrap();
    assert!(why.contains("Indexed Color"), "{why}");
    assert_refused(&mut s, "Indexed");
}

#[test]
fn bitmap_refuses_new_layer() {
    let mut s = session("gray", 8);
    s.execute("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Bitmap);
    // Not measured: whether the menu entry is greyed here, so it stays enabled.
    assert!(s.is_enabled(CMD), "the menu entry keeps today's state in Bitmap");
    assert_refused(&mut s, "Bitmap");
}

/// A refused call must not first commit a floating selection (a Move step): the check runs before
/// dispatch settles it, so the selection stays floating and the history is untouched.
#[test]
fn a_refused_new_layer_leaves_a_floating_selection_floating() {
    let mut bitmap = session("gray", 8);
    bitmap.execute("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    let mut multichannel = session("rgb", 8);
    multichannel.execute("image.mode.multichannel", json!({})).unwrap();
    for (what, mut s) in [("Bitmap", bitmap), ("Multichannel", multichannel)] {
        s.execute("select.rect", json!({"x": 4, "y": 4, "width": 10, "height": 10})).unwrap();
        s.execute("select.float", json!({"dx": 1, "dy": 0})).unwrap();
        let h = steps(&s);
        assert!(s.active().unwrap().floating.is_some(), "{what}: setup floats");
        let err = s.execute(CMD, json!({})).expect_err(what);
        assert!(err.to_string().contains("not available"), "{what}: {err}");
        assert!(s.active().unwrap().floating.is_some(), "{what}: still floating");
        assert_eq!(steps(&s), h, "{what}: no history step");
    }
}

#[test]
fn multichannel_refuses_new_layer() {
    let mut s = session("rgb", 8);
    s.execute("image.mode.multichannel", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Multichannel);
    assert!(s.is_enabled(CMD), "the menu entry keeps today's state in Multichannel");
    assert_refused(&mut s, "Multichannel");
}

#[test]
fn rgb_grayscale_cmyk_lab_and_duotone_still_make_a_layer() {
    let mut cases: Vec<(String, Session)> = Vec::new();
    for (mode, depths) in [("rgb", &[8, 16, 32][..]), ("gray", &[8, 16, 32]), ("cmyk", &[8, 16]), ("lab", &[8, 16])] {
        for &depth in depths {
            cases.push((format!("{mode} {depth}-bit"), session(mode, depth)));
        }
    }
    let mut duotone = session("gray", 8);
    duotone.execute("image.mode.duotone", json!({"type": "monotone"})).unwrap();
    assert_eq!(duotone.active().unwrap().doc.mode, ColorMode::Duotone);
    cases.push(("duotone".into(), duotone));
    for (what, mut s) in cases {
        assert!(s.is_enabled(CMD), "{what}: enabled");
        let (n, h) = (layer_count(&s), steps(&s));
        s.execute(CMD, json!({"name": "New"})).unwrap();
        assert_eq!(layer_count(&s), n + 1, "{what}: a layer is made");
        assert_eq!(steps(&s), h + 1, "{what}: one history step");
        assert_eq!(s.active().unwrap().doc.layers.last().unwrap().name, "New", "{what}");
    }
}

/// Converting back out of Indexed Color makes New Layer available again.
#[test]
fn leaving_indexed_enables_new_layer_again() {
    let mut s = session("rgb", 8);
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": false})).unwrap();
    assert!(!s.is_enabled(CMD));
    s.execute("image.mode.rgb", json!({})).unwrap();
    assert!(s.is_enabled(CMD));
    s.execute(CMD, json!({})).unwrap();
}
