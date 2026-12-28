//! Choosing an existing destination must not rename it with a draft name (#31816).

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

#[test]
fn save_selection_only_names_new_channels() {
    check_save_selection(false);
    check_save_selection(true);
}

fn check_save_selection(replace: bool) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 40, "height": 40})).unwrap();
    app.run("select.all", json!({})).unwrap();
    app.run("select.saveSelection", json!({"name": "Keep"})).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "select.saveSelection", json!({})).unwrap();
    let dialog = app.framework.dialogs.open_dialogs()[0].id;
    let mut h = egui_kittest::Harness::builder()
        .with_context(ctx.clone())
        .with_size(egui::vec2(1000.0, 800.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    for (channel, disabled) in [("Keep", true), ("new", false), ("Keep", true)] {
        let dialogs = &mut h.state_mut().framework.dialogs;
        if disabled {
            dialogs.set_json_field(&ctx, dialog, "name", json!("Draft")).unwrap();
        }
        dialogs.set_json_field(&ctx, dialog, "channel", json!(channel)).unwrap();
        h.run_steps(4);
        let name = h.get_by_role_and_label(Role::TextInput, "Name");
        assert_eq!(name.accesskit_node().is_disabled(), disabled);
        if disabled {
            assert!(name.accesskit_node().value().unwrap_or_default().is_empty());
        }
    }
    if replace {
        h.state_mut().framework.dialogs.set_json_field(&ctx, dialog, "operation", json!("replace")).unwrap();
        h.run_steps(4);
    }
    crate::dialogs::confirm(h.state_mut(), &ctx, dialog).unwrap();
    let doc = &h.state().session.active().unwrap().doc;
    assert_eq!(doc.channels[0].name, "Keep");
    if !replace {
        // The default New operation creates a channel without reusing the disabled draft name.
        assert_eq!(doc.channels.len(), 2);
        assert_ne!(doc.channels[1].name, "Draft");
        return;
    }
    assert_eq!(doc.channels.len(), 1);
    let app = h.state_mut();
    app.run("select.saveSelection", json!({"channel":"Keep", "operation":"replace", "name":"Explicit"})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.channels[0].name, "Explicit");
}
