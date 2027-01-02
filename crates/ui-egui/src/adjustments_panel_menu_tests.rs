//! #27421: the Adjustments panel has a panel menu that lists the adjustments in the Layer menu's four groups, without
//! "…" and without shortcuts, greyed like their commands, followed by only the dock's Close and Close Tab Group.

use craft::ui::runtime::commands::CommandRef;
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::{adjustments_menu_ui, registry};

type H = Harness<'static, Box<PhotocraftApp>>;

/// The entries in the reference order: its four groups.
const GROUPS: [&[&str]; 4] = [
    &["Light", "Color and vibrance", "Clarity and dehaze", "Grain"],
    &["Levels", "Curves", "Exposure"],
    &["Hue/Saturation", "Color Balance", "Black & White", "Photo Filter", "Channel Mixer", "Color Lookup", "Selective Color"],
    &["Invert", "Posterize", "Threshold", "Gradient Map"],
];

fn app(with_document: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.prefs.edit(|prefs| prefs.interface.language = "en".into());
    if with_document {
        app.run("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    }
    app.run("window.panel.adjustments", json!({"show": true})).unwrap();
    app
}

/// The rows the registry gives the panel: names per group, `None` for a separator.
fn groups(app: &PhotocraftApp) -> Vec<Vec<String>> {
    let entry = registry::entry("adjustments").expect("the panel is registered");
    let mut groups = vec![Vec::new()];
    for row in (entry.rows)(app) {
        match row {
            craft::ui::menu::PanelRow::Separator => groups.push(Vec::new()),
            craft::ui::menu::PanelRow::Labelled(label, _) => groups.last_mut().unwrap().push(label.as_str().to_owned()),
            other => panic!("unexpected row {other:?}"),
        }
    }
    groups
}

#[test]
fn the_registry_lists_the_adjustments_in_four_groups_without_dots() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let app = app(true);
    let expected: Vec<Vec<String>> = GROUPS.iter().map(|g| g.iter().map(|s| s.to_string()).collect()).collect();
    assert_eq!(groups(&app), expected);
}

#[test]
fn an_entry_is_greyed_exactly_when_its_command_is() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for with_document in [false, true] {
        let app = app(with_document);
        let states = adjustments_menu_ui::command_states(&app);
        assert_eq!(states.len(), 18, "one state per adjustment listed");
        for (command, state) in &states {
            let on = crate::menus::is_enabled(&app, &command.id);
            assert_eq!(*state, craft::ui::runtime::commands::CommandState::new().enabled(on), "{} (document: {with_document})", command.id);
            if !with_document {
                assert!(!on, "{} is greyed with no document", command.id);
            }
        }
        if with_document {
            assert!(states.iter().any(|(c, s)| c.id.ends_with(".invert") && *s == craft::ui::runtime::commands::CommandState::new().enabled(true)));
        }
    }
}

#[test]
fn a_fired_entry_runs_the_command_and_other_commands_are_not_its_own() {
    let mut app = app(true);
    let ctx = app.ctx().clone();
    let before = app.session.active().unwrap().doc.layers.len();
    // The Layer menu's own entry fires the bare id and keeps its way through the menu.
    assert!(!adjustments_menu_ui::run_fired(&mut app, &ctx, &CommandRef::new("layer.newAdjustmentLayer.invert")));
    assert_eq!(app.session.active().unwrap().doc.layers.len(), before);
    let fired = CommandRef::with_params("layer.newAdjustmentLayer.invert", json!({"from": "adjustmentsPanel"}));
    assert!(adjustments_menu_ui::run_fired(&mut app, &ctx, &fired));
    assert_eq!(app.session.active().unwrap().doc.layers.len(), before + 1, "the layer is made at once");
    assert!(!adjustments_menu_ui::run_fired(&mut app, &ctx, &CommandRef::new("history.stepBackward")));
}

/// A control request handled by `control::handle`: the reply's result.
fn control(app: &mut PhotocraftApp, method: &str, params: serde_json::Value) -> serde_json::Value {
    let ctx = app.ctx().clone();
    let (request, _reply) = crate::control::ControlRequest::new(method, params);
    let crate::control::Reply::Done(result) = crate::control::handle(app, &ctx, &request) else { panic!("{method} did not finish") };
    result
}

/// The row `id` of the panel menu as `ui.inspect` lists it: its `params`.
fn listed_params(app: &mut PhotocraftApp, id: &str) -> serde_json::Value {
    let reply = control(app, "ui.inspect", json!({}));
    let rows = reply["result"]["panelMenus"]["adjustments"].as_array().expect("ui.inspect lists the panel menu").clone();
    rows.iter().find(|row| row["id"] == id).unwrap_or_else(|| panic!("{id} is listed: {rows:?}"))["params"].clone()
}

#[test]
fn a_row_runs_through_ui_menu_invoke_with_the_params_ui_inspect_lists_for_it() {
    let mut app = app(true);
    let id = "layer.newAdjustmentLayer.invert";
    let params = listed_params(&mut app, id);
    assert_eq!(params, json!({"from": "adjustmentsPanel"}), "the row advertises the marker");
    let before = app.session.active().unwrap().doc.layers.len();
    let result = control(&mut app, "ui.menu.invoke", json!({"id": id, "params": params}));
    assert_eq!(result["ok"], true, "the advertised params run the row: {result}");
    assert_eq!(app.session.active().unwrap().doc.layers.len(), before + 1, "the layer is made at once, as the row does");
}

/// A row the menu greys is refused with the menu's reason and adds nothing, although the engine would run the command:
/// while type is edited the Layer menu greys the adjustments (#30411's neighbour rule), a direct call runs as before.
#[test]
fn a_marked_row_the_menu_greys_is_refused_through_ui_menu_invoke() {
    let mut app = app(true);
    let layer = app.run("type.create", json!({"text": "Hello", "size": 24, "x": 10, "y": 40})).unwrap()["layer"].as_u64().unwrap();
    app.ui.text_edit = Some(crate::state::TextEdit {
        layer,
        document: None,
        caret: 3,
        anchor: 3,
        session: "adjustments-greyed".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
    });
    let id = "layer.newAdjustmentLayer.invert";
    assert!(!crate::menus::is_enabled(&app, id), "the row is greyed while type is edited");
    let params = listed_params(&mut app, id);
    let layers = app.session.active().unwrap().doc.layers.len();
    let result = control(&mut app, "ui.menu.invoke", json!({"id": id, "params": params}));
    assert_eq!((&result["ok"], &result["errorCode"]), (&json!(false), &json!("command_disabled")), "{result}");
    assert_eq!(app.session.active().unwrap().doc.layers.len(), layers, "the refused row made no layer");
}

fn click(h: &mut H, at: Pos2) {
    h.event(Event::PointerMoved(at));
    h.run_steps(4);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(12);
}

fn menu_button(h: &H) -> Pos2 {
    h.get_by_role_and_label(Role::TabPanel, "Adjustments").get_by_role_and_label(Role::Button, "Panel Menu").rect().center()
}

fn entry(h: &H, label: &str) -> Option<Pos2> {
    h.query_by_role_and_label(Role::MenuItem, label).map(|row| row.rect().center())
}

#[test]
fn the_group_shows_the_menu_button_and_the_menu_lists_the_entries_then_the_dock_rows() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = app_harness(app(true));
    h.run_steps(8);
    let button = menu_button(&h);
    click(&mut h, button);
    let mut last = f32::MIN;
    for group in GROUPS {
        for label in group {
            let at = entry(&h, label).unwrap_or_else(|| panic!("the menu lists {label}"));
            assert!(at.y > last, "{label} follows the one before");
            last = at.y;
        }
    }
    assert!(entry(&h, "Close").is_some_and(|at| at.y > last), "the dock's Close follows the adjustments");
    assert!(entry(&h, "Close Tab Group").is_some_and(|at| at.y > last), "the dock's Close Tab Group follows the adjustments");
    assert!(h.query_by_role_and_label(Role::MenuItem, "Minimize").is_none(), "the dock's other rows are not listed");
    assert!(h.query_by_role_and_label(Role::MenuItem, "Light…").is_none(), "no \"…\"");
    // A click makes the layer, as the panel's button does.
    let layers = h.state().session.active().unwrap().doc.layers.len();
    let invert = entry(&h, "Invert").unwrap();
    click(&mut h, invert);
    assert_eq!(h.state().session.active().unwrap().doc.layers.len(), layers + 1);
}

#[test]
fn a_greyed_command_greys_its_row_and_the_dock_rows_stay_enabled() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    // With no document the app shows its start screen and no dock, so the all-greyed case is `an_entry_is_greyed_...`;
    // here a Lab document greys some entries by their commands.
    let mut app = app(false);
    app.run("file.new", json!({"width": 64, "height": 48, "mode": "lab"})).unwrap();
    let off: Vec<String> =
        adjustments_menu_ui::command_states(&app).into_iter().filter(|(c, _)| !crate::menus::is_enabled(&app, &c.id)).map(|(c, _)| c.id.clone()).collect();
    assert!(!off.is_empty(), "a Lab document greys some adjustment");
    let mut h = app_harness(app);
    h.run_steps(8);
    let button = menu_button(&h);
    click(&mut h, button);
    let mut greyed = 0;
    for (label, id) in crate::menu_catalog::CATALOG
        .iter()
        .filter(|r| r.0 == ["Layer", "New Adjustment Layer"].as_slice() && r.1 != "---" && r.3 != "layer.newAdjustmentLayer.brightnessContrast")
        .map(|r| (r.1.trim_end_matches('…'), r.3))
    {
        let row = h.query_by_role_and_label(Role::MenuItem, label).unwrap_or_else(|| panic!("the menu lists {label}"));
        assert_eq!(row.accesskit_node().is_disabled(), off.iter().any(|o| o == id), "{label}");
        greyed += usize::from(row.accesskit_node().is_disabled());
    }
    assert_eq!(greyed, off.len());
    assert!(!h.get_by_role_and_label(Role::MenuItem, "Close").accesskit_node().is_disabled(), "Close stays enabled");
}

#[test]
fn the_menu_opens_by_keyboard() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = app_harness(app(true));
    h.run_steps(8);
    h.get_by_role_and_label(Role::TabPanel, "Adjustments").get_by_role_and_label(Role::Button, "Panel Menu").focus();
    h.run_steps(4);
    h.key_press(egui::Key::Enter);
    h.run_steps(12);
    assert!(entry(&h, "Levels").is_some(), "Enter on the focused button opens the menu");
    h.key_press(egui::Key::Escape);
    h.run_steps(12);
    assert!(entry(&h, "Levels").is_none(), "Escape closes it");
}
