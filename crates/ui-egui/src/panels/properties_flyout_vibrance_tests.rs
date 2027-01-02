//! #19661: the Properties panel menu of a Vibrance layer lists Auto-Select Parameter (a check item, off) and Reset
//! <kind> before the dock's own rows. Reset is greyed while the layer holds its defaults and otherwise resets it as
//! one history state; Auto-Select Parameter on gives the first field of its editor the keyboard focus when the layer is
//! selected, off leaves the focus alone.

use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::{Adjustment, LayerContent, LayerId};
use serde_json::json;

use super::adjustments::{PropertiesCommand, RESET};
use crate::PhotocraftApp;
use crate::panels::registry;

/// A document with a pixel layer "Ink" and a Vibrance layer above it, which is active.
fn vibrance_app() -> (Box<PhotocraftApp>, u64, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 24, "height": 16})).unwrap();
    let ink = app.run("layer.new.layer", json!({"name": "Ink"})).unwrap()["layer"].as_u64().unwrap();
    let vibrance = app.run("layer.newAdjustmentLayer.vibrance", json!({})).unwrap()["layer"].as_u64().unwrap();
    (app, ink, vibrance)
}

/// The panel menu's own rows, by command id; a separator is `None`.
fn row_ids(app: &PhotocraftApp) -> Vec<Option<String>> {
    let panel = registry::entry("properties").unwrap();
    (panel.rows)(app)
        .into_iter()
        .map(|row| match row {
            PanelRow::Command(command) => Some(command.id),
            PanelRow::Separator => None,
            _ => panic!("unexpected Properties row"),
        })
        .collect()
}

fn state(app: &PhotocraftApp, command: &CommandRef) -> CommandState {
    let panel = registry::entry("properties").unwrap();
    (panel.states)(app, panel.id).iter().find(|(c, _)| c == command).map(|(_, s)| s.clone()).expect("a state for each row")
}

fn auto_select() -> CommandRef {
    CommandRef::from(PropertiesCommand::AutoSelectParameter)
}

fn fire(app: &mut PhotocraftApp, command: &CommandRef) {
    let ctx = app.ctx().clone();
    assert!(registry::run_fired(app, &ctx, command), "the Properties menu runs {}", command.id);
}

fn vibrance_values(app: &PhotocraftApp, id: u64) -> (f32, f32) {
    match &app.session.active().unwrap().doc.layer(LayerId(id)).unwrap().content {
        LayerContent::Adjustment(Adjustment::Vibrance { vibrance, saturation, .. }) => (*vibrance, *saturation),
        other => panic!("{other:?}"),
    }
}

fn history_len(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

#[test]
fn a_vibrance_layer_menu_lists_auto_select_then_reset_and_other_layers_keep_the_dock_rows() {
    let (mut app, ink, vibrance) = vibrance_app();
    let ids = row_ids(&app);
    assert_eq!(ids, [Some(auto_select().id), None, Some(RESET.to_string())], "{ids:?}");
    let auto = state(&app, &auto_select());
    assert_eq!(auto.is_checked(), Some(false), "Auto-Select Parameter is a check item, off by default");
    assert!(auto.is_enabled());
    let reset = state(&app, &CommandRef::new(RESET));
    assert_eq!(reset, CommandState::new().enabled(false).title("Reset Vibrance"), "Reset is named after the kind");

    app.run("layer.select", json!({"layer": ink})).unwrap();
    assert!(row_ids(&app).is_empty(), "a pixel layer keeps the dock's rows alone");
    app.run("layer.select", json!({"layer": vibrance})).unwrap();
    app.run("layer.newAdjustmentLayer.brightnessContrast", json!({})).unwrap();
    assert!(row_ids(&app).is_empty(), "a Brightness/Contrast layer keeps the dock's rows alone");
}

#[test]
fn reset_is_greyed_at_the_defaults_and_otherwise_resets_as_one_history_state() {
    let (mut app, _, vibrance) = vibrance_app();
    let reset = CommandRef::new(RESET);
    assert!(!state(&app, &reset).is_enabled(), "greyed while Vibrance and Saturation are 0");

    app.run("layer.setAdjustment", json!({"layer": vibrance, "vibrance": 35, "saturation": -20})).unwrap();
    assert_ne!(vibrance_values(&app, vibrance), (0.0, 0.0));
    assert!(state(&app, &reset).is_enabled(), "a changed layer can be reset");
    let before = history_len(&app);
    fire(&mut app, &reset);
    assert_eq!(vibrance_values(&app, vibrance), (0.0, 0.0), "Reset: the defaults");
    assert_eq!(history_len(&app), before + 1, "one history state");
    assert!(!state(&app, &reset).is_enabled(), "greyed again once reset");
    assert!(app.session.undo());
    assert_ne!(vibrance_values(&app, vibrance), (0.0, 0.0), "Undo restores the values before Reset");
}

/// The Properties panel shown in a harness over `app`.
fn harness(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |_cc| app);
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(true)).unwrap();
    h.run_steps(8);
    h
}

/// Selects Ink, then the Vibrance layer again, as a click in the Layers panel does.
fn reselect(h: &mut Harness<'static, Box<PhotocraftApp>>, ink: u64, vibrance: u64) {
    h.state_mut().run("layer.select", json!({"layer": ink})).unwrap();
    h.run_steps(4);
    h.state_mut().run("layer.select", json!({"layer": vibrance})).unwrap();
    h.run_steps(6);
}

/// Whether a field of the Vibrance editor (a node labelled `label`, such as Temperature, Vibrance or Saturation, inside
/// the Properties pane) holds the keyboard focus.
fn editor_field_focused(h: &Harness<'static, Box<PhotocraftApp>>, label: &str) -> bool {
    let pane = h.get_by_role_and_label(Role::TabPanel, "Properties").rect();
    h.query_all_by_label(label).any(|node| node.is_focused() && pane.contains_rect(node.rect()))
}

/// Whether any field of the Vibrance editor holds the keyboard focus.
fn any_field_focused(h: &Harness<'static, Box<PhotocraftApp>>) -> bool {
    ["Temperature", "Tint", "Vibrance", "Saturation"].into_iter().any(|label| editor_field_focused(h, label))
}

#[test]
fn auto_select_parameter_on_focuses_the_vibrance_field_on_selection_and_off_focuses_none() {
    let (app, ink, vibrance) = vibrance_app();
    let mut h = harness(app);
    reselect(&mut h, ink, vibrance);
    assert!(!any_field_focused(&h), "off: no field takes the focus");

    fire(h.state_mut(), &auto_select());
    assert_eq!(state(h.state(), &auto_select()).is_checked(), Some(true), "the entry shows it on");
    h.run_steps(4);
    assert!(!any_field_focused(&h), "turning it on moves no focus by itself");
    reselect(&mut h, ink, vibrance);
    assert!(editor_field_focused(&h, "Temperature"), "on: selecting the layer focuses the first field of its editor");

    fire(h.state_mut(), &auto_select());
    h.run_steps(2);
    reselect(&mut h, ink, vibrance);
    assert!(!any_field_focused(&h), "off again: no field takes the focus");
}

#[test]
fn a_selection_made_while_the_shell_hides_the_dock_does_not_move_the_focus_later() {
    let (app, ink, vibrance) = vibrance_app();
    let mut h = harness(app);
    fire(h.state_mut(), &auto_select());
    h.state_mut().run("layer.select", json!({"layer": ink})).unwrap();
    h.run_steps(4);

    // Full Screen is a body-only mode: the dock, and with it the Properties panel, is not asked for.
    h.state_mut().ui.view.screen_mode = craft::ui::shell::ScreenMode::FullScreen;
    h.run_steps(4);
    h.state_mut().run("layer.select", json!({"layer": vibrance})).unwrap();
    h.run_steps(4);
    h.state_mut().ui.view.screen_mode = craft::ui::shell::ScreenMode::Standard;
    h.run_steps(8);
    assert!(!any_field_focused(&h), "the panel coming back is not a selection");

    reselect(&mut h, ink, vibrance);
    assert!(editor_field_focused(&h, "Temperature"), "a selection with the panel shown still focuses the field");
}
