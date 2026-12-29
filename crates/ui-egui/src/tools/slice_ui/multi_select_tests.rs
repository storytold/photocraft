//! Slice Select selects several slices (#26571): Shift+click adds a slice or removes it, every selected user slice
//! keeps its handles, Delete removes them all in one step, Slice Options shows what they share, and `ui.inspect`
//! reports the selection.

use craft::behavior::CanvasView;
use craft::behavior::kurbo::Point;
use craft::keymap::Mods;
use craft::ui::canvas::{CanvasSpace, with_canvas_space};
use craft::ui::dialog::StackDialog as _;
use egui::epaint::Shape;
use egui::{Modifiers, Pos2, RawInput, Rect, Vec2};
use serde_json::json;

use super::*;
use crate::alt_click_tests::{click, harness};

/// The test document of the issue: 600 x 400 with user slices A, B and C ([x, y, w, h]), under Slice Select. Returns
/// the app and the three slices' ids.
fn app() -> (Box<PhotocraftApp>, [u32; 3]) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 600, "height": 400})).unwrap();
    let mut ids = [0; 3];
    for (id, (name, rect)) in ids.iter_mut().zip([("A", [100, 100, 150, 100]), ("B", [300, 50, 150, 100]), ("C", [350, 250, 150, 100])]) {
        *id = app.run("slice.new", json!({"name": name, "rect": rect})).unwrap()["slice"].as_u64().unwrap() as u32;
    }
    app.ui.tool = Tool::SliceSelect;
    (app, ids)
}

fn number(app: &PhotocraftApp, id: u32) -> usize {
    number_of(app, id).expect("the slice has a display number")
}

fn past(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn last_step(app: &PhotocraftApp) -> Option<String> {
    app.session.active().unwrap().history.entries().last().cloned()
}

fn stored(app: &PhotocraftApp, id: u32) -> photocraft_doc::Slice {
    app.session.active().unwrap().doc.slices.get(id).cloned().expect("the slice is stored")
}

fn shift() -> Mods {
    Mods { shift: true, ..Mods::default() }
}

/// Selects slice `first` with a click, then adds each of `more` with Shift+click, through the overlay's events.
fn pick(app: &mut PhotocraftApp, first: u32, more: &[u32]) {
    let n = number(app, first);
    apply(app, SliceEvent::selected(Some(n), false, Mods::default()));
    for &id in more {
        let n = number(app, id);
        apply(app, SliceEvent::selected(Some(n), true, shift()));
    }
}

#[test]
fn shift_click_adds_and_removes_a_slice_and_a_plain_click_replaces_the_selection() {
    let (app, [a, b, c]) = app();
    let mut h = harness(app);
    let v = &mut h.state_mut().ui.views[0];
    v.zoom = 1.0;
    v.center = [300.0, 200.0];
    v.clear_pending();
    h.run_steps(2);
    let (na, nb, nc) = (number(h.state(), a), number(h.state(), b), number(h.state(), c));
    let before = past(h.state());

    click(&mut h, 175.0, 150.0, Modifiers::NONE);
    assert_eq!(selected_numbers(h.state()), [na], "a click selects A");
    click(&mut h, 375.0, 100.0, Modifiers::SHIFT);
    assert_eq!(selected_numbers(h.state()), [na, nb], "Shift+click adds B");
    click(&mut h, 425.0, 300.0, Modifiers::SHIFT);
    assert_eq!(selected_numbers(h.state()), [na, nb, nc], "Shift+click adds C");
    click(&mut h, 375.0, 100.0, Modifiers::SHIFT);
    assert_eq!(selected_numbers(h.state()), [na, nc], "Shift+click on a selected slice removes it");
    click(&mut h, 375.0, 100.0, Modifiers::NONE);
    assert_eq!(selected_numbers(h.state()), [nb], "a plain click replaces the selection");
    assert_eq!(past(h.state()), before, "selecting adds no history step");
}

/// The shapes the slice overlay paints over the 600 x 400 document at 1:1, so a screen point is the document point.
fn painted(app: &mut PhotocraftApp) -> Vec<Shape> {
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 400.0));
    let view = CanvasView::new(rect, Point::new(300.0, 200.0), 1.0);
    let ctx = egui::Context::default();
    let mut output = ctx.run_ui(RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
        with_canvas_space(ui, CanvasSpace::new(view, 1.0), |ui| canvas_controls(ui, app, rect, 0));
    });
    output.textures_delta.clear();
    let mut pending: Vec<Shape> = output.shapes.into_iter().map(|clipped| clipped.shape).collect();
    let mut flat = Vec::new();
    while let Some(shape) = pending.pop() {
        match shape {
            Shape::Vec(children) => pending.extend(children),
            other => flat.push(other),
        }
    }
    flat
}

/// The eight handle points of a slice: its corners and edge midpoints.
fn handle_points(r: DocRect) -> Vec<Pos2> {
    let (xs, ys) = ([r.x0, (r.x0 + r.x1) / 2.0, r.x1], [r.y0, (r.y0 + r.y1) / 2.0, r.y1]);
    let mut points = Vec::new();
    for (i, x) in xs.into_iter().enumerate() {
        for (j, y) in ys.into_iter().enumerate() {
            if (i, j) != (1, 1) {
                points.push(Pos2::new(x as f32, y as f32));
            }
        }
    }
    points
}

/// The filled handle squares painted on the handle points of the slices `of`.
fn handles(shapes: &[Shape], of: &[DocRect]) -> usize {
    let points: Vec<Pos2> = of.iter().flat_map(|r| handle_points(*r)).collect();
    shapes
        .iter()
        .filter(|shape| match shape {
            Shape::Rect(square) => {
                let size = square.rect.size();
                square.fill.a() > 0 && (size.x - size.y).abs() < 0.5 && size.x < 20.0 && points.iter().any(|p| square.rect.center().distance(*p) < 0.75)
            }
            _ => false,
        })
        .count()
}

#[test]
fn every_selected_user_slice_shows_its_frame_and_handles_and_an_auto_slice_only_its_frame() {
    let (mut app, [a, b, _]) = app();
    let every: Vec<DocRect> = items(&app).iter().map(|item| item.rect).collect();
    let auto = items(&app).into_iter().find(|item| item.origin == ItemOrigin::Auto).expect("the document has auto slices").number;

    pick(&mut app, a, &[]);
    let one = handles(&painted(&mut app), &every);
    assert!(one > 0, "the selected user slice shows its handles");

    pick(&mut app, a, &[b]);
    let two_shapes = painted(&mut app);
    let two = handles(&two_shapes, &every);
    assert_eq!(two, 2 * one, "a second selected user slice shows its own handles too");

    app.ui.slices.also_selected.push(auto);
    let with_auto = painted(&mut app);
    assert_eq!(handles(&with_auto, &every), two, "a selected auto slice shows no handles");
    assert_ne!(with_auto, two_shapes, "a selected auto slice is framed as selected");
}

#[test]
fn delete_with_two_slices_selected_removes_both_in_one_step_named_delete_slices() {
    let (mut app, [a, b, c]) = app();
    pick(&mut app, a, &[b]);
    let before = past(&app);
    apply(&mut app, SliceEvent::Command(SliceCommand::Delete));
    let left: Vec<u32> = app.session.active().unwrap().doc.slices.list.iter().map(|s| s.id).collect();
    assert_eq!(left, [c], "A and B are deleted, C stays");
    assert_eq!(past(&app), before + 1, "one history step");
    assert_eq!(last_step(&app).as_deref(), Some("Delete Slices"));
    assert!(selected_numbers(&app).is_empty(), "nothing stays selected");

    pick(&mut app, c, &[]);
    apply(&mut app, SliceEvent::Command(SliceCommand::Delete));
    assert!(app.session.active().unwrap().doc.slices.list.is_empty());
    assert_eq!(last_step(&app).as_deref(), Some("Delete Slice"), "one slice keeps the singular name");
}

#[test]
fn slice_options_for_two_slices_shows_what_they_share_and_ok_changes_only_the_edited_fields() {
    let (mut app, [a, b, c]) = app();
    let (was_a, was_b, was_c) = (stored(&app, a), stored(&app, b), stored(&app, c));
    pick(&mut app, a, &[b]);
    let id = open_options(&mut app).unwrap();
    let fields = app.framework.dialogs.get_by_id::<SliceOptionsDialog>(id).and_then(|dialog| dialog.json_fields()).expect("the dialog's fields");
    assert_eq!(fields["name"], "", "the names differ: Name is empty");
    assert!(fields["x"].is_null() && fields["y"].is_null(), "X and Y differ: empty, {fields}");
    assert_eq!(fields["width"].as_f64(), Some(f64::from(was_a.rect.width())), "W is shared: shown");
    assert_eq!(fields["height"].as_f64(), Some(f64::from(was_a.rect.height())), "H is shared: shown");

    let ctx = app.ctx().clone();
    let wider = f64::from(was_a.rect.width()) + 50.0;
    app.framework.dialogs.set_json_field(&ctx, id, "width", json!(wider)).unwrap();
    app.framework.dialogs.set_json_field(&ctx, id, "url", json!("https://example.com/")).unwrap();
    crate::dialogs::testing::confirm(&mut app, id).unwrap();

    for (id, was) in [(a, &was_a), (b, &was_b)] {
        let now = stored(&app, id);
        assert_eq!(f64::from(now.rect.width()), wider, "W reaches every selected slice");
        assert_eq!((now.rect.x0, now.rect.y0, now.rect.height()), (was.rect.x0, was.rect.y0, was.rect.height()), "X, Y and H stay");
        assert_eq!(now.name, was.name, "the empty Name changes no name");
        assert_eq!(now.url, "https://example.com/", "the typed URL reaches every selected slice");
    }
    assert_eq!(stored(&app, c), was_c, "an unselected slice is untouched");
    assert_eq!(app.ui.slices.options_many, None);
}

#[test]
fn inspect_reports_the_selected_slices() {
    let (mut app, [a, b, _]) = app();
    pick(&mut app, a, &[b]);
    let ctx = app.ctx().clone();
    let inspected = crate::control::inspect(&app, &ctx);
    assert_eq!(inspected["slices"]["selected"], json!([number(&app, a), number(&app, b)]), "{}", inspected["slices"]);
}
