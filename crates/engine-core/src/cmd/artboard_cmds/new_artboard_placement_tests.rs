//! New Artboard with a dialog size and no position (#25785).

use super::*;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 600})).unwrap();
    s
}

/// Read the placed board after any canvas growth and document shift.
fn place(s: &mut Session, params: Value) -> [i64; 4] {
    let result = s.execute("layer.new.artboard", params).unwrap();
    let id = LayerId(result["layer"].as_u64().unwrap());
    let placed = xywh(s.active().unwrap().doc.layer(id).unwrap().artboard().unwrap().rect);
    assert_eq!(result["rect"], json!(placed));
    placed
}

fn paint_mark(s: &mut Session) -> LayerId {
    s
        .edit("Paint", |doc, active| {
            let fmt = doc.pixel_format();
            let mut layer = Layer::raster("Red", fmt);
            layer.surface_mut().unwrap().fill_rect(Rect::new(10, 20, 12, 22), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
            let id = doc.insert_above(None, layer);
            *active = Some(id);
            Ok(id)
        })
        .unwrap()
}

#[test]
fn first_board_centres_on_the_canvas_at_the_requested_size() {
    for (w, h, x, y) in [(300, 72, 250, 264), (4, 4, 398, 298), (301, 73, 250, 264)] {
        let mut s = session();
        assert_eq!(place(&mut s, json!({"width": w, "height": h})), [x, y, w, h]);
        assert_eq!(s.active().unwrap().doc.size, Size::new(800, 600));
    }
}

#[test]
fn odd_overhang_rounds_up_then_grows_both_sides_and_moves_existing_pixels() {
    let mut s = session();
    let id = paint_mark(&mut s);
    s.active_mut().unwrap().color_samplers.push([10.5, 20.5]);
    assert_eq!(place(&mut s, json!({"width": 1001, "height": 5})), [700, 298, 1001, 5]);
    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.size, Size::new(2400, 600));
    let placed_pixels = doc.layer(id).unwrap().surface().unwrap().clone();
    assert_eq!(placed_pixels.content_bounds(), Rect::new(810, 20, 812, 22));
    assert_eq!(s.active().unwrap().color_samplers, [[810.5, 20.5]]);
    s.execute("edit.undo", json!({})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.size, Size::new(800, 600));
    assert!(doc.artboards().is_empty());
    assert_eq!(doc.layer(id).unwrap().surface().unwrap().content_bounds(), Rect::new(10, 20, 12, 22));
    assert_eq!(s.active().unwrap().color_samplers, [[10.5, 20.5]]);
    s.execute("edit.redo", json!({})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.size, Size::new(2400, 600));
    let redone_pixels = doc.layer(id).unwrap().surface().unwrap();
    assert_eq!(redone_pixels.content_bounds(), Rect::new(810, 20, 812, 22));
    assert!(redone_pixels.same_pixels(&placed_pixels), "redo restores the raster's pixels");
    let artboards = doc.artboards();
    assert_eq!(artboards.len(), 1);
    assert_eq!(xywh(artboards[0].2.rect), [700, 298, 1001, 5]);
    assert_eq!(s.active().unwrap().color_samplers, [[810.5, 20.5]]);
}

#[test]
fn a_null_rect_is_the_same_as_an_omitted_rect_for_default_placement() {
    let mut s = session();
    let mark = paint_mark(&mut s);
    assert_eq!(place(&mut s, json!({"rect": null, "width": 1001, "height": 5})), [700, 298, 1001, 5]);
    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.size, Size::new(2400, 600));
    assert_eq!(doc.layer(mark).unwrap().surface().unwrap().content_bounds(), Rect::new(810, 20, 812, 22));

    let mut s = session();
    assert_eq!(place(&mut s, json!({"rect": null, "preset": "A4", "width": 8, "height": 6, "x": 10, "y": 20})), [10, 20, 595, 842]);
}

#[test]
fn one_pixel_of_overhang_still_grows_both_sides() {
    let mut s = session();
    assert_eq!(place(&mut s, json!({"width": 801, "height": 601})), [800, 600, 801, 601]);
    assert_eq!(s.active().unwrap().doc.size, Size::new(2400, 1800));
}

#[test]
fn one_pixel_overhang_grows_only_the_oversized_axis() {
    let mut s = session();
    assert_eq!(place(&mut s, json!({"width": 801, "height": 5})), [800, 298, 801, 5]);
    assert_eq!(s.active().unwrap().doc.size, Size::new(2400, 600));
}

#[test]
fn over_limit_width_uses_the_real_board_on_both_axes() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 120_000, "height": 600})).unwrap();
    let id = paint_mark(&mut s);
    // Three width steps exceed the limit. Fit both axes exactly, even though the height could grow in steps.
    assert_eq!(place(&mut s, json!({"width": 120_001, "height": 602})), [0, 0, 120_001, 602]);
    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.size, Size::new(120_001, 602));
    assert_eq!(doc.layer(id).unwrap().surface().unwrap().content_bounds(), Rect::new(10, 21, 12, 23));
}

#[test]
fn one_pixel_of_overhang_at_the_canvas_limit_fits_the_actual_board() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 120_000, "height": 8})).unwrap();
    assert_eq!(place(&mut s, json!({"width": 120_001, "height": 8})), [0, 0, 120_001, 8]);
    assert_eq!(s.active().unwrap().doc.size, Size::new(120_001, 8));
}

#[test]
fn fitting_one_axis_preserves_the_full_span_of_the_other() {
    let span = i64::from(i32::MAX) + 1;
    assert_eq!(place(&mut session(), json!({"width": span, "height": 602})), [(800 - span) / 2, 0, span, 602]);
    let mut s = session();
    let top = (600 - span) / 2;
    assert_eq!(place(&mut s, json!({"width": 802, "height": span})), [0, top, 802, span]);
    let first = s.active().unwrap().active_layer.unwrap();
    assert_eq!(place(&mut s, json!({"width": 4000, "height": 10})), [0, 295, 4000, 10]);
    let original = s.active().unwrap().doc.layer(first).unwrap().artboard().unwrap();
    assert_eq!(xywh(original.rect), [697, top, 802, span]);
}

#[test]
fn later_boards_centre_in_the_next_slot_even_across_canvas_growth() {
    let mut s = session();
    place(&mut s, json!({"rect": [0, 0, 800, 600]}));
    assert_eq!(place(&mut s, json!({"width": 200, "height": 100})), [1200, 250, 200, 100]);
    let mut s = session();
    for x in [350, 550, 750] {
        assert_eq!(place(&mut s, json!({"width": 100, "height": 100})), [x, 250, 100, 100]);
    }
    assert_eq!(s.active().unwrap().doc.size, Size::new(1600, 600));
}

#[test]
fn topmost_board_sets_the_slot_even_when_an_earlier_board_is_in_the_way() {
    let mut s = session();
    place(&mut s, json!({"rect": [400, 100, 200, 300]}));
    let lower = s.active().unwrap().active_layer;
    place(&mut s, json!({"rect": [200, 200, 100, 100]}));
    s.edit("Select lower board", |_, active| {
        *active = lower;
        Ok(())
    })
    .unwrap();
    assert_eq!(place(&mut s, json!({"width": 100, "height": 100})), [400, 200, 100, 100]);
}

#[test]
fn preset_wins_over_dialog_fields_but_explicit_positions_still_win() {
    let mut s = session();
    assert_eq!(place(&mut s, json!({"preset": "A4", "width": 800, "height": 600})), [103, 479, 595, 842]);
    assert_eq!(place(&mut s, json!({"preset": "A4", "rect": [1, 2, 3, 4]})), [1, 2, 3, 4]);
    assert_eq!(place(&mut s, json!({"y": 20, "width": 10, "height": 30})), [798, 20, 10, 30]);
}

#[test]
fn unrepresentable_sizes_fail_before_insertion() {
    let mut s = session();
    for width in [i64::MIN, i64::MAX] {
        assert!(s.execute("layer.new.artboard", json!({"width": width, "height": 5})).is_err());
    }
    assert!(s.active().unwrap().doc.artboards().is_empty());
}
