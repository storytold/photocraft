//! #17545: Enter with the Gradient tool opens the gradient preset picker at the pointer; Enter again closes it.
//! No History state. A focused text field keeps Enter for committing the field.

use egui::accesskit::Role;
use egui::{Key, Modifiers, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

/// A document with the Gradient tool, pointer at the canvas centre.
fn app(classic: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.ui.tool = Tool::Gradient;
    app.ui.tool_options.gradient_classic = classic;
    app.sync_views();
    crate::canvas::testing::shown(&mut app);
    let c = app.last_canvas_rect.center();
    let at = doc_at(&app, c);
    crate::canvas::testing::move_to(&mut app, at, Modifiers::NONE);
    app
}

fn doc_at(app: &PhotocraftApp, screen: Pos2) -> [f64; 2] {
    let view = crate::canvas::testing::view(app).expect("the canvas has a view");
    let p = view.to_doc(screen);
    [p.x, p.y]
}

fn enter(app: &mut PhotocraftApp) {
    crate::canvas::testing::key(app, Key::Enter, Modifiers::NONE);
}

fn picker_at(app: &PhotocraftApp) -> Option<Pos2> {
    crate::gradient_ui::enter_picker::opened_at(app)
}

fn history(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

#[test]
fn enter_opens_the_picker_at_the_pointer_in_both_modes() {
    for classic in [false, true] {
        let mut app = app(classic);
        let at = app.last_canvas_rect.center();
        let before = history(&app);
        assert!(picker_at(&app).is_none(), "classic={classic}: closed at first");
        enter(&mut app);
        assert_eq!(picker_at(&app), Some(at), "classic={classic}: open at the pointer");
        assert_eq!(history(&app), before, "classic={classic}: no History state");
    }
}

#[test]
fn a_second_enter_closes_the_picker() {
    let mut app = app(false);
    enter(&mut app);
    assert!(picker_at(&app).is_some());
    let before = history(&app);
    // Push Enter into the app context and run handle (same as the key route), without the window-host
    // inject path that can drop a press while the preset popup holds focus.
    let ctx = app.ctx().clone();
    ctx.input_mut(|i| {
        i.events.push(egui::Event::Key {
            key: Key::Enter,
            physical_key: Some(Key::Enter),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        });
    });
    crate::input::gradient_enter::handle(&mut app, &ctx);
    assert!(picker_at(&app).is_none(), "Enter closed it");
    assert_eq!(history(&app), before, "closing adds no History state");
}

#[test]
fn enter_with_a_text_field_focused_keeps_committing_the_field() {
    // Classic mode's Opacity field: focus it, type a value, Enter commits; the picker stays closed.
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = Tool::Gradient;
    app.ui.tool_options.gradient_classic = true;
    app.ui.tool_options.fill_opacity = 100.0;
    app.sync_views();
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 900.0)).with_step_dt(1.0 / 60.0).with_context(ctx).build_ui_state(
        |ui, app| {
            crate::input::gradient_enter::handle(app, ui.ctx());
            crate::panels::options_bar(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h.get_by_role_and_label(Role::SpinButton, "Opacity").click();
    h.run_steps(2);
    assert!(h.ctx.text_edit_focused(), "the Opacity field has focus");
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text("50".into()));
    h.run_steps(1);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(picker_at(h.state()).is_none(), "Enter did not open the picker");
    assert_eq!(h.state().ui.tool_options.fill_opacity, 50.0, "the field committed 50%");
}

#[test]
fn enter_during_a_drag_opens_nothing() {
    let mut app = app(false);
    let center = app.last_canvas_rect.center();
    let start = doc_at(&app, center);
    crate::canvas::testing::press(&mut app, start, Modifiers::NONE);
    assert!(app.canvas_tools.gradient.from.is_some(), "a drag is in progress");
    enter(&mut app);
    assert!(picker_at(&app).is_none(), "Enter during a drag keeps today's behaviour");
}

#[test]
fn enter_with_gradient_fill_handles_opens_nothing() {
    let mut app = app(false);
    app.run("gradient.fill.create", json!({"from": [50, 150], "to": [350, 150]})).unwrap();
    crate::canvas::testing::shown(&mut app);
    assert!(crate::gradient_ui::fill_layer_active(&app), "handles are on screen");
    enter(&mut app);
    assert!(picker_at(&app).is_none(), "Enter with fill handles keeps today's behaviour");
}
