//! Window › Workspace › New Workspace…: the name the dialog opens with (#29128).

use craft::behavior::dock::WorkspaceKeeps;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// Opens the dialog, types `text` without a click, presses `key`, and says which workspaces are saved then.
fn answer(h: &mut H, text: &str, key: egui::Key) -> Vec<String> {
    let app = h.state_mut();
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "window.workspace.newWorkspace", json!({})).unwrap();
    h.run_steps(4);
    if !text.is_empty() {
        h.event(egui::Event::Text(text.into()));
        h.run_steps(2);
    }
    h.key_press(key);
    h.run_steps(6);
    assert!(!h.state().dialog_open(), "{key:?} closes the dialog");
    h.state().workspaces.set.saved.iter().map(|w| w.name.clone()).collect()
}

#[test]
fn new_workspace_opens_on_the_next_free_untitled_name_selected() {
    let app = Box::new(PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default()));
    let mut h: H = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());

    assert_eq!(answer(&mut h, "", egui::Key::Enter), ["Untitled-1"], "Enter saves the offered name");
    assert_eq!(h.state().workspaces.set.saved[0].keeps, WorkspaceKeeps::NONE, "no box is on");
    assert_eq!(answer(&mut h, "Draft", egui::Key::Escape), ["Untitled-1"], "cancelled");
    assert_eq!(answer(&mut h, "", egui::Key::Enter), ["Untitled-1", "Untitled-2"], "the cancelled name does not come back");
    assert_eq!(answer(&mut h, "Mine", egui::Key::Enter), ["Untitled-1", "Untitled-2", "Mine"], "typing replaces the name");
}
