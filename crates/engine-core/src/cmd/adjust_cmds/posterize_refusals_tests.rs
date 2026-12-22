//! #25893: Image > Adjustments > Posterize is unavailable in 32-bit documents and on a hidden
//! pixel layer ("The command "Posterize" is not currently available."), and stops on an empty
//! layer ("Could not complete the Posterize command because the active layer is empty."), with no
//! history state. 8-bit and 16-bit documents and a visible painted layer keep working.

use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;
use crate::adjust_cmds::{POSTERIZE_EMPTY, POSTERIZE_UNAVAILABLE};

const POSTERIZE: &str = "image.adjustments.posterize";

/// A 16 x 16 document of the given depth with a grey layer "Paint" filling 4,4 to 12,12.
fn session(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "mode": "rgb", "depth": depth, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Paint"})).unwrap();
    s.edit("grey square", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surf.fill_rect(Rect::new(4, 4, 12, 12), &[0.5, 0.5, 0.5, 1.0]);
        Ok(())
    })
    .unwrap();
    s
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn assert_refused(s: &mut Session, message: &str) {
    assert_eq!(s.disabled_reason(POSTERIZE).as_deref(), Some(message), "greyed");
    let before = steps(s);
    let error = s.execute(POSTERIZE, json!({"levels": 4})).expect_err("Posterize is refused").to_string();
    assert!(error.contains(message), "{error}");
    assert_eq!(steps(s), before, "no history state");
}

#[test]
fn a_32_bit_document_refuses_posterize() {
    let mut s = session(32);
    assert_refused(&mut s, POSTERIZE_UNAVAILABLE);
}

#[test]
fn a_hidden_pixel_layer_refuses_posterize() {
    let mut s = session(8);
    s.execute("layer.setProps", json!({"visible": false})).unwrap();
    assert_refused(&mut s, POSTERIZE_UNAVAILABLE);
}

#[test]
fn an_empty_pixel_layer_stops_with_the_empty_layer_alert() {
    let mut s = session(8);
    s.execute("layer.new.layer", json!({"name": "Empty"})).unwrap();
    assert!(s.is_enabled(POSTERIZE), "the item stays enabled; the alert comes on running it");
    let before = steps(&s);
    let error = s.execute(POSTERIZE, json!({"levels": 4})).expect_err("Posterize is refused").to_string();
    assert_eq!(error, POSTERIZE_EMPTY);
    assert_eq!(steps(&s), before, "no history state");
}

#[test]
fn a_locked_empty_layer_keeps_the_lock_message() {
    let mut s = session(8);
    s.execute("layer.new.layer", json!({"name": "Empty"})).unwrap();
    s.execute("layer.lockLayers", json!({"pixels": true})).unwrap();
    let before = steps(&s);
    let error = s.execute(POSTERIZE, json!({"levels": 4})).expect_err("Posterize is refused").to_string();
    assert_ne!(error, POSTERIZE_EMPTY);
    assert_eq!(steps(&s), before, "no history state");
}

#[test]
fn an_empty_layer_refusal_leaves_a_floating_selection_floating() {
    let mut s = session(8);
    s.execute("layer.new.layer", json!({"name": "Empty"})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 1})).unwrap();
    let before = steps(&s);
    let error = s.execute(POSTERIZE, json!({"levels": 4})).expect_err("Posterize is refused").to_string();
    assert_eq!(error, POSTERIZE_EMPTY);
    assert_eq!(steps(&s), before, "no history state");
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "the piece still floats");
}

#[test]
fn eight_and_sixteen_bit_documents_still_posterize() {
    for depth in [8, 16] {
        let mut s = session(depth);
        assert!(s.is_enabled(POSTERIZE), "{depth} bit: {:?}", s.disabled_reason(POSTERIZE));
        let before = steps(&s);
        s.execute(POSTERIZE, json!({"levels": 4})).unwrap();
        assert_eq!(steps(&s), before + 1, "{depth} bit: one history state");
    }
}
