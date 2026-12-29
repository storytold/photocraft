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

/// An existing alpha named like the New destination is its own choice: Name stays disabled and empty, and Replace
/// keeps the channel instead of adding another.
#[test]
fn save_selection_existing_alpha_named_new_is_not_new() {
    check_destination("new", "alpha#0", true);
}

fn check_save_selection(replace: bool) {
    check_destination("Keep", "Keep", replace);
}

/// Saves an alpha called `existing`, opens the dialog and picks it by the choice value `choice`.
fn check_destination(existing: &str, choice: &str, replace: bool) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 40, "height": 40})).unwrap();
    app.run("select.all", json!({})).unwrap();
    app.run("select.saveSelection", json!({"name": existing})).unwrap();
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
    for (channel, disabled) in [(choice, true), ("new", false), (choice, true)] {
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
    assert_eq!(doc.channels[0].name, existing);
    if !replace {
        // The default New operation creates a channel without reusing the disabled draft name.
        assert_eq!(doc.channels.len(), 2);
        assert_ne!(doc.channels[1].name, "Draft");
        return;
    }
    assert_eq!(doc.channels.len(), 1);
    let app = h.state_mut();
    // A scripted command names the channel itself; "new" alone means no existing channel, so an alpha so named needs an index.
    let channel = if existing == "new" { json!({"alpha": 0}) } else { json!(existing) };
    app.run("select.saveSelection", json!({"channel": channel, "operation":"replace", "name":"Explicit"})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.channels[0].name, "Explicit");
}
