//! #30854: Edit › Presets › Migrate Presets without a file opens an information box with OK, on the Home screen and with
//! a document open, instead of failing with a parameter error.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::shortcut_dispatch::tests::{app_harness, tap};

/// The automation rule for this item: refused with parameters, so the box must open without passing any.
fn only_without_parameters(id: &str, params: &serde_json::Value) -> photocraft_engine::Result<()> {
    let refused = id == "edit.presets.migratePresets" && *params != json!({});
    if refused { Err(photocraft_engine::EngineError::Other(format!("refused with {params}"))) } else { Ok(()) }
}

#[test]
fn migrate_presets_opens_a_box_that_enter_and_escape_close() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let services = crate::Services {
        automation_authorize: Some(only_without_parameters),
        automation_command: Some(Box::new(only_without_parameters)),
        ..Default::default()
    };
    let mut h = app_harness(PhotocraftApp::new(photocraft_engine::Session::new(), services));
    for (document, key) in [(false, Key::Enter), (true, Key::Escape)] {
        if document {
            h.state_mut().run("file.new", json!({"width": 16, "height": 16})).unwrap();
            h.run_steps(4);
        }
        let steps = |app: &PhotocraftApp| app.session.active().map(|st| st.history.past_len());
        let before = steps(h.state());
        let ctx = h.ctx.clone();
        let mut invoke = |params: serde_json::Value| {
            let request = json!({"id": "edit.presets.migratePresets", "params": params});
            let (request, _rx) = crate::control::ControlRequest::new("ui.menu.invoke", request);
            let crate::control::Reply::Done(reply) = crate::control::handle(h.state_mut(), &ctx, &request) else {
                panic!("the menu item replies at once");
            };
            (reply, h.state().dialog_open())
        };
        let (reply, open) = invoke(json!({"path": "presets.json"}));
        assert!(reply["ok"] == false && !open, "document {document}: a path is refused without a box: {reply}");
        let (reply, _) = invoke(json!({}));
        assert_eq!(reply["ok"], true, "document {document}: {reply}");
        h.run_steps(4);
        let alert = h.get_by_role_and_label(Role::Dialog, "PhotoCraft");
        assert!(alert.query_by_label_contains("no presets to migrate").is_some(), "document {document}: the box says why");
        // Close is the title bar's own button.
        let buttons: Vec<_> = alert.query_all_by_role(Role::Button).filter_map(|b| b.accesskit_node().label()).filter(|label| label != "Close").collect();
        assert_eq!(buttons, ["OK"], "document {document}: OK is the only answer");
        tap(&mut h, key, Modifiers::NONE);
        assert!(!h.state().dialog_open(), "document {document}: {key:?} closes the box");
        assert!(!h.state().ui.status_error, "document {document}: {}", h.state().ui.status);
        assert_eq!(steps(h.state()), before, "document {document}: no history step");
    }
}
