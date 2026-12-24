//! OK on Divide Slice with a count above the slice's size makes 1 px slices (#28250).

use photocraft_geom::Rect;

use super::*;

/// A document of `width` x `height` px. With no stored slices it is one auto slice, number 1, which is selected.
fn app(width: u32, height: u32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": width, "height": height})).unwrap();
    app.ui.slices.selected = Some(1);
    app
}

/// Divides the selected slice through the dialog, with `fields` set in order.
fn divide(app: &mut PhotocraftApp, fields: &[(&str, Value)]) {
    let id = open_divide(app).unwrap();
    let ctx = app.ctx().clone();
    for (field, value) in fields {
        app.framework.dialogs.set_json_field(&ctx, id, field, value.clone()).unwrap();
    }
    crate::dialogs::testing::confirm(app, id).unwrap();
    assert!(!app.ui.status_error, "{}", app.ui.status);
}

fn rects(app: &PhotocraftApp) -> Vec<Rect> {
    app.session.active().unwrap().doc.slices.list.iter().map(|s| s.rect).collect()
}

fn past_len(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

#[test]
fn a_count_above_the_height_gives_one_pixel_rows_in_one_step() {
    let mut app = app(600, 50);
    let past = past_len(&app);
    divide(&mut app, &[("rows", json!(100))]);
    assert_eq!(rects(&app), (0..50).map(|y| Rect::new(0, y, 600, y + 1)).collect::<Vec<_>>());
    assert_eq!(past_len(&app), past + 1);
    assert!(app.session.undo());
    assert!(rects(&app).is_empty(), "one undo brings the auto slice back");
}

#[test]
fn a_count_above_the_width_gives_one_pixel_columns() {
    let mut app = app(50, 600);
    divide(&mut app, &[("rows", Value::Null), ("columns", json!(100))]);
    assert_eq!(rects(&app), (0..50).map(|x| Rect::new(x, 0, x + 1, 600)).collect::<Vec<_>>());
}

#[test]
fn each_direction_is_capped_on_its_own() {
    // Only the rows are above the size: the two columns stay two.
    let mut app = app(60, 3);
    divide(&mut app, &[("rows", json!(100)), ("columns", json!(2))]);
    let row = |y| [Rect::new(0, y, 30, y + 1), Rect::new(30, y, 60, y + 1)];
    assert_eq!(rects(&app), (0..3).flat_map(row).collect::<Vec<_>>());
}

/// The cap is the stored slice's own height, not the height of the piece that shows beside a slice over it.
#[test]
fn a_partly_covered_user_slice_is_capped_at_its_own_size() {
    let mut app = app(100, 80);
    app.run("slice.new", json!({"rect": [10, 10, 40, 20]})).unwrap();
    app.run("slice.new", json!({"rect": [10, 15, 40, 30]})).unwrap();
    let covered = app.session.active().unwrap().doc.slices.list[0].id;
    app.ui.slices.selected = number_of(&app, covered);
    let shown = resolved(&app, app.ui.slices.selected.unwrap()).unwrap().rect;
    assert!(shown.height() < 20, "{shown:?}");
    divide(&mut app, &[("rows", json!(100))]);
    assert_eq!(rects(&app)[..20], (10..30).map(|y| Rect::new(10, y, 50, y + 1)).collect::<Vec<_>>());
}

#[test]
fn a_pixel_size_is_not_capped_as_a_count() {
    // 40 px per slice down a slice 30 px wide and 100 px high.
    let mut app = app(30, 100);
    divide(&mut app, &[("rowsBy", json!("size")), ("rows", json!(40))]);
    assert_eq!(rects(&app), [Rect::new(0, 0, 30, 40), Rect::new(0, 40, 30, 80), Rect::new(0, 80, 30, 100)]);
}
