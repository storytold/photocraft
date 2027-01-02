use egui::Modifiers;
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;

fn paint_block(app: &mut PhotocraftApp, name: &str, x: i32) -> LayerId {
    let id = app.run("layer.new.layer", json!({"name": name})).unwrap()["layer"].as_u64().unwrap();
    app.run("select.rect", json!({"x": x, "y": 200, "width": 80, "height": 80})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#b01020"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    LayerId(id)
}

fn app() -> (Box<PhotocraftApp>, LayerId, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 500, "background": "white"})).unwrap();
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.extras.snap = false;
    app.ui.panels.context_task_bar = false;
    app.ui.tool = crate::state::Tool::Move;
    app.ui.tool_options.move_auto_select = true;
    app.ui.tool_options.move_target = "layer".into();
    let other = paint_block(&mut app, "Other", 540);
    let paint = paint_block(&mut app, "Paint", 140);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.freeTransform", json!({})).unwrap();
    app.ui.transform.as_mut().unwrap().edit_box(|b| *b = b.scaled_about_pivot(0.75, 0.75));
    testing::shown(&mut app);
    (app, paint, other)
}

fn bounds(app: &PhotocraftApp, layer: LayerId) -> photocraft_geom::Rect {
    app.session.active().unwrap().doc.layer(layer).unwrap().surface().unwrap().content_bounds()
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], mods: Modifiers) {
    let view = testing::view(app).unwrap();
    assert!(view.rect.contains(testing::to_screen(app, from)));
    assert!(view.rect.contains(testing::to_screen(app, to)));
    testing::press(app, from, mods);
    testing::move_to(app, to, mods);
    testing::release(app, to, mods);
}

#[test]
fn free_transform_far_drag_commits_over_another_layers_pixels() {
    let (mut app, paint, other) = app();
    let before = app.session.active().unwrap().history.past_len();
    let other_bounds = bounds(&app, other);
    let from = [570.0, 230.0];
    let to = [560.0, 315.0];
    assert!(testing::to_screen(&app, from).x - testing::to_screen(&app, [210.0, 230.0]).x > 200.0);

    drag(&mut app, from, to, Modifiers::NONE);

    assert!(app.ui.transform.is_none(), "the far drag should commit the pending transform");
    let active = app.session.active().unwrap();
    assert_eq!(active.history.past_len(), before + 1);
    assert_eq!(active.history.undo_label(), Some("Free Transform"));
    assert_eq!(active.selected_layers(), vec![paint], "the same drag cannot select or move the layer under it");
    assert_eq!(bounds(&app, other), other_bounds);
    assert_eq!(bounds(&app, paint), photocraft_geom::Rect::new(150, 210, 210, 270), "only the pending scale was committed");
}

#[test]
fn free_transform_far_drag_keeps_rotation_for_ctrl_and_nearby_presses() {
    let (mut app, _, _) = app();
    craft::ui::testing::windows::set_os(app.ctx(), craft::host::target::Os::Windows);
    let opened = *app.ui.transform.as_ref().unwrap().session.state();
    // [260, 345] is near the box, where only the Background has pixels.
    for (from, mods) in [([570.0, 230.0], Modifiers::CTRL | Modifiers::COMMAND), ([260.0, 230.0], Modifiers::NONE), ([260.0, 345.0], Modifiers::NONE)] {
        let before = app.session.active().unwrap().history.past_len();
        app.ui.transform.as_mut().unwrap().edit_box(|b| *b = opened);
        testing::shown(&mut app);
        let angle = app.ui.transform.as_ref().unwrap().session.state().angle();
        drag(&mut app, from, [from[0], from[1] + 75.0], mods);
        let transform = app.ui.transform.as_ref().expect("rotating leaves Free Transform open");
        assert!((transform.session.state().angle() - angle).abs() > 5.0, "the drag rotated the box");
        assert_eq!(app.session.active().unwrap().history.past_len(), before);
    }
}

/// #25012, measured in the reference application: past the zone, a plain click or drag where only the Background has
/// pixels applies the transform too, and a drag there does not rotate. With the contextual task bar on, the image
/// under the bar is where a user meets it.
#[test]
fn free_transform_far_press_over_the_background_commits() {
    let (mut app, paint, _) = app();
    app.ui.panels.context_task_bar = true;
    // Zoomed in, so the image goes on far enough below the box.
    let view_index = app.session.active_index().unwrap();
    let pixels_per_point = app.ctx().pixels_per_point();
    app.ui.views[view_index].set_zoom(1.5, pixels_per_point);
    app.ui.views[view_index].center = [180.0, 330.0];
    app.ui.views[view_index].clear_pending();
    testing::shown(&mut app);
    let ctx = app.ctx().clone();
    let [x0, _, x1, y1] = crate::transform_task_bar::shown_rect(&app, &ctx).expect("the task bar shows below the box");
    let view = testing::view(&app).unwrap();
    let box_bottom = testing::to_screen(&app, [180.0, 270.0]).y;
    let under = egui::pos2((x0 + x1) / 2.0, (box_bottom + 230.0).max(y1 + 10.0));
    let at = view.to_doc(under);
    let at = [at.x, at.y];
    assert!(at[1] < 500.0 && at[1] > 280.0, "the press lands on the image, below the bar: {at:?}");
    assert!(view.rect.contains(under), "and on the canvas");
    let before = app.session.active().unwrap().history.past_len();

    // The press applies it, before the pointer moves.
    testing::press(&mut app, at, Modifiers::NONE);
    assert!(app.ui.transform.is_none(), "the far press applies the transform");
    let to = [at[0] + 60.0, at[1] - 40.0];
    testing::move_to(&mut app, to, Modifiers::NONE);
    testing::release(&mut app, to, Modifiers::NONE);

    assert!(app.ui.transform.is_none(), "and the drag opens no new box");
    let active = app.session.active().unwrap();
    assert_eq!(active.history.past_len(), before + 1);
    assert_eq!(active.history.undo_label(), Some("Free Transform"));
    assert_eq!(bounds(&app, paint), photocraft_geom::Rect::new(150, 210, 210, 270), "the pending scale, not a rotation, was committed");
}

#[test]
fn free_transform_far_drag_commits_on_the_pasteboard_at_reduced_zoom() {
    let (mut app, _, _) = app();
    let view_index = app.session.active_index().unwrap();
    let pixels_per_point = app.ctx().pixels_per_point();
    app.ui.views[view_index].set_zoom(0.75, pixels_per_point);
    app.ui.transform.as_mut().unwrap().edit_box(|b| *b = b.turned_about_pivot(30.0_f64.to_radians()));
    testing::shown(&mut app);
    let before = app.session.active().unwrap().history.past_len();
    let view = testing::view(&app).unwrap();
    let top = view.to_doc(egui::pos2(view.rect.center().x, view.rect.top() + 8.0)).y;
    assert!(top < 0.0, "the viewport must show the pasteboard above the document");

    drag(&mut app, [575.0, top / 2.0], [575.0, 40.0], Modifiers::NONE);

    assert!(app.ui.transform.is_none(), "the press commits based on its start on the pasteboard");
    let history = &app.session.active().unwrap().history;
    assert_eq!(history.past_len(), before + 1);
    assert_eq!(history.undo_label(), Some("Free Transform"));
}

#[test]
fn free_transform_far_drag_does_not_reopen_or_rotate_with_show_transform_controls_on() {
    let (mut app, paint, other) = app();
    app.ui.tool_options.move_show_transform = true;
    testing::shown(&mut app);
    let before = app.session.active().unwrap().history.past_len();
    let other_bounds = bounds(&app, other);
    let from = [570.0, 230.0];
    let to = [560.0, 315.0];

    drag(&mut app, from, to, Modifiers::NONE);

    assert!(app.ui.transform.is_none(), "Show Transform Controls must not reopen Free Transform on the committing press");
    let active = app.session.active().unwrap();
    assert_eq!(active.history.past_len(), before + 1);
    assert_eq!(active.history.undo_label(), Some("Free Transform"));
    assert_eq!(active.selected_layers(), vec![paint], "the same drag cannot select or move the layer under it");
    assert_eq!(bounds(&app, other), other_bounds);
    assert_eq!(bounds(&app, paint), photocraft_geom::Rect::new(150, 210, 210, 270), "only the pending scale was committed");

    // After releasing the committing press, a fresh drag on a Show Transform Controls handle still works.
    let corner = [210.0, 270.0];
    testing::press(&mut app, corner, Modifiers::NONE);
    testing::move_to(&mut app, [235.0, 295.0], Modifiers::NONE);
    assert!(app.ui.transform.is_some(), "a new handle drag after release still starts Free Transform");
    testing::release(&mut app, [235.0, 295.0], Modifiers::NONE);
}
