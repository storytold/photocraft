//! View › Pixel Aspect Ratio › Custom Pixel Aspect Ratio…: the name the dialog opens with, and the empty name.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use crate::PhotocraftApp;

const CUSTOM: &str = "view.pixelAspectRatio.custom";
const DELETE: &str = "view.pixelAspectRatio.delete";

type H = Harness<'static, Box<PhotocraftApp>>;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.sync_views();
    app
}

fn invoke(app: &mut PhotocraftApp, id: &str, params: Value) -> Result<Value, String> {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, params)
}

/// The label of the menu row `id`, when the submenu has it.
fn label(app: &PhotocraftApp, id: &str) -> Option<String> {
    crate::menus::menu_rows(app).into_iter().find(|r| r.command.id == id).map(|r| r.label)
}

fn harness() -> H {
    let app = app();
    let h = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h
}

fn open(h: &mut H) {
    invoke(h.state_mut(), CUSTOM, json!({})).unwrap();
    h.run_steps(4);
}

fn press_ok(h: &mut H) {
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(6);
}

#[test]
fn the_dialog_opens_on_untitled_selected_every_time() {
    let mut h = harness();
    open(&mut h);
    press_ok(&mut h);
    assert_eq!(label(h.state(), "view.pixelAspectRatio.saved.Untitled").as_deref(), Some("Untitled (1)"));

    // Typing without a click replaces the whole name.
    open(&mut h);
    h.event(egui::Event::Text("Cinema".into()));
    h.run_steps(2);
    press_ok(&mut h);
    assert_eq!(label(h.state(), "view.pixelAspectRatio.saved.Cinema").as_deref(), Some("Cinema (1)"));

    // The last name is not remembered.
    open(&mut h);
    h.event(egui::Event::Text("Wide".into()));
    h.run_steps(2);
    press_ok(&mut h);
    assert_eq!(label(h.state(), "view.pixelAspectRatio.saved.Wide").as_deref(), Some("Wide (1)"));
}

#[test]
fn an_empty_name_is_saved_chosen_restored_and_deleted() {
    let mut app = app();
    let id = "view.pixelAspectRatio.saved.";
    assert!(invoke(&mut app, CUSTOM, json!({"ratio": 3})).is_err(), "no name at all");
    assert!(invoke(&mut app, CUSTOM, json!({"name": "  ", "ratio": 3})).is_err(), "only spaces");
    invoke(&mut app, CUSTOM, json!({"name": "", "ratio": 3})).unwrap();
    assert_eq!(label(&app, id).as_deref(), Some(" (3)"));

    invoke(&mut app, "view.pixelAspectRatio.square", json!({})).unwrap();
    invoke(&mut app, id, json!({})).unwrap();
    assert_eq!(app.ui.view.display_aspect(), 3.0);

    let saved = app.session.prefs().clone();
    let mut next = self::app();
    next.session.prefs.edit(|p| *p = saved);
    crate::workspace_ui::load(&mut next);
    assert_eq!(label(&next, id).as_deref(), Some(" (3)"), "kept across a restart");

    invoke(&mut next, DELETE, json!({"preset": "saved."})).unwrap();
    assert_eq!(label(&next, id), None);
}
