//! #14616: Edit › Toolbar… opens the Customize Toolbar dialog: the help text, a Toolbar list and an Extra Tools list of
//! tool groups from the stored layout, Done (the default, Enter), Cancel (Escape), Restore Defaults and Clear Tools.
//! Restore Defaults and Clear Tools change only the dialog until Done; Cancel leaves the toolbar as it was. No history
//! state; it opens with no document; its state is the `toolbar` and `extras` fields over the control channel.

use egui::Key;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_engine::prefs::ToolbarLayout;
use serde_json::{Value, json};

use super::*;
use crate::control::{ControlRequest, Reply, handle};
use crate::dialogs::testing::{cancel, confirm};

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default())
}

/// Edit › Toolbar… as the menu runs it; the dialog's id.
fn open(app: &mut PhotocraftApp) -> DialogId {
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(app, &ctx, "edit.toolbar", json!({})).expect("Edit › Toolbar… opens a dialog");
    assert!(reply["dialog"].is_string(), "the reply names the dialog: {reply}");
    dialog(app).id()
}

fn dialog(app: &PhotocraftApp) -> &CustomizeToolbarDialog {
    app.framework.dialogs.get::<CustomizeToolbarDialog>().expect("Customize Toolbar is open")
}

fn edit(app: &mut PhotocraftApp) -> &mut Lists {
    &mut app.framework.dialogs.get_mut::<CustomizeToolbarDialog>().expect("Customize Toolbar is open").lists
}

fn stored(app: &PhotocraftApp) -> ToolbarLayout {
    app.session.prefs().toolbar.layout()
}

fn defaults() -> ToolbarLayout {
    ToolbarCustomization::default().layout()
}

fn call(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (request, _rx) = ControlRequest::new(method, params);
    match handle(app, &ctx, &request) {
        Reply::Done(value) => value,
        _ => panic!("{method} replies at once"),
    }
}

#[test]
fn edit_toolbar_opens_customize_toolbar_on_the_stored_layout_with_no_document() {
    let mut app = app();
    assert!(app.session.active().is_none(), "no document open");
    let id = open(&mut app);
    assert_eq!(dialog(&app).lists, Lists { toolbar: defaults().toolbar, extras: defaults().extras });
    assert!(dialog(&app).lists.extras.is_empty(), "Extra Tools is empty by default");
    cancel(&mut app, id).unwrap();
    // A customised layout shows as stored.
    app.run("edit.toolbar", json!({"extras": [["Zoom"]]})).unwrap();
    open(&mut app);
    assert_eq!(dialog(&app).lists.extras, [["Zoom"]]);
    assert!(!dialog(&app).lists.toolbar.iter().flatten().any(|t| t == "Zoom"), "Zoom left the Toolbar list");
}

#[test]
fn clear_tools_moves_every_group_to_extra_tools_and_done_allows_an_empty_toolbar() {
    let mut app = app();
    app.run("edit.toolbar", json!({"extras": [["Zoom"]]})).unwrap();
    let id = open(&mut app);
    let before = dialog(&app).lists.clone();
    edit(&mut app).clear_tools();
    let mut expected = before.toolbar.clone();
    expected.extend(before.extras);
    assert!(dialog(&app).lists.toolbar.is_empty());
    assert_eq!(dialog(&app).lists.extras, expected, "every group, in order");
    confirm(&mut app, id).unwrap();
    let layout = stored(&app);
    assert!(layout.toolbar.is_empty(), "Done with an empty Toolbar list is allowed");
    assert_eq!(layout.extras, expected);
}

#[test]
fn restore_defaults_and_clear_tools_change_only_the_dialog_until_done() {
    let mut app = app();
    app.run("edit.toolbar", json!({"extras": [["Zoom"], ["Hand", "RotateView"]]})).unwrap();
    let custom = stored(&app);
    // Restore Defaults, then Cancel: the toolbar stays as it was.
    let id = open(&mut app);
    edit(&mut app).restore_defaults();
    assert_eq!(dialog(&app).lists, Lists { toolbar: defaults().toolbar, extras: defaults().extras });
    assert_eq!(stored(&app), custom, "nothing is stored before Done");
    cancel(&mut app, id).unwrap();
    assert_eq!(stored(&app), custom);
    // Clear Tools, then Cancel: the same.
    let id = open(&mut app);
    edit(&mut app).clear_tools();
    cancel(&mut app, id).unwrap();
    assert_eq!(stored(&app), custom);
    // Restore Defaults, then Done: the defaults.
    let id = open(&mut app);
    edit(&mut app).restore_defaults();
    confirm(&mut app, id).unwrap();
    assert_eq!(stored(&app), defaults());
}

#[test]
fn done_adds_no_history_state() {
    let mut app = app();
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    let steps = app.session.active().unwrap().history.entries().len();
    let id = open(&mut app);
    edit(&mut app).clear_tools();
    confirm(&mut app, id).unwrap();
    assert!(stored(&app).toolbar.is_empty(), "Done stored the layout");
    assert_eq!(app.session.active().unwrap().history.entries().len(), steps);
}

#[test]
fn the_dialog_is_read_and_set_over_the_control_channel() {
    let mut app = app();
    let id = open(&mut app);
    let dialogs = call(&mut app, "ui.inspect", json!({}))["result"]["dialogs"].as_array().cloned().unwrap_or_default();
    let listed = dialogs.into_iter().find(|d| d["fields"]["__command"] == "edit.toolbar").expect("ui.inspect lists the dialog");
    assert_eq!(listed["fields"]["toolbar"], json!(defaults().toolbar));
    let target = json!(id.value().to_string());
    // A value that is no list of groups of tool names is refused and changes nothing.
    for (field, bad) in [("toolbar", json!("Move")), ("extras", json!({"a": 1})), ("toolbar", json!([["Move"], 3])), ("toolbar", json!([["NoSuchTool"]]))] {
        let reply = call(&mut app, "ui.dialog.set", json!({"dialog": target, "field": field, "value": bad}));
        assert!(reply.get("error").is_some() || reply["ok"] == false, "{field} = {bad} is refused: {reply}");
    }
    assert_eq!(dialog(&app).lists.toolbar, defaults().toolbar, "the refused values left the list alone");
    for (field, value) in [("toolbar", json!([["Brush", "Pencil"], ["Move"]])), ("extras", json!([["Zoom"]]))] {
        let reply = call(&mut app, "ui.dialog.set", json!({"dialog": target, "field": field, "value": value}));
        assert!(reply.get("error").is_none() && reply["ok"] != false, "{field}: {reply}");
    }
    let reply = call(&mut app, "ui.dialog.confirm", json!({"dialog": target}));
    assert!(reply.get("error").is_none() && reply["ok"] != false, "{reply}");
    assert!(app.framework.dialogs.get::<CustomizeToolbarDialog>().is_none(), "Done closed it");
    let layout = stored(&app);
    assert_eq!(layout.toolbar[..2], [vec!["Brush".to_string(), "Pencil".to_string()], vec!["Move".to_string()]]);
    assert!(layout.extras.contains(&vec!["Zoom".to_string()]));
}

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness() -> H {
    let app = app();
    let h = Harness::builder()
        .with_size(egui::vec2(1200.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h
}

fn open_drawn(h: &mut H) {
    open(h.state_mut());
    h.run_steps(4);
}

/// The reference frames each group, with a gap between groups: one group's last row and the next group's first row
/// are further apart than two rows of one group.
#[test]
fn groups_are_set_apart() {
    let mut h = harness();
    open_drawn(&mut h);
    let top = |h: &H, name: &str| h.get_by_label(name).rect().top();
    let in_group = top(&h, "Artboard Tool") - top(&h, "Move Tool");
    let across = top(&h, "Rectangular Marquee Tool") - top(&h, "Artboard Tool");
    assert!(in_group > 0.0, "Artboard Tool follows Move Tool");
    assert!(across > in_group + 4.0, "the next group starts after a gap: {across} vs {in_group} within a group");
}

#[test]
fn the_dialog_shows_its_lists_and_buttons_and_its_buttons_and_keys_work() {
    let mut h = harness();
    open_drawn(&mut h);
    for label in
        ["Customize Toolbar", HELP, "Toolbar", "Extra Tools", "Done", "Cancel", "Restore Defaults", "Clear Tools", "Move Tool", "Rectangular Marquee Tool"]
    {
        assert!(h.query_by_label_contains(label).is_some(), "{label} is shown");
    }
    h.get_by_label("Clear Tools").click();
    h.run_steps(3);
    assert!(dialog(h.state()).lists.toolbar.is_empty(), "Clear Tools empties the Toolbar list");
    h.get_by_label("Restore Defaults").click();
    h.run_steps(3);
    assert_eq!(dialog(h.state()).lists.toolbar, defaults().toolbar, "Restore Defaults puts the default groups back");
    // Escape is Cancel.
    h.get_by_label("Clear Tools").click();
    h.run_steps(3);
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(h.state().framework.dialogs.get::<CustomizeToolbarDialog>().is_none(), "Escape closed it");
    assert_eq!(stored(h.state()), defaults(), "and stored nothing");
    // Enter is Done (with no button focused: a focused button takes Enter itself).
    open_drawn(&mut h);
    edit(h.state_mut()).clear_tools();
    h.run_steps(3);
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!(h.state().framework.dialogs.get::<CustomizeToolbarDialog>().is_none(), "Enter closed it");
    assert!(stored(h.state()).toolbar.is_empty(), "and committed it");
}
