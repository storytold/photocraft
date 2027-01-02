//! #25611: the Properties menu follows the Color Balance editor, including after Undo.
use super::adjustments::PropertiesCommand;
use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::{panel_docking, registry};
use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use egui::accesskit::{Role, Toggled};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerContent;
use serde_json::json;

fn state(app: &PhotocraftApp, command: &CommandRef) -> CommandState {
    let panel = registry::entry("properties").unwrap();
    (panel.states)(app, panel.id).iter().find(|(row, _)| row == command).unwrap().1.clone()
}

#[test]
fn reset_clears_the_three_tones_in_one_step_and_keeps_luminosity_and_auto_select() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 24, "height": 16})).unwrap();
    app.run("layer.newAdjustmentLayer.colorBalance", json!({})).unwrap();
    app.ui.mask_target = false;
    let id = app.session.active().unwrap().active_layer.unwrap();
    let balance = |app: &PhotocraftApp| {
        let LayerContent::Adjustment(adj) = &app.session.active().unwrap().doc.layer(id).unwrap().content else { panic!("expected Color Balance") };
        adj.clone()
    };
    app.run("layer.setAdjustment", json!({"layer":id.0,"preserveLuminosity":false})).unwrap();
    let neutral = balance(&app);
    let auto = CommandRef::from(PropertiesCommand::AutoSelectParameter);
    let reset = CommandRef::from(PropertiesCommand::ResetColorBalance);
    let rows = super::flyout_rows(&app);
    assert!(matches!(rows.as_slice(), [PanelRow::Command(a), PanelRow::Separator, PanelRow::Command(r)] if a == &auto && r == &reset));
    assert!(!state(&app, &reset).is_enabled());
    let ctx = app.ctx().clone();
    assert!(registry::run_fired(&mut app, &ctx, &auto));
    app.run("layer.setAdjustment", json!({"layer":id.0,"shadows":[3,4,5],"midtones":[-2,7,9],"highlights":[8,-1,6]})).unwrap();
    let changed = balance(&app);
    assert!(state(&app, &reset).is_enabled());

    panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
    app.run("window.panel.iconic", json!({"panel":"properties","iconic":false})).unwrap();
    panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
    let mut h = app_harness(app);
    h.get_by_role_and_label(Role::RadioButton, "Highlights").click();
    h.run_steps(4);
    let steps = h.state().session.active().unwrap().history.past_len();
    assert!(registry::run_fired(h.state_mut(), &ctx, &reset));
    h.run_steps(4);
    assert_eq!(balance(h.state()), neutral);
    assert_eq!(h.get_by_role_and_label(Role::RadioButton, "Midtones").accesskit_node().toggled(), Some(Toggled::True));
    let history = &h.state().session.active().unwrap().history;
    assert_eq!(history.past_len(), steps + 1);
    assert_eq!(history.undo_label(), Some("Modify Color Balance Layer"));
    assert!(!state(h.state(), &reset).is_enabled());
    assert_eq!(state(h.state(), &auto).is_checked(), Some(true));
    assert!(h.state_mut().session.undo());
    assert_eq!(balance(h.state()), changed);
    assert!(state(h.state(), &reset).is_enabled());
}
