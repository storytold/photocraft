//! #17491: leaving a Quick Mask (Masked Areas) that is white everywhere. Entered with a
//! selection, it is Select All, with no "no pixels selected" warning; entered with no selection
//! (#16696), it leaves no selection. Partial values carry over as they are. As measured in the
//! reference application.

use serde_json::{Value, json};

use crate::Session;

/// A 200 x 100 document, as the measured one.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    s
}

/// The selection at (`x`, `y`), 0 where there is none.
fn sel_at(s: &Session, x: i32, y: i32) -> f32 {
    s.active().unwrap().doc.selection.as_ref().map_or(0.0, |m| m.sample_channel(x, y, 0))
}

/// Writes `v` into the whole Quick Mask channel, as Edit › Fill at 100 % does (`edit.fill`
/// lives in another engine crate).
fn fill_quick_mask(s: &mut Session, v: f32) {
    s.edit("Fill", |doc, _| {
        let area = doc.bounds();
        doc.quick_mask.as_mut().expect("in Quick Mask").surface.fill_rect(area, &[v]);
        Ok(())
    })
    .unwrap();
}

fn quick_mask(s: &mut Session, on: bool) -> Value {
    s.execute("select.editInQuickMaskMode", json!({"on": on})).unwrap()
}

#[test]
fn all_white_after_entering_with_a_selection_is_select_all_without_a_warning() {
    let mut s = session();
    s.execute("select.rect", json!({"x": 50, "y": 25, "width": 100, "height": 50, "mode": "replace"})).unwrap();
    assert_eq!(sel_at(&s, 0, 0), 0.0, "outside the selection before");
    quick_mask(&mut s, true);
    fill_quick_mask(&mut s, 1.0);
    let reply = quick_mask(&mut s, false);
    assert_eq!(reply.get("noPixels"), None, "no warning");
    for (x, y) in [(0, 0), (100, 50), (199, 99)] {
        assert_eq!(sel_at(&s, x, y), 1.0, "({x}, {y}) selected");
    }
}

#[test]
fn all_white_after_entering_with_no_selection_leaves_none_without_a_warning() {
    let mut s = session();
    quick_mask(&mut s, true);
    fill_quick_mask(&mut s, 1.0);
    let reply = quick_mask(&mut s, false);
    assert_eq!(reply.get("noPixels"), None, "no warning");
    assert!(s.active().unwrap().doc.selection.is_none());
}

#[test]
fn partial_values_carry_over() {
    for level in [128u8, 81] {
        let mut s = session();
        s.execute("select.rect", json!({"x": 50, "y": 25, "width": 100, "height": 50, "mode": "replace"})).unwrap();
        quick_mask(&mut s, true);
        fill_quick_mask(&mut s, f32::from(level) / 255.0);
        quick_mask(&mut s, false);
        for (x, y) in [(0, 0), (100, 50)] {
            assert_eq!((sel_at(&s, x, y) * 255.0).round() as u8, level, "{level} at ({x}, {y})");
        }
    }
}
