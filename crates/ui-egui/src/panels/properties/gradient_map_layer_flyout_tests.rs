//! #25657: the Properties panel menu of a Gradient Map adjustment layer lists Auto-Select Parameter
//! (disabled with a reason until measured), a separator and Reset Gradient Map, before Close and
//! Close Tab Group. Reset Gradient Map is greyed while nothing changed on the layer, runs the same
//! reset as the bottom row (Method Classic/Smooth, Dither off, Reverse off, fresh Foreground to
//! Background gradient from the current colours) and merges into the open "Modify Gradient Map Layer"
//! history state.

use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use egui::accesskit::{Role, Toggled};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{Adjustment, LayerContent, LayerId};
use serde_json::json;

use super::adjustments::PropertiesCommand;
use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::{panel_docking, registry};

const AUTO_SELECT_REASON: &str = "Auto-Select Parameter is not yet available for Gradient Map layers.";

fn auto_select() -> CommandRef {
    CommandRef::from(PropertiesCommand::AutoSelectParameter)
}

fn reset() -> CommandRef {
    CommandRef::from(PropertiesCommand::ResetGradientMap)
}

/// A small RGB 8-bit document with a pixel layer and a Gradient Map layer above it, with the
/// layer's settings (not its mask) shown in Properties.
fn app() -> (Box<PhotocraftApp>, LayerId, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 24, "height": 16})).unwrap();
    let ink = LayerId(app.run("layer.new.layer", json!({"name": "Ink"})).unwrap()["layer"].as_u64().unwrap());
    app.ui.mask_target = false;
    app.sync_mask_targets();
    let gm = LayerId(app.run("layer.newAdjustmentLayer.gradientMap", json!({})).unwrap()["layer"].as_u64().unwrap());
    app.ui.mask_target = false;
    app.sync_mask_targets();
    (app, ink, gm)
}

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

fn fire(app: &mut PhotocraftApp, command: &CommandRef) {
    let ctx = app.ctx().clone();
    assert!(registry::run_fired(app, &ctx, command), "the Properties menu runs {}", command.id);
}

fn gradient_map(app: &PhotocraftApp, id: LayerId) -> Adjustment {
    match &app.session.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Adjustment(adj @ Adjustment::GradientMap { .. }) => adj.clone(),
        other => panic!("expected Gradient Map layer, got {other:?}"),
    }
}

fn history(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries()
}

#[test]
fn gradient_map_lists_auto_select_disabled_and_reset_in_order_and_respects_mask_and_siblings() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut app, ink, gm) = app();
    // A layer made with its mask targeted keeps the mode default, which is not what Reset restores once the mask is no
    // longer targeted; drop the mask so the fresh layer holds what Reset would write.
    app.run("layer.layerMask.delete", json!({"layer": gm.0})).unwrap();

    // Exact row order with separator and no preset or version submenu entries.
    assert_eq!(row_ids(&app), [Some(auto_select().id), None, Some(reset().id)]);

    // Auto-Select Parameter is disabled with a reason/tooltip; Reset Gradient Map is greyed while unchanged.
    assert_eq!(
        state(&app, &auto_select()),
        CommandState::new()
            .enabled(false)
            .checked(false)
            .title(crate::i18n::t("Auto-Select Parameter").to_string())
            .hint(crate::i18n::t(AUTO_SELECT_REASON).to_string())
    );
    assert_eq!(state(&app, &reset()), CommandState::new().enabled(false).title(crate::i18n::t("Reset Gradient Map").to_string()));

    // Firing the disabled Auto-Select Parameter does not toggle the saved flag or record history, and reports why.
    let before_history = history(&app);
    let before_auto = super::adjustments::auto_select(app.ctx());
    fire(&mut app, &auto_select());
    assert_eq!(super::adjustments::auto_select(app.ctx()), before_auto);
    assert_eq!(history(&app), before_history);
    assert!(app.ui.status_error && app.ui.status.contains(AUTO_SELECT_REASON), "status: {}", app.ui.status);
    app.ui.status.clear();
    app.ui.status_error = false;

    // The automation reply refuses with the same reason instead of reporting success.
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke::invoke_typed(&mut app, &ctx, &auto_select().id, json!({}));
    assert!(
        matches!(&reply, Err(photocraft_engine::EngineError::Automation { code: photocraft_engine::error::AutomationErrorCode::CommandDisabled, message })
            if message == &crate::i18n::t(AUTO_SELECT_REASON).to_string()),
        "automation reply: {reply:?}"
    );
    assert_eq!(super::adjustments::auto_select(app.ctx()), before_auto);
    assert_eq!(history(&app), before_history);

    // Mask-tab precedence: targeting the pixel mask shows mask rows, not Gradient Map rows.
    if app.session.active().unwrap().doc.layer(gm).unwrap().mask.is_none() {
        app.run("layer.layerMask.revealAll", json!({})).unwrap();
    }
    app.ui.mask_target = true;
    app.ui.properties_layer = None;
    let masked = row_ids(&app);
    assert!(masked.contains(&Some(crate::panels::layers_tree::MASK_OPTIONS.to_owned())), "mask rows shown: {masked:?}");
    assert!(!masked.contains(&Some(reset().id)), "mask tab hides Reset Gradient Map: {masked:?}");
    app.ui.mask_target = false;

    // Sibling layers keep their own menus unchanged.
    app.run("layer.select", json!({"layer": ink.0})).unwrap();
    assert!(row_ids(&app).is_empty(), "a pixel layer keeps the dock rows alone");
    app.run("layer.newAdjustmentLayer.brightnessContrast", json!({})).unwrap();
    assert!(row_ids(&app).is_empty(), "Brightness/Contrast keeps the dock rows alone");
    app.run("layer.newAdjustmentLayer.vibrance", json!({})).unwrap();
    app.ui.mask_target = false;
    assert!(state(&app, &auto_select()).is_enabled(), "Vibrance keeps Auto-Select Parameter enabled");

    // Shortcut list names Reset Gradient Map under Properties even when another layer is active.
    let listed = panel_docking::shortcut_panel_rows(&app);
    assert!(
        listed.iter().any(|(panel, label, cmd)| panel == "Properties" && label == "Reset Gradient Map" && *cmd == reset()),
        "Properties > Reset Gradient Map is listed in shortcuts"
    );
}

#[test]
fn reset_gradient_map_restores_fresh_fg_bg_smooth_defaults_and_merges_into_modify_history_state() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut app, _, gm) = app();
    // Remove the default layer mask so `app.session.tools.mask_targeted` is false and `layer_reset`
    // takes the RGB 8-bit FG->BG swatch path.
    app.run("layer.layerMask.delete", json!({"layer": gm.0})).unwrap();

    // Greyed while unchanged: firing does nothing and adds no history state.
    assert!(!state(&app, &reset()).is_enabled());
    let before = history(&app);
    fire(&mut app, &reset());
    assert_eq!(history(&app), before, "greyed Reset Gradient Map records no history state");

    // Edit Reverse, Dither and custom stops using the Properties coalesce key (as the editor does).
    let coalesce = crate::adjust_editors::layer_key(&app, gm, "gradientMap");
    app.run(
        "layer.setAdjustment",
        json!({
            "layer": gm.0,
            "reverse": true,
            "dither": true,
            "stops": [[0, "#102030"], [1, "#e0c040"]],
            "coalesce": coalesce,
        }),
    )
    .unwrap();
    assert!(state(&app, &reset()).is_enabled(), "Reset Gradient Map lights up after an edit");
    let history_after_edit = history(&app);
    assert_eq!(history_after_edit.last().map(String::as_str), Some("Modify Gradient Map Layer"));

    // Change current Foreground and Background colours before resetting.
    app.run("tools.setColors", json!({"foreground": "#c81e32", "background": "#1478dc"})).unwrap();

    // Reset Gradient Map uses current FG/BG, Classic/Smooth (smoothness 1.0), Dither off, Reverse off,
    // and merges into the open "Modify Gradient Map Layer" history state.
    fire(&mut app, &reset());
    let after = history(&app);
    assert_eq!(after.len(), history_after_edit.len(), "merged into open Modify Gradient Map Layer state: {after:?}");
    assert_eq!(after.last().map(String::as_str), Some("Modify Gradient Map Layer"));

    let Adjustment::GradientMap { reverse, dither, source, .. } = gradient_map(&app, gm) else {
        panic!("expected GradientMap");
    };
    assert!(!reverse, "Reverse is off after reset");
    assert!(!dither, "Dither is off after reset");
    let src = source.expect("RGB 8-bit reset produces a Classic/Smooth GradientSource");
    assert_eq!(src.method, "classic");
    assert!((src.smoothness - 1.0).abs() < 1e-6, "smoothness is 100%: {}", src.smoothness);
    assert_eq!(src.stops.len(), 2);
    // Stop 0 matches FG (#c81e32: high R, low G, low B); stop 1 matches BG (#1478dc: low R, mid G, high B).
    assert!(src.stops[0].1[0] > 0.7 && src.stops[0].1[1] < 0.2, "stop 0 uses current FG: {:?}", src.stops[0]);
    assert!(src.stops[1].1[0] < 0.2 && src.stops[1].1[2] > 0.7, "stop 1 uses current BG: {:?}", src.stops[1]);

    // Greyed again right after reset.
    assert!(!state(&app, &reset()).is_enabled(), "Reset Gradient Map is greyed again after reset");
}

#[test]
fn reset_is_offered_for_the_mode_default_when_reset_would_restore_the_foreground_to_background_gradient() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut app, _, gm) = app();
    app.run("layer.layerMask.delete", json!({"layer": gm.0})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#ff0000", "background": "#0000ff"})).unwrap();
    // Before Properties has drawn: no change record, plain black-to-white stops equal the mode default.
    app.adjust_previous = None;
    let default = photocraft_engine::adjust_params::default_for("gradientMap", photocraft_doc::ColorMode::Rgb).unwrap();
    app.run("layer.setAdjustment", json!({"layer": gm.0, "stops": [[0, "#000000"], [1, "#ffffff"]]})).unwrap();
    assert_eq!(gradient_map(&app, gm), default, "the edited layer holds the mode default");
    assert!(state(&app, &reset()).is_enabled(), "Reset would restore the red-to-blue gradient, so it is enabled");

    fire(&mut app, &reset());
    let Adjustment::GradientMap { source, .. } = gradient_map(&app, gm) else { panic!("expected GradientMap") };
    let src = source.expect("the reset stores the Foreground to Background source");
    assert!(src.stops[0].1[0] > 0.7 && src.stops[1].1[2] > 0.7, "red to blue: {:?}", src.stops);
    assert!(!state(&app, &reset()).is_enabled(), "greyed after the reset");
}

#[test]
fn automation_refuses_reset_gradient_map_while_comparing_with_the_original() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut app, _, gm) = app();
    app.run("layer.layerMask.delete", json!({"layer": gm.0})).unwrap();
    app.ui.tool = crate::Tool::Hand;
    let mut h = app_harness(app);
    let ctx = h.ctx.clone();
    // Edited after the panel recorded the layer's opening settings, so Reset has something to do.
    h.state_mut().run("layer.setAdjustment", json!({"layer": gm.0, "reverse": true})).unwrap();
    h.run_steps(4);
    let edited = gradient_map(h.state(), gm);
    assert!(state(h.state(), &reset()).is_enabled(), "Reset Gradient Map is enabled after the edit");
    crate::menus::invoke(h.state_mut(), &ctx, crate::canvas::compare_split::COMMAND, json!({})).unwrap();
    h.run_steps(4);
    assert!(crate::canvas::compare_split::on(h.state()), "the comparison is on");

    let reply = crate::menus::invoke(h.state_mut(), &ctx, &reset().id, json!({}));
    assert!(reply.as_ref().is_err_and(|why| why.contains("compare with the original")), "the reply refuses with the comparison's reason: {reply:?}");
    assert_eq!(gradient_map(h.state(), gm), edited, "the layer is not reset");
}

/// Opens the Properties panel menu by keyboard (focus on Panel Menu button + Enter) and returns
/// `(label, disabled, toggled)` for each menu item top to bottom.
fn open_menu_by_keyboard(h: &mut egui_kittest::Harness<'static, Box<PhotocraftApp>>) -> Vec<(String, bool, Option<bool>)> {
    h.get_by_role_and_label(Role::TabPanel, "Properties").get_by_role_and_label(Role::Button, "Panel Menu").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(12);
    let is_row = |role: Role| matches!(role, Role::MenuItem | Role::MenuItemCheckBox | Role::MenuItemRadio);
    h.query_all_by_role(Role::Menu)
        .map(|menu| {
            let mut rows: Vec<(f32, String, bool, Option<bool>)> = menu
                .children_recursive()
                .filter(|node| is_row(node.accesskit_node().role()))
                .map(|node| {
                    let n = node.accesskit_node();
                    (node.rect().center().y, n.label().unwrap_or_default().to_string(), n.is_disabled(), n.toggled().map(|t| t == Toggled::True))
                })
                .collect();
            rows.sort_by(|a, b| a.0.total_cmp(&b.0));
            rows.into_iter().map(|(_, label, disabled, toggled)| (label, disabled, toggled)).collect::<Vec<_>>()
        })
        .filter(|rows| rows.iter().any(|(label, _, _)| label.starts_with("Reset Gradient Map")))
        .min_by_key(Vec::len)
        .expect("the Properties panel menu opened by keyboard")
}

#[test]
fn gradient_map_menu_opens_by_keyboard_with_expected_order_and_accessible_states() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut app, _, gm) = app();
    panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
    app.run("window.panel.iconic", json!({"panel": "properties", "iconic": false})).unwrap();
    panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();

    let mut h = app_harness(app);
    let doc = h.state().session.active().unwrap().doc.id;
    let opened = crate::panels::adjustment_bottom_row::found(h.state(), doc, gm).expect("Properties recorded opening settings").clone();

    let rows = open_menu_by_keyboard(&mut h);
    let labels: Vec<&str> = rows.iter().map(|(l, _, _)| l.as_str()).collect();
    let auto = labels.iter().position(|&l| l == "Auto-Select Parameter").expect("Auto-Select Parameter is listed");
    assert_eq!(labels[auto..], ["Auto-Select Parameter", "Reset Gradient Map", "Close", "Close Tab Group"], "exact menu order: {rows:?}");
    assert!(rows[auto].1, "Auto-Select Parameter is disabled");
    assert_eq!(rows[auto].2, Some(false), "Auto-Select Parameter is unchecked");
    assert!(rows[auto + 1].1, "Reset Gradient Map is disabled while unchanged");

    // Close menu, edit the layer, reopen by keyboard: Reset Gradient Map is now enabled.
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    h.state_mut().run("layer.setAdjustment", json!({"layer": gm.0, "reverse": true})).unwrap();
    h.run_steps(4);

    let rows = open_menu_by_keyboard(&mut h);
    let auto = rows.iter().position(|(l, _, _)| l == "Auto-Select Parameter").expect("Auto-Select Parameter is listed");
    assert!(rows[auto].1, "Auto-Select Parameter stays disabled after edit");
    assert!(!rows[auto + 1].1, "Reset Gradient Map is enabled after edit");

    // Close menu, fire Reset Gradient Map, and verify it greys again while keeping the opening `found` state.
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    fire(h.state_mut(), &reset());
    h.run_steps(4);
    assert_eq!(
        crate::panels::adjustment_bottom_row::found(h.state(), doc, gm),
        Some(&opened),
        "Reset Gradient Map preserves the opening settings for View previous state"
    );
    let rows = open_menu_by_keyboard(&mut h);
    let auto = rows.iter().position(|(l, _, _)| l == "Auto-Select Parameter").expect("Auto-Select Parameter is listed");
    assert!(rows[auto + 1].1, "Reset Gradient Map is disabled again after Reset");
}
