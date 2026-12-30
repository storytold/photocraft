//! Choosing an existing destination must not rename it with a draft name (#31816), and the channel chosen is the one
//! OK and a recorded step write to.

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply, handle};

const SAVE: &str = "select.saveSelection";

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

/// A document with the alpha channels `alphas`, each holding the whole canvas, and then a smaller selection.
fn app_with(alphas: &[&str]) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    new_document(&mut app, alphas);
    app
}

fn new_document(app: &mut PhotocraftApp, alphas: &[&str]) {
    app.run("file.new", json!({"width": 40, "height": 40})).unwrap();
    app.run("select.all", json!({})).unwrap();
    for name in alphas {
        app.run(SAVE, json!({"name": name})).unwrap();
    }
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    app.sync_views();
}

fn call(app: &mut PhotocraftApp, method: &str, params: Value) {
    let ctx = app.ctx().clone();
    let (request, _answer) = ControlRequest::new(method, params);
    let Reply::Done(reply) = handle(app, &ctx, &request) else { panic!("{method} replies at once") };
    assert_eq!(reply["ok"], true, "{method}: {reply}");
}

/// Chooses `channel` and Replace in Save Selection by dialog automation, and confirms.
fn replace_by_automation(app: &mut PhotocraftApp, channel: &str) {
    call(app, "ui.menu.invoke", json!({"id": SAVE}));
    for (field, value) in [("channel", channel), ("operation", "replace")] {
        call(app, "ui.dialog.set", json!({"dialog": "top", "field": field, "value": value}));
    }
    call(app, "ui.dialog.confirm", json!({"dialog": "top"}));
}

/// The channel names, in panel order, of those no longer holding the whole canvas.
fn replaced(app: &PhotocraftApp) -> Vec<String> {
    let doc = &app.session.active().unwrap().doc;
    let outside = photocraft_geom::Rect::new(30, 30, 31, 31);
    doc.channels.iter().filter(|c| c.surface.read_region(outside).first() == Some(&0.0)).map(|c| c.name.clone()).collect()
}

/// A channel name is its own destination id, also when it looks like an id the dialog makes up.
#[test]
fn save_selection_ids_never_collide_with_channel_names() {
    for (alphas, choice, chosen) in [
        (["Red", "alpha#0"], "alpha#0", "alpha#0"),
        (["Red", "alpha#0"], "Red", "Red"),
        (["new", "alpha#0"], "alpha#0", "alpha#0"),
        (["new", "alpha#0"], "alpha#0#", "new"),
    ] {
        let mut app = app_with(&alphas);
        replace_by_automation(&mut app, choice);
        assert_eq!(replaced(&app), [chosen], "{choice} of {alphas:?}");
        assert_eq!(app.session.active().unwrap().doc.channels.len(), alphas.len());
    }
}

/// The later channel of a repeated name is chosen by its position.
#[test]
fn save_selection_reaches_a_later_channel_of_a_repeated_name() {
    let mut app = app_with(&["Sky", "Sky"]);
    replace_by_automation(&mut app, "alpha#1");
    let doc = &app.session.active().unwrap().doc;
    let outside = photocraft_geom::Rect::new(30, 30, 31, 31);
    let kept: Vec<bool> = doc.channels.iter().map(|c| c.surface.read_region(outside).first() != Some(&0.0)).collect();
    assert_eq!(kept, [true, false]);
}

/// A step recorded from the dialog names its channel, so it replaces that channel wherever it is in the panel.
#[test]
fn a_recorded_save_selection_follows_its_channel_when_the_order_changes() {
    for name in ["Sky", "none", "Red", "new"] {
        let mut app = app_with(&[name]);
        let id = if name == "new" { "alpha#0" } else { name };
        app.run("actions.record", json!({"name": "Replace"})).unwrap();
        replace_by_automation(&mut app, id);
        app.run("actions.stop", json!({})).unwrap();

        new_document(&mut app, &["Keep", name]);
        app.run("actions.play", json!({"action": "Replace"})).unwrap();
        assert_eq!(replaced(&app), [name]);
    }
}
