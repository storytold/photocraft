//! Window › Workspace › New Workspace…: the name the dialog opens with (#29128).

use craft::behavior::dock::WorkspaceKeeps;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// Opens the dialog and types `text` without a click.
fn open(h: &mut H, text: &str) {
    let app = h.state_mut();
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "window.workspace.newWorkspace", json!({})).unwrap();
    h.run_steps(4);
    if !text.is_empty() {
        h.event(egui::Event::Text(text.into()));
        h.run_steps(2);
    }
}

/// Presses `key`, which closes the dialog, and says which workspaces are saved then.
fn close(h: &mut H, key: egui::Key) -> Vec<String> {
    h.key_press(key);
    h.run_steps(6);
    assert!(!h.state().dialog_open(), "{key:?} closes the dialog");
    h.state().workspaces.set.saved.iter().map(|w| w.name.clone()).collect()
}

#[test]
fn new_workspace_opens_on_the_next_free_untitled_name_selected() {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let mut h: H = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());

    open(&mut h, "Mine");
    assert_eq!(close(&mut h, egui::Key::Enter), ["Mine"], "typing replaces the name");
    // Another name does not count, nor does a cancelled one; its ticked box does not come back either.
    open(&mut h, "Draft");
    h.get_by_role_and_label(Role::CheckBox, "Toolbar").click();
    h.run_steps(2);
    assert_eq!(close(&mut h, egui::Key::Escape), ["Mine"], "cancelled");
    open(&mut h, "");
    assert_eq!(close(&mut h, egui::Key::Enter), ["Mine", "Untitled-1"], "Enter saves the offered name");
    // A name in another case is taken too: OK would replace that workspace.
    open(&mut h, "untitled-2");
    close(&mut h, egui::Key::Enter);
    open(&mut h, "");
    assert_eq!(close(&mut h, egui::Key::Enter), ["Mine", "Untitled-1", "untitled-2", "Untitled-3"]);
    assert!(h.state().workspaces.set.saved.iter().all(|w| w.keeps == WorkspaceKeeps::NONE), "the boxes are off on every open");
}
