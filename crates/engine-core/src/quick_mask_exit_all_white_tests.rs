//! Leaving Quick Mask (Color Indicates: Masked Areas) with an all-white channel leaves no
//! selection, whatever was selected before entering. Partial values still turn into a partial
//! selection (#17491).

use crate::Session;
use serde_json::json;

/// 200 x 100 px RGB document, as in the issue's measurement.
fn session(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100, "depth": depth, "background": "white"})).unwrap();
    s
}

/// Fills the whole Quick Mask with the grey `v` (0..=255), as Edit > Fill with that colour does:
/// in Quick Mask mode Clear fills the mask with the background colour, and nothing is selected.
fn fill_quick_mask(s: &mut Session, v: u8) {
    let g = f32::from(v) / 255.0;
    s.tools.background = [g, g, g, 1.0];
    s.execute("edit.clear", json!({})).unwrap();
}

fn sel_at(s: &Session, x: i32, y: i32) -> f32 {
    s.active().unwrap().doc.selection.as_ref().map_or(0.0, |m| m.sample_channel(x, y, 0))
}

#[test]
fn all_white_quick_mask_leaves_no_selection_after_a_rectangle() {
    for depth in [8, 16, 32] {
        let mut s = session(depth);
        s.execute("select.rect", json!({"x": 50, "y": 25, "width": 100, "height": 50})).unwrap();
        s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
        fill_quick_mask(&mut s, 255);
        s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
        let doc = &s.active().unwrap().doc;
        assert!(doc.selection.is_none(), "depth {depth}: all white is no selection, not Select All");
    }
}

#[test]
fn all_white_quick_mask_leaves_no_selection_after_select_all() {
    let mut s = session(8);
    s.execute("select.all", json!({})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    fill_quick_mask(&mut s, 255);
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    assert!(s.active().unwrap().doc.selection.is_none());
}

#[test]
fn all_white_quick_mask_leaves_no_selection_without_one_before() {
    let mut s = session(8);
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    fill_quick_mask(&mut s, 255);
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    assert!(s.active().unwrap().doc.selection.is_none());
}

#[test]
fn partial_values_keep_todays_selection() {
    for (v, want) in [(128u8, 128.0f32), (81, 81.0)] {
        let mut s = session(8);
        s.execute("select.rect", json!({"x": 50, "y": 25, "width": 100, "height": 50})).unwrap();
        s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
        fill_quick_mask(&mut s, v);
        s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
        assert!(s.active().unwrap().doc.selection.is_some(), "channel {v}: a partial selection");
        for (x, y) in [(0, 0), (100, 50), (199, 99)] {
            let got = (sel_at(&s, x, y) * 255.0).round();
            assert_eq!(got, want, "channel {v} at {x},{y}");
        }
    }
}

#[test]
fn selected_areas_all_white_keeps_todays_select_all() {
    // Not measured: Color Indicates: Selected Areas keeps today's behaviour.
    let mut s = session(8);
    s.execute("channel.options", json!({"channel": "quickMask", "indicates": "selected"})).unwrap();
    s.execute("select.rect", json!({"x": 50, "y": 25, "width": 100, "height": 50})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    fill_quick_mask(&mut s, 255);
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    assert_eq!((sel_at(&s, 0, 0), sel_at(&s, 199, 99)), (1.0, 1.0));
}

#[test]
fn rectangle_round_trip_is_unchanged() {
    let mut s = session(8);
    s.execute("select.rect", json!({"x": 50, "y": 25, "width": 100, "height": 50})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    assert_eq!((sel_at(&s, 60, 30), sel_at(&s, 10, 10)), (1.0, 0.0));
}

// Entering and leaving Quick Mask with no edit to the mask works like an abort: the selection
// from before entering comes back exactly (CodeRabbit review on #17830; #2743 case 2).

fn selection(s: &Session) -> Option<photocraft_raster::Surface> {
    s.active().unwrap().doc.selection.clone()
}

#[test]
fn untouched_round_trip_gives_back_the_selection_from_before() {
    let setups: [(&str, &[(&str, serde_json::Value)]); 4] = [
        ("select all", &[("select.all", json!({}))]),
        ("rectangle", &[("select.rect", json!({"x": 50, "y": 25, "width": 100, "height": 50}))]),
        ("feathered rectangle", &[("select.rect", json!({"x": 50, "y": 25, "width": 100, "height": 50})), ("select.modify.feather", json!({"radius": 7.3}))]),
        ("no selection", &[]),
    ];
    for depth in [8, 16, 32] {
        for (name, steps) in setups {
            let mut s = session(depth);
            for (cmd, p) in steps {
                s.execute(cmd, p.clone()).unwrap();
            }
            let before = selection(&s);
            s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
            s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
            assert!(selection(&s) == before, "depth {depth} {name}: the selection from before comes back");
        }
    }
}

#[test]
fn select_all_round_trip_survives_undoing_the_exit_and_leaving_again() {
    let mut s = session(8);
    s.execute("select.all", json!({})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    assert!(s.active().unwrap().doc.quick_mask.is_some());
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    assert_eq!((sel_at(&s, 0, 0), sel_at(&s, 199, 99)), (1.0, 1.0));
}

#[test]
fn an_undone_fill_counts_as_no_edit() {
    // Undo brings back the mask from entering, so leaving restores the selection as if
    // nothing had been done; a fill that stays leaves no selection.
    for depth in [8, 16, 32] {
        let mut s = session(depth);
        s.execute("select.all", json!({})).unwrap();
        s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
        fill_quick_mask(&mut s, 255);
        s.execute("edit.undo", json!({})).unwrap();
        s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
        assert_eq!((sel_at(&s, 0, 0), sel_at(&s, 199, 99)), (1.0, 1.0), "depth {depth}: undone fill");
    }
}

#[test]
fn an_earlier_entry_does_not_restore_its_selection_into_a_later_one() {
    // No selection on the first entry, Select All on the second: undoing back into the first
    // Quick Mask and leaving gives that entry's answer (no selection), not Select All.
    let mut s = session(8);
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    s.execute("select.all", json!({})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    for _ in 0..3 {
        s.execute("edit.undo", json!({})).unwrap();
    }
    assert!(s.active().unwrap().doc.quick_mask.is_some(), "back in the first Quick Mask");
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    assert!(selection(&s).is_none());
}

#[test]
fn a_canvas_size_in_quick_mask_keeps_the_selection_from_the_mask() {
    // Canvas Size during Quick Mask is not measured, so it keeps main's answer: leaving turns
    // the mask on the new canvas into the selection. A shrink anchored top left moves nothing,
    // so the mask is not written, yet the selection from entering no longer fits the canvas.
    let mut s = session(8);
    s.execute("select.rect", json!({"x": 50, "y": 25, "width": 100, "height": 50})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("image.canvasSize", json!({"width": 120, "height": 60, "anchor": "topLeft"})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    assert!(selection(&s).is_some(), "the mask's selection on the new canvas");
    assert_eq!((sel_at(&s, 60, 30), sel_at(&s, 119, 59), sel_at(&s, 40, 30)), (1.0, 1.0, 0.0), "inside the canvas");
    // Main selects nothing past the new edge; the selection from entering reached x 150, y 75.
    assert_eq!((sel_at(&s, 130, 40), sel_at(&s, 100, 70)), (0.0, 0.0), "outside the canvas");
}
