//! A paste into a channel or mask is centred on the active selection (#29308).

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const SQUARE: Rect = Rect { x0: 20, y0: 10, x1: 40, y1: 30 };

fn run(s: &mut Session, id: &str, params: Value) {
    s.execute(id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
}

/// Opens a 60x40 document: a white Background under the active layer `Top`, which holds only a
/// grey `SQUARE`.
fn open(s: &mut Session) {
    run(s, "file.new", json!({"width": 60, "height": 40}));
    run(s, "layer.new.layer", json!({"name": "Top"}));
    crate::tests::fill_active(s, Some(SQUARE), "#808080");
}

fn select(s: &mut Session, r: Rect) {
    run(s, "select.rect", json!({"x": r.x0, "y": r.y0, "width": r.width(), "height": r.height()}));
}

/// Copies `target` inside `area`.
fn copy(s: &mut Session, target: Value, area: Rect) {
    run(s, "channel.target", target);
    select(s, area);
    run(s, "edit.copy", json!({}));
    run(s, "select.deselect", json!({}));
}

/// The area a paste landed on: it is left selected.
fn pasted(s: &Session) -> Option<Rect> {
    s.active().unwrap().doc.selection.as_ref().map(|m| m.content_bounds())
}

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 60, y1: 40 };
const CORNER: Rect = Rect { x0: 0, y0: 0, x1: 6, y1: 6 };
const AT_CORNER: Rect = Rect { x0: 0, y0: 0, x1: 20, y1: 20 };

#[test]
fn a_paste_into_an_alpha_channel_goes_to_the_selection_and_stays_on_the_canvas() {
    // (selection, where the square lands)
    for (selection, expected) in
        [(CORNER, AT_CORNER), (Rect::new(20, 14, 30, 24), Rect::new(15, 9, 35, 29)), (Rect::new(50, 30, 60, 40), Rect::new(40, 20, 60, 40))]
    {
        let mut s = crate::session();
        open(&mut s);
        copy(&mut s, json!({"channel": "red"}), CANVAS);
        run(&mut s, "channel.new", json!({"fill": "white"}));
        select(&mut s, selection);
        // The app adds the view centre when the copied area is scrolled away; the selection wins.
        run(&mut s, "edit.paste", json!({"viewportCenter": [30, 20]}));
        assert_eq!(pasted(&s), Some(expected), "{selection:?}");
        let alpha = &s.active().unwrap().doc.channels[0].surface;
        let (cx, cy) = ((expected.x0 + expected.x1) / 2, (expected.y0 + expected.y1) / 2);
        assert!(alpha.sample_channel(cx, cy, 0) < 0.9, "{selection:?}: the grey arrived");
        assert!(alpha.sample_channel(expected.x0 - 1, cy, 0) > 0.99 || expected.x0 == 0, "{selection:?}: white beside it");
    }
}

#[test]
fn colour_channels_a_mask_and_the_quick_mask_follow_the_selection_too() {
    let mut s = crate::session();
    open(&mut s);
    copy(&mut s, json!({"channel": "red"}), CANVAS);
    run(&mut s, "channel.target", json!({"channel": "green"}));
    select(&mut s, CORNER);
    run(&mut s, "edit.paste", json!({}));
    assert_eq!(pasted(&s), Some(AT_CORNER), "one colour channel");

    let mut s = crate::session();
    open(&mut s);
    copy(&mut s, json!({"colors": [0, 1]}), CANVAS);
    select(&mut s, CORNER);
    run(&mut s, "edit.paste", json!({}));
    assert_eq!(pasted(&s), Some(AT_CORNER), "two colour channels");

    let mut s = crate::session();
    open(&mut s);
    copy(&mut s, json!({"channel": "red"}), CANVAS);
    run(&mut s, "layer.layerMask.revealAll", json!({}));
    select(&mut s, CORNER);
    run(&mut s, "edit.paste", json!({"target": "mask"}));
    assert_eq!(pasted(&s), Some(AT_CORNER), "layer mask");

    run(&mut s, "select.deselect", json!({}));
    run(&mut s, "channel.target", json!({"channel": "composite"}));
    run(&mut s, "select.editInQuickMaskMode", json!({}));
    select(&mut s, CORNER);
    run(&mut s, "edit.paste", json!({"target": "quickMask"}));
    assert_eq!(pasted(&s), Some(AT_CORNER), "Quick Mask");
}

#[test]
fn the_painted_pixels_are_centred_not_the_empty_area_copied_with_them() {
    for other_document in [false, true] {
        let mut s = crate::session();
        open(&mut s);
        // Empty to the left of and above the square: 10 px of it are painted each way.
        copy(&mut s, json!({"channel": "red"}), Rect::new(0, 0, 30, 20));
        if other_document {
            open(&mut s);
        }
        run(&mut s, "channel.new", json!({"fill": "white"}));
        select(&mut s, Rect::new(30, 20, 40, 30));
        run(&mut s, "edit.paste", json!({}));
        assert_eq!(pasted(&s), Some(Rect::new(30, 20, 40, 30)), "from another document: {other_document}");
    }
}

#[test]
fn paste_in_place_keeps_the_place_with_a_selection() {
    let mut s = crate::session();
    open(&mut s);
    copy(&mut s, json!({"channel": "red"}), CANVAS);
    run(&mut s, "channel.new", json!({"fill": "white"}));
    select(&mut s, CORNER);
    run(&mut s, "edit.pasteSpecial.pasteInPlace", json!({}));
    assert_eq!(pasted(&s), Some(SQUARE));
}

#[test]
fn colour_kept_outside_the_copied_selection_does_not_shift_the_paste() {
    for target in [json!({"channel": "red"}), json!({"colors": [0, 1]})] {
        let mut s = crate::session();
        run(&mut s, "file.new", json!({"width": 100, "height": 40}));
        run(&mut s, "layer.new.layer", json!({}));
        crate::tests::fill_active(&mut s, Some(Rect::new(0, 0, 50, 10)), "#808080");
        run(&mut s, "channel.target", target.clone());
        // Two parts with a painted gap between them; the second part is empty.
        select(&mut s, Rect::new(0, 0, 10, 10));
        run(&mut s, "select.rect", json!({"x": 50, "y": 0, "width": 10, "height": 10, "mode": "add"}));
        run(&mut s, "edit.copy", json!({}));
        select(&mut s, Rect::new(60, 20, 70, 30));
        run(&mut s, "edit.paste", json!({}));
        assert_eq!(pasted(&s), Some(Rect::new(60, 20, 70, 30)), "{target}");
    }
}
