//! #25851: the Properties panel menu of a Photo Filter layer lists Auto-Select Parameter ― Reset Photo Filters before
//! the dock's own rows. Reset Photo Filters is never greyed and puts colour, density and Preserve Luminosity back to the
//! values the layer had when it became the panel's target, as one "Modify Photo Filter Layer" history state;
//! Auto-Select Parameter is a check item that keeps its state.

use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use photocraft_doc::{Adjustment, LayerContent, LayerId};
use serde_json::json;

use super::adjustments::PropertiesCommand;
use crate::PhotocraftApp;
use crate::panels::registry;

/// A document with a pixel layer "Ink" and a Photo Filter layer above it, which is active.
fn photo_filter_app() -> (Box<PhotocraftApp>, u64, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 24, "height": 16})).unwrap();
    let ink = app.run("layer.new.layer", json!({"name": "Ink"})).unwrap()["layer"].as_u64().unwrap();
    let filter = app.run("layer.newAdjustmentLayer.photoFilter", json!({})).unwrap()["layer"].as_u64().unwrap();
    (app, ink, filter)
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

fn reset() -> CommandRef {
    CommandRef::from(PropertiesCommand::ResetPhotoFilters)
}

fn fire(app: &mut PhotocraftApp, command: &CommandRef) {
    let ctx = app.ctx().clone();
    assert!(registry::run_fired(app, &ctx, command), "the Properties menu runs {}", command.id);
}

fn values(app: &PhotocraftApp, id: u64) -> ([f32; 3], f32, bool) {
    match &app.session.active().unwrap().doc.layer(LayerId(id)).unwrap().content {
        LayerContent::Adjustment(Adjustment::PhotoFilter { color, density, preserve_luminosity }) => (*color, *density, *preserve_luminosity),
        other => panic!("{other:?}"),
    }
}

fn history(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries()
}

/// The Properties panel body in a harness over `app`, drawn a few passes: the panel starts showing the active layer.
fn harness(app: Box<PhotocraftApp>) -> egui_kittest::Harness<'static, Box<PhotocraftApp>> {
    let body = registry::entry("properties").unwrap().body;
    let mut h = egui_kittest::Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(560.0, 700.0)).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            if !ui.ctx().fonts(|fonts| fonts.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            app.frame += 1;
            body(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

#[test]
fn a_photo_filter_layer_menu_lists_auto_select_then_reset_and_other_layers_keep_the_dock_rows() {
    let (mut app, ink, _) = photo_filter_app();
    assert_eq!(row_ids(&app), [Some(auto_select().id), None, Some(reset().id)]);
    let auto = state(&app, &auto_select());
    assert_eq!(auto.is_checked(), Some(false), "Auto-Select Parameter is a check item, off by default");
    assert!(auto.is_enabled());
    assert!(state(&app, &reset()).is_enabled(), "Reset Photo Filters is never greyed, also at the values it opened with");

    app.run("layer.select", json!({"layer": ink})).unwrap();
    assert!(row_ids(&app).is_empty(), "a pixel layer keeps the dock's rows alone");
    app.run("layer.newAdjustmentLayer.brightnessContrast", json!({})).unwrap();
    assert!(row_ids(&app).is_empty(), "a Brightness/Contrast layer keeps the dock's rows alone");
}

#[test]
fn auto_select_parameter_keeps_its_check_state() {
    let (mut app, ink, filter) = photo_filter_app();
    fire(&mut app, &auto_select());
    assert_eq!(state(&app, &auto_select()).is_checked(), Some(true), "on once picked");
    app.run("layer.select", json!({"layer": ink})).unwrap();
    app.run("layer.select", json!({"layer": filter})).unwrap();
    assert_eq!(state(&app, &auto_select()).is_checked(), Some(true), "still on after another selection");
    fire(&mut app, &auto_select());
    assert_eq!(state(&app, &auto_select()).is_checked(), Some(false), "off again");
}

#[test]
fn reset_photo_filters_restores_the_values_at_targeting_as_one_modify_state() {
    let (app, _, filter) = photo_filter_app();
    let mut h = harness(app);
    let start = values(h.state(), filter);
    h.state_mut().run("layer.setAdjustment", json!({"layer": filter, "color": "#2040c0", "density": 80, "preserveLuminosity": !start.2})).unwrap();
    let changed = values(h.state(), filter);
    assert!(changed.0 != start.0 && changed.1 != start.1 && changed.2 != start.2, "the edit changed all three");
    h.run_steps(2);
    assert!(state(h.state(), &reset()).is_enabled());
    let before = history(h.state()).len();
    fire(h.state_mut(), &reset());
    let app = h.state();
    assert_eq!(values(app, filter), start, "colour, density and Preserve Luminosity are back to the values at targeting");
    let after = history(app);
    assert_eq!(after.len(), before + 1, "one history state");
    assert_eq!(after.last().map(String::as_str), Some("Modify Photo Filter Layer"));
    assert!(h.state_mut().session.undo());
    assert_eq!(values(h.state(), filter), changed, "Undo restores the values before Reset");
}

#[test]
fn reset_photo_filters_works_on_a_layer_replaced_from_another_kind() {
    let (mut app, _, _) = photo_filter_app();
    let id = app.run("layer.newAdjustmentLayer.levels", json!({})).unwrap()["layer"].as_u64().unwrap();
    app.ui.mask_target = false;
    let mut h = harness(app);
    // The panel showed Levels; the layer keeps its id as a Photo Filter.
    h.state_mut().run("layer.replaceAdjustment", json!({"layer": id, "kind": "photoFilter"})).unwrap();
    h.run_steps(4);
    let start = values(h.state(), id);
    h.state_mut().run("layer.setAdjustment", json!({"layer": id, "density": 80})).unwrap();
    h.run_steps(2);
    assert_ne!(values(h.state(), id), start);
    fire(h.state_mut(), &reset());
    assert_eq!(values(h.state(), id), start, "back to the values the replacement started with");
}

#[test]
fn reset_photo_filters_with_nothing_to_restore_records_no_state() {
    // Before the panel has shown the layer there is no starting record.
    let (mut app, _, filter) = photo_filter_app();
    let before = history(&app);
    fire(&mut app, &reset());
    assert_eq!(history(&app), before, "no state before the panel showed the layer");

    // Shown, and still at the values it started with.
    let mut h = harness(app);
    let start = values(h.state(), filter);
    fire(h.state_mut(), &reset());
    assert_eq!(history(h.state()), before, "no state while the layer is at its starting values");
    assert_eq!(values(h.state(), filter), start);
    assert!(state(h.state(), &reset()).is_enabled(), "still never greyed");
}

#[test]
fn reset_photo_filters_leaves_the_remembered_preserve_luminosity_choice_alone_unless_it_restores_it() {
    let (mut app, _, filter) = photo_filter_app();
    let start = values(&app, filter);
    // The user's last tick, made on another Photo Filter layer.
    let other = app.run("layer.newAdjustmentLayer.photoFilter", json!({})).unwrap()["layer"].as_u64().unwrap();
    app.run("layer.setAdjustment", json!({"layer": other, "preserveLuminosity": !start.2})).unwrap();
    app.run("layer.select", json!({"layer": filter})).unwrap();
    // The layer's thumbnail is the target, not its mask: the panel shows the Photo Filter controls.
    app.ui.mask_target = false;
    let mut h = harness(app);
    // Only the density of the first layer changes, then Reset.
    h.state_mut().run("layer.setAdjustment", json!({"layer": filter, "density": 80})).unwrap();
    h.run_steps(2);
    fire(h.state_mut(), &reset());
    assert_eq!(values(h.state(), filter), start, "the density is back");
    let next = h.state_mut().run("layer.newAdjustmentLayer.photoFilter", json!({})).unwrap()["layer"].as_u64().unwrap();
    assert_eq!(values(h.state(), next).2, !start.2, "a new Photo Filter layer starts with the user's last tick, not the reset layer's value");
}

#[test]
fn the_shortcut_list_names_both_entries_under_properties_whatever_is_selected() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut app, ink, _) = photo_filter_app();
    app.run("layer.select", json!({"layer": ink})).unwrap();
    let rows = crate::panels::panel_docking::shortcut_panel_rows(&app);
    for (command, label) in [(auto_select(), "Auto-Select Parameter"), (reset(), "Reset Photo Filters")] {
        assert!(rows.iter().any(|(panel, l, c)| panel == "Properties" && l == label && *c == command), "Properties \u{203a} {label} is listed");
    }
}

/// The entries of the open panel menu that holds `marker`, top to bottom: the accessible name and the check state
/// (`None` for an entry that is no check item).
fn open_menu(h: &egui_kittest::Harness<'static, Box<PhotocraftApp>>, marker: &str) -> Vec<(String, Option<bool>)> {
    use egui::accesskit::{Role, Toggled};
    use egui_kittest::kittest::{NodeT as _, Queryable as _};
    let is_row = |role: Role| matches!(role, Role::MenuItem | Role::MenuItemCheckBox | Role::MenuItemRadio);
    h.query_all_by_role(Role::Menu)
        .map(|menu| {
            let mut rows: Vec<(f32, String, Option<bool>)> = menu
                .children_recursive()
                .filter(|node| is_row(node.accesskit_node().role()))
                .map(|node| {
                    let n = node.accesskit_node();
                    (node.rect().center().y, n.label().unwrap_or_default().to_string(), n.toggled().map(|t| t == Toggled::True))
                })
                .collect();
            rows.sort_by(|a, b| a.0.total_cmp(&b.0));
            rows.into_iter().map(|(_, label, checked)| (label, checked)).collect::<Vec<_>>()
        })
        .filter(|rows| rows.iter().any(|(label, _)| label == marker))
        .min_by_key(Vec::len)
        .unwrap_or_default()
}

/// Opens the Properties panel menu by keyboard: focus on its menu button, then Enter.
fn open_by_keyboard(h: &mut egui_kittest::Harness<'static, Box<PhotocraftApp>>) {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable as _;
    h.get_by_role_and_label(Role::TabPanel, "Properties").get_by_role_and_label(Role::Button, "Panel Menu").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    // The dock's popup shows a few passes after the request.
    h.run_steps(12);
}

#[test]
fn the_menu_opens_by_keyboard_with_named_entries_in_order_and_the_check_state() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut app, _, _) = photo_filter_app();
    crate::panels::panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
    let mut h = crate::input::shortcut_dispatch::tests::app_harness(app);
    open_by_keyboard(&mut h);
    let rows = open_menu(&h, "Reset Photo Filters");
    let at = |name: &str| rows.iter().position(|(label, _)| label == name).unwrap_or_else(|| panic!("the menu names {name}: {rows:?}"));
    let (auto, reset_at, close, close_group) = (at("Auto-Select Parameter"), at("Reset Photo Filters"), at("Close"), at("Close Tab Group"));
    assert!(auto < reset_at && reset_at < close && close < close_group, "Auto-Select Parameter, Reset Photo Filters, Close, Close Tab Group: {rows:?}");
    assert_eq!(rows[auto].1, Some(false), "Auto-Select Parameter exposes its check state, off");
    assert_eq!(rows[reset_at].1, None, "Reset Photo Filters is a plain entry");

    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    fire(h.state_mut(), &auto_select());
    h.run_steps(2);
    open_by_keyboard(&mut h);
    let rows = open_menu(&h, "Reset Photo Filters");
    assert_eq!(rows.iter().find(|(label, _)| label == "Auto-Select Parameter").map(|(_, checked)| *checked), Some(Some(true)), "checked once on: {rows:?}");
}
