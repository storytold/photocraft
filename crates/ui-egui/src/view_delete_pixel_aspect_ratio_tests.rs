//! View › Pixel Aspect Ratio › Delete Pixel Aspect Ratio…: a dialog and a command that take any entry but Square off
//! the submenu's list, without touching the documents.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;

const DELETE: &str = "view.pixelAspectRatio.delete";
const CUSTOM: &str = "view.pixelAspectRatio.custom";
const RESET: &str = "view.pixelAspectRatio.reset";
const PATH: [&str; 2] = ["View", "Pixel Aspect Ratio"];

type H = Harness<'static, Box<PhotocraftApp>>;

fn app_with_document() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.sync_views();
    app
}

fn invoke(app: &mut PhotocraftApp, id: &str, params: Value) -> Result<Value, String> {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, params)
}

/// The submenu's item ids in order, separators left out.
fn submenu(app: &PhotocraftApp) -> Vec<String> {
    crate::menus::menu_rows(app).into_iter().filter(|r| r.path == PATH && r.label != "---").map(|r| r.command.id).collect()
}

/// The submenu's ratio entries: every item but Custom…, Delete… and Reset….
fn entries(app: &PhotocraftApp) -> Vec<String> {
    submenu(app).into_iter().filter(|id| id != CUSTOM && id != DELETE && id != RESET).collect()
}

fn row(app: &PhotocraftApp, id: &str) -> craft::menu::Row {
    let rows = crate::menus::menu_rows(app);
    crate::menus::row(&rows, id).unwrap_or_else(|| panic!("{id} is in the menu")).clone()
}

fn history(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

#[test]
fn delete_follows_custom_and_greys_without_a_document_or_with_only_square_left() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let items = submenu(&app);
    let custom = items.iter().position(|id| id == CUSTOM).unwrap();
    assert_eq!(items.get(custom + 1).map(String::as_str), Some(DELETE), "Delete… comes right after Custom…");
    assert!(row(&app, DELETE).shortcut.is_none());
    assert!(!row(&app, DELETE).enabled, "greyed with no document");
    assert!(invoke(&mut app, DELETE, json!({"preset": "d1DvNtsc"})).is_err(), "and refused");

    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.sync_views();
    assert!(row(&app, DELETE).enabled);
    for id in entries(&app).iter().filter(|id| !id.ends_with(".square")) {
        let key = id.strip_prefix("view.pixelAspectRatio.").unwrap();
        invoke(&mut app, DELETE, json!({"preset": key})).unwrap();
    }
    assert_eq!(entries(&app), ["view.pixelAspectRatio.square"], "Square stays");
    assert!(!row(&app, DELETE).enabled, "greyed with only Square left");
    assert!(row(&app, CUSTOM).enabled, "Custom… stays live");
    assert!(invoke(&mut app, DELETE, json!({})).is_err(), "nothing to delete: no dialog");
}

#[test]
fn the_command_deletes_any_entry_but_square_in_place_and_adds_no_history() {
    let mut app = app_with_document();
    invoke(&mut app, CUSTOM, json!({"name": "Cinema", "ratio": 1.25})).unwrap();
    invoke(&mut app, CUSTOM, json!({"name": "Unit", "ratio": 1.0})).unwrap();
    invoke(&mut app, "view.pixelAspectRatio.square", json!({})).unwrap();
    let before = entries(&app);
    assert!(before.contains(&"view.pixelAspectRatio.saved.Cinema".to_owned()), "saved ratios are listed: {before:?}");
    let steps = history(&app);
    let menu_key = crate::menus::facts::key(&app);

    // A factory entry by id, a saved ratio by name, a saved factor-1 ratio by key.
    for (preset, gone) in [("d1DvPalWidescreen", "d1DvPalWidescreen"), ("Cinema", "saved.Cinema"), ("saved.Unit", "saved.Unit")] {
        invoke(&mut app, DELETE, json!({"preset": preset})).unwrap_or_else(|e| panic!("{preset}: {e}"));
        let gone = format!("view.pixelAspectRatio.{gone}");
        assert!(!entries(&app).contains(&gone), "{preset} left the submenu");
    }
    let kept: Vec<String> = before.iter().filter(|id| !id.ends_with("d1DvPalWidescreen") && !id.contains(".saved.")).cloned().collect();
    assert_eq!(entries(&app), kept, "the rest keep their order");
    assert_ne!(crate::menus::facts::key(&app), menu_key, "the menus are built again");
    assert_eq!(history(&app), steps, "no history state");
    assert_eq!(app.ui.view.pixel_aspect, "square", "the view keeps its ratio");

    let listed = entries(&app);
    for bad in [json!({"preset": "square"}), json!({"preset": "Square Pixels"}), json!({"preset": "nope"}), json!({"other": 1}), json!({"preset": 2})] {
        assert!(invoke(&mut app, DELETE, bad.clone()).is_err(), "{bad} is refused");
    }
    assert!(invoke(&mut app, DELETE, json!({"preset": "d1DvPalWidescreen"})).is_err(), "an entry deleted already is unknown");
    assert_eq!(entries(&app), listed, "refusals change nothing");
}

#[test]
fn deleting_the_ratio_in_use_keeps_the_view_and_checks_custom() {
    let mut app = app_with_document();
    invoke(&mut app, "view.pixelAspectRatio.anamorphic2To1", json!({})).unwrap();
    let aspect = app.ui.view.display_aspect();
    assert!(aspect > 1.0);
    assert_eq!(row(&app, CUSTOM).kind.checked(), Some(false));
    invoke(&mut app, DELETE, json!({"preset": "anamorphic2To1"})).unwrap();
    assert_eq!(app.ui.view.display_aspect(), aspect, "the view stays corrected");
    assert_eq!(row(&app, CUSTOM).kind.checked(), Some(true), "Custom… takes the check");
    let rows = crate::menus::menu_rows(&app);
    assert!(!rows.iter().any(|r| r.path == PATH && r.command.id != CUSTOM && r.kind.checked() == Some(true)), "no entry is checked");
    // The deleted entry's id is not an entry any more.
    assert!(invoke(&mut app, "view.pixelAspectRatio.anamorphic2To1", json!({})).is_err());
}

#[test]
fn the_list_is_kept_across_a_restart() {
    let mut app = app_with_document();
    invoke(&mut app, CUSTOM, json!({"name": "Cinema", "ratio": 1.25})).unwrap();
    invoke(&mut app, DELETE, json!({"preset": "hdv1080"})).unwrap();
    let listed = entries(&app);
    let saved = app.session.prefs().clone();

    let mut next = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    assert_ne!(entries(&next), listed);
    next.session.prefs.edit(|p| *p = saved);
    crate::workspace_ui::load(&mut next);
    assert_eq!(entries(&next), listed);
}

fn harness(app: Box<PhotocraftApp>) -> H {
    let h = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h
}

fn open(h: &mut H) -> DialogId {
    let reply = invoke(h.state_mut(), DELETE, json!({})).unwrap();
    let want = reply["dialog"].as_str().unwrap().to_owned();
    let dialog = h.state().framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|d| d.value().to_string() == want).unwrap();
    h.run_steps(4);
    dialog
}

fn picked(h: &H, dialog: DialogId) -> Value {
    let form = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(dialog).unwrap();
    serde_json::to_value(form.fields()).unwrap()["preset"].clone()
}

fn pick(h: &mut H, dialog: DialogId, preset: &str) -> Result<(), String> {
    let ctx = h.ctx.clone();
    let set = h.state_mut().framework.dialogs.set_json_field(&ctx, dialog, "preset", json!(preset)).map_err(|e| format!("{e:?}"));
    h.run_steps(2);
    set
}

#[test]
fn the_dialog_opens_on_the_first_deletable_entry_and_deletes_the_pick() {
    let mut app = app_with_document();
    invoke(&mut app, CUSTOM, json!({"name": "Cinema", "ratio": 1.25})).unwrap();
    invoke(&mut app, "view.pixelAspectRatio.anamorphic2To1", json!({})).unwrap();
    let mut h = harness(app);
    let before = entries(h.state());
    let steps = history(h.state());

    let dialog = open(&mut h);
    assert!(h.query_all_by_label("Delete Pixel Aspect Ratio").next().is_some(), "the title");
    for button in ["Delete", "Cancel"] {
        assert!(h.query_by_role_and_label(Role::Button, button).is_some(), "the {button} button");
    }
    let preset = h
        .query_all_by_role(Role::ComboBox)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Preset"))
        .expect("the Preset dropdown")
        .rect();
    let delete = h.get_by_role_and_label(Role::Button, "Delete").rect();
    let cancel = h.get_by_role_and_label(Role::Button, "Cancel").rect();
    assert!(delete.left() >= preset.right(), "Delete is right of the dropdown");
    assert!(cancel.top() >= delete.bottom(), "Cancel is below Delete");
    assert_eq!(picked(&h, dialog), json!("d1DvNtsc"), "the first deletable entry, not the ratio in use");
    assert!(pick(&mut h, dialog, "square").is_err(), "Square Pixels can't be picked");
    pick(&mut h, dialog, "saved.Cinema").expect("a saved ratio is listed");
    pick(&mut h, dialog, "d1DvPal").unwrap();

    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, dialog).unwrap();
    h.run_steps(4);
    let kept: Vec<String> = before.iter().filter(|id| !id.ends_with(".d1DvPal")).cloned().collect();
    assert_eq!(entries(h.state()), kept, "only the pick left, at once");
    assert_eq!(history(h.state()), steps, "no history state");
}

#[test]
fn cancel_changes_nothing_after_another_pick() {
    let mut h = harness(app_with_document());
    let before = entries(h.state());
    let dialog = open(&mut h);
    pick(&mut h, dialog, "dvcproHd1080").unwrap();
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, dialog).unwrap();
    h.run_steps(4);
    assert!(h.state().framework.dialogs.open_dialogs().is_empty());
    assert_eq!(entries(h.state()), before);
}
