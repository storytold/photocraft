//! #25657: the Properties panel menu of a Gradient Map adjustment layer lists Auto-Select Parameter, a separator and
//! Reset Gradient Map before the dock's Close and Close Tab Group. Auto-Select Parameter is greyed with a reason. Reset
//! Gradient Map is greyed while the layer is unchanged, and is the Reset button under the controls: a fresh Foreground
//! to Background gradient with Reverse and Dither off, in the open "Modify Gradient Map Layer" state.

use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use photocraft_doc::{Adjustment, LayerContent, LayerId};
use serde_json::json;

use crate::PhotocraftApp;
use crate::panels::{panel_docking, registry};

const AUTO_SELECT: &str = "properties.auto_select_parameter";
const RESET: &str = "properties.reset_gradient_map";
const NO_AUTO_SELECT: &str = "Auto-Select Parameter is not available for Gradient Map layers yet.";

/// A document with a pixel layer "Ink" and a Gradient Map layer without a mask above it, which is active. Reset takes the
/// swatches only without a targeted mask, and an adjustment layer's mask always counts as targeted.
fn gradient_map_app() -> (Box<PhotocraftApp>, u64, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 24, "height": 16})).unwrap();
    let ink = app.run("layer.new.layer", json!({"name": "Ink"})).unwrap()["layer"].as_u64().unwrap();
    let map = app.run("layer.newAdjustmentLayer.gradientMap", json!({})).unwrap()["layer"].as_u64().unwrap();
    app.run("layer.layerMask.delete", json!({})).unwrap();
    assert!(!app.ui.mask_target && !app.session.tools.mask_targeted);
    (app, ink, map)
}

/// The panel menu's own rows, by command id; a separator is `None`.
fn row_ids(app: &PhotocraftApp) -> Vec<Option<String>> {
    let panel = registry::entry("properties").unwrap();
    (panel.rows)(app)
        .into_iter()
        .map(|row| match row {
            PanelRow::Command(command) => Some(command.id.to_string()),
            PanelRow::Separator => None,
            _ => panic!("unexpected Properties row"),
        })
        .collect()
}

fn state(app: &PhotocraftApp, id: &str) -> CommandState {
    let panel = registry::entry("properties").unwrap();
    (panel.states)(app, panel.id).iter().find(|(c, _)| c.id == id).map(|(_, s)| s.clone()).unwrap_or_else(|| panic!("no state for {id}"))
}

fn fire(app: &mut PhotocraftApp, id: &str) {
    let ctx = app.ctx().clone();
    assert!(registry::run_fired(app, &ctx, &CommandRef::new(id)), "the Properties menu runs {id}");
}

fn adjustment(app: &PhotocraftApp, id: u64) -> Adjustment {
    match &app.session.active().unwrap().doc.layer(LayerId(id)).unwrap().content {
        LayerContent::Adjustment(adj) => adj.clone(),
        other => panic!("{other:?}"),
    }
}

fn history(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries()
}

/// The Properties panel body in a harness over `app`, drawn a few passes: the panel starts showing the active layer.
fn harness(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    let body = registry::entry("properties").unwrap().body;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(560.0, 700.0)).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            if !ui.ctx().fonts(|fonts| fonts.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            app.frame += 1;
            crate::i18n::with_language(crate::i18n::Lang::EN, || body(app, ui));
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

/// Clicks the panel's own control `label`.
fn click(h: &mut Harness<'static, Box<PhotocraftApp>>, label: &str) {
    h.query_all_by_label(label).last().unwrap_or_else(|| panic!("the panel has {label}")).click();
    h.run_steps(4);
}

/// Whether the panel's own Reset button is lit.
fn button_enabled(h: &Harness<'static, Box<PhotocraftApp>>) -> bool {
    !h.get_by_role_and_label(Role::Button, "Reset to defaults").accesskit_node().is_disabled()
}

#[test]
fn a_gradient_map_layer_lists_auto_select_then_reset_and_other_targets_do_not() {
    let (mut app, ink, map) = gradient_map_app();
    assert_eq!(row_ids(&app), [Some(AUTO_SELECT.to_owned()), None, Some(RESET.to_owned())], "in the reference's order, no preset entries");

    app.run("layer.select", json!({"layer": ink})).unwrap();
    assert!(row_ids(&app).is_empty(), "a pixel layer keeps the dock's rows alone");

    // A targeted mask keeps the mask rows.
    app.run("layer.select", json!({"layer": map})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.ui.mask_target = true;
    app.ui.properties_layer = None;
    let masked = row_ids(&app);
    assert!(!masked.is_empty() && !masked.contains(&Some(RESET.to_owned())), "the mask tab keeps its own rows: {masked:?}");
}

#[test]
fn auto_select_parameter_is_greyed_with_a_reason_and_says_it_when_fired() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut app, _, _) = gradient_map_app();
    let greyed = state(&app, AUTO_SELECT);
    assert!(!greyed.is_enabled());
    assert_eq!(greyed, CommandState::new().enabled(false).checked(false).title("Auto-Select Parameter").hint(NO_AUTO_SELECT));

    let before = history(&app);
    fire(&mut app, AUTO_SELECT);
    assert_eq!((app.ui.status.as_str(), app.ui.status_error), (NO_AUTO_SELECT, true), "a key that fires it gets the reason");
    assert_eq!(state(&app, AUTO_SELECT).is_checked(), Some(false), "it did not turn on");
    assert_eq!(history(&app), before);
}

#[test]
fn a_control_client_gets_the_reason_auto_select_parameter_is_refused() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut app, _, _) = gradient_map_app();
    let ctx = app.ctx().clone();
    let call = |app: &mut PhotocraftApp, method: &str| {
        let (request, _reply) = crate::control::ControlRequest::new(method, json!({"command": AUTO_SELECT}));
        match crate::control::handle(app, &ctx, &request) {
            crate::control::Reply::Done(reply) => reply,
            _ => panic!("{method}: expected an immediate reply"),
        }
    };
    let before = history(&app);
    for method in ["ui.menu.invoke", "engine.execute"] {
        let reply = call(&mut app, method);
        assert_eq!((&reply["ok"], &reply["errorCode"]), (&json!(false), &json!("command_disabled")), "{method}: {reply}");
        assert!(reply["error"].as_str().is_some_and(|error| error.contains(NO_AUTO_SELECT)), "{method}: {reply}");
    }
    assert_eq!(state(&app, AUTO_SELECT).is_checked(), Some(false), "it did not turn on");
    assert_eq!(history(&app), before);

    // A Photo Filter layer's menu has the option, and a client can still turn it on.
    app.run("layer.newAdjustmentLayer.photoFilter", json!({})).unwrap();
    assert_eq!(call(&mut app, "ui.menu.invoke")["ok"], true);
}

#[test]
fn reset_gradient_map_follows_the_panels_reset_button() {
    let (app, _, map) = gradient_map_app();
    let mut h = harness(app);
    let start = adjustment(h.state(), map);
    assert!(!state(h.state(), RESET).is_enabled() && !button_enabled(&h), "greyed on an untouched layer");
    let before = history(h.state());
    fire(h.state_mut(), RESET);
    assert_eq!((adjustment(h.state(), map), history(h.state())), (start, before), "the greyed entry does nothing");

    // Other colours alone do not change the layer.
    h.state_mut().run("tools.setColors", json!({"foreground": "#ff0000", "background": "#0000ff"})).unwrap();
    h.run_steps(4);
    assert!(!state(h.state(), RESET).is_enabled() && !button_enabled(&h), "still greyed after a colour change");

    click(&mut h, "Reverse");
    assert!(state(h.state(), RESET).is_enabled() && button_enabled(&h), "a change lights both");
    fire(h.state_mut(), RESET);
    h.run_steps(4);
    assert!(!state(h.state(), RESET).is_enabled() && !button_enabled(&h), "both greyed again");
}

#[test]
fn reset_gradient_map_sets_a_fresh_gradient_in_the_open_modify_state() {
    let (app, _, map) = gradient_map_app();
    let mut h = harness(app);
    let start = adjustment(h.state(), map);
    let before = history(h.state()).len();
    click(&mut h, "Reverse");
    click(&mut h, "Dither");
    let edited = adjustment(h.state(), map);
    assert!(matches!(edited, Adjustment::GradientMap { reverse: true, dither: true, .. }), "{edited:?}");
    let open = history(h.state()).len();

    h.state_mut().run("tools.setColors", json!({"foreground": "#ff0000", "background": "#0000ff"})).unwrap();
    fire(h.state_mut(), RESET);
    h.run_steps(4);

    let reset = adjustment(h.state(), map);
    let names = history(h.state());
    assert_eq!(names.len(), open, "no state of its own: {names:?}");
    assert_eq!(names.last().map(String::as_str), Some("Modify Gradient Map Layer"));
    assert!(matches!(reset, Adjustment::GradientMap { reverse: false, dither: false, .. }), "{reset:?}");
    let source = photocraft_engine::adjust_params::to_params(&reset)["source"].clone();
    assert_eq!(source["stops"], json!([[0.0, "#ff0000"], [1.0, "#0000ff"]]), "Foreground to Background in the colours of this moment");

    for _ in before..open {
        h.state_mut().run("edit.undo", json!({})).unwrap();
    }
    assert_eq!(adjustment(h.state(), map), start, "Undo of the modify state takes the edits and the reset back together");
}

#[test]
fn on_a_masked_layer_the_menu_and_the_button_reset_alike() {
    let run = |menu: bool| {
        let (mut app, _, map) = gradient_map_app();
        app.run("layer.layerMask.revealAll", json!({})).unwrap();
        app.ui.mask_target = false;
        let mut h = harness(app);
        click(&mut h, "Reverse");
        if menu {
            fire(h.state_mut(), RESET);
            h.run_steps(4);
        } else {
            click(&mut h, "Reset to defaults");
        }
        assert_eq!(state(h.state(), RESET).is_enabled(), button_enabled(&h));
        (adjustment(h.state(), map), history(h.state()), button_enabled(&h))
    };
    let by_menu = run(true);
    assert!(matches!(by_menu.0, Adjustment::GradientMap { reverse: false, .. }), "{by_menu:?}");
    assert_eq!(by_menu, run(false));
}

#[test]
fn the_shortcut_list_names_reset_gradient_map_whatever_is_selected() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let rows = panel_docking::shortcut_panel_rows(&app);
    assert!(rows.iter().any(|(panel, label, c)| panel == "Properties" && label == "Reset Gradient Map" && c.id == RESET));
}

#[test]
fn the_menu_opens_by_keyboard_with_named_entries_in_order_and_their_enabled_state() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut app, _, map) = gradient_map_app();
    panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
    let mut h = crate::input::shortcut_dispatch::tests::app_harness(app);
    h.run_steps(4);
    for changed in [false, true] {
        if changed {
            h.key_press(egui::Key::Escape);
            h.run_steps(4);
            h.state_mut().run("layer.setAdjustment", json!({"layer": map, "reverse": true})).unwrap();
            h.run_steps(4);
        }
        h.get_by_role_and_label(Role::TabPanel, "Properties").get_by_role_and_label(Role::Button, "Panel Menu").focus();
        h.run_steps(2);
        h.key_press(egui::Key::Enter);
        h.run_steps(12);
        let row = |label: &str| {
            let found = h.query_all_by_label(label).find(|n| matches!(n.accesskit_node().role(), Role::MenuItem | Role::MenuItemCheckBox));
            let node = found.unwrap_or_else(|| panic!("the open menu names {label}"));
            (node.rect().center().y, !node.accesskit_node().is_disabled(), node.accesskit_node().description())
        };
        let (auto, reset, close, group) = (row("Auto-Select Parameter"), row("Reset Gradient Map"), row("Close"), row("Close Tab Group"));
        assert!(auto.0 < reset.0 && reset.0 < close.0 && close.0 < group.0, "in the reference's order");
        assert!(!auto.1, "Auto-Select Parameter is exposed as disabled");
        assert_eq!(auto.2.as_deref(), Some(NO_AUTO_SELECT), "with its reason");
        assert_eq!(reset.1, changed, "Reset Gradient Map is enabled only on a changed layer");
    }
}
