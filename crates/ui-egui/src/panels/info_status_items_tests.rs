//! #35239: Info panel Status Information items (Document Profile, Document Dimensions, Layer Count)
//! and the Info › Panel Options dialog.

use craft::automation::{ControlRequest, Reply};
use craft::ui::dialog::{DialogResult, StackDialog};
use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::options::InfoPanelOptionsDialog;
use super::{InfoPanelOptions, OPTIONS_PREF, info_panel, persist_options, restore_options};
use crate::PhotocraftApp;
use crate::panels::{region_versions, registry};

fn call(app: &mut PhotocraftApp, ctx: &egui::Context, method: &str, params: Value) -> Value {
    let (req, _rx) = ControlRequest::new(method, params);
    match crate::control::handle(app, ctx, &req) {
        Reply::Done(v) => v,
        _ => panic!("{method}: expected an immediate reply"),
    }
}

fn panel_options_command(app: &PhotocraftApp) -> CommandRef {
    let info = registry::entry("info").expect("info panel registered");
    (info.rows)(app)
        .into_iter()
        .find_map(|row| match row {
            PanelRow::Command(command) if command.id.as_str() == "info.panel_options" => Some(command),
            _ => None,
        })
        .expect("Panel Options… command in Info panel menu")
}

#[test]
fn info_shows_document_profile_dimensions_and_layer_count_when_enabled() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(420.0, 520.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| info_panel(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());

    // No document: even with all status items enabled, nothing shows.
    h.state_mut().ui.info_options = InfoPanelOptions { document_profile: true, document_dimensions: true, layer_count: true };
    h.step();
    assert!(h.query_by_label_contains("bpc").is_none());
    assert!(h.query_by_label_contains("ppi").is_none());
    assert!(h.query_by_label_contains("Layer").is_none());

    // Reset to defaults and create an 800 x 600 @ 200 ppi sRGB 8-bit document (= 4 in x 3 in).
    h.state_mut().ui.info_options = InfoPanelOptions::default();
    h.state_mut().run("file.new", json!({"width": 800, "height": 600, "resolution": 200, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
    h.state_mut().run("prefs.set", json!({"path": "unitsAndRulers.rulers", "value": "inches"})).unwrap();
    h.step();
    assert!(h.query_by_label_contains("Doc:").is_some(), "Document Sizes still shows by default");
    assert!(h.query_by_label_contains("bpc").is_none(), "Document Profile is off by default");
    assert!(h.query_by_label_contains("ppi").is_none(), "Document Dimensions is off by default");
    assert!(h.query_by_label_contains("Layer").is_none(), "Layer Count is off by default");

    // Enable all three Status Information options.
    h.state_mut().ui.info_options = InfoPanelOptions { document_profile: true, document_dimensions: true, layer_count: true };
    h.step();
    let expected_profile = super::super::chrome_ui::status_values(h.state()).document_profile.expect("document profile");
    assert!(expected_profile.contains("(8bpc)"), "expected 8bpc profile, got {expected_profile}");
    assert!(h.query_by_label(&expected_profile).is_some(), "Info shows {expected_profile}");
    assert!(h.query_by_label("4 in x 3 in (200 ppi)").is_some(), "Info shows dimensions in inches with ppi");
    assert!(h.query_by_label("1 Layer").is_some(), "Info shows singular Layer Count");

    // Adding a layer updates Layer Count to plural.
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.step();
    assert!(h.query_by_label("2 Layers").is_some(), "Info updates to plural Layer Count");
    assert!(h.query_by_label("1 Layer").is_none());

    // Switching ruler units updates Document Dimensions immediately.
    h.state_mut().run("prefs.set", json!({"path": "unitsAndRulers.rulers", "value": "pixels"})).unwrap();
    h.step();
    assert!(h.query_by_label("800 px x 600 px (200 ppi)").is_some(), "Info shows dimensions in pixels");
    assert!(h.query_by_label("4 in x 3 in (200 ppi)").is_none());

    // Quick Mask keeps showing the enabled status lines.
    h.state_mut().run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    h.step();
    assert!(h.query_by_label(&expected_profile).is_some(), "Quick Mask keeps Document Profile");
    assert!(h.query_by_label("800 px x 600 px (200 ppi)").is_some(), "Quick Mask keeps Document Dimensions");
    assert!(h.query_by_label("2 Layers").is_some(), "Quick Mask keeps Layer Count");
}

#[test]
fn document_profile_shows_bit_depth_for_8_16_and_32_bpc() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for (depth, suffix) in [(8, "(8bpc)"), (16, "(16bpc)"), (32, "(32bpc)")] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.ui.info_options.document_profile = true;
        app.run("file.new", json!({"width": 64, "height": 64, "mode": "rgb", "depth": depth, "background": "white"})).unwrap();
        let expected = super::super::chrome_ui::status_values(&app).document_profile.expect("document profile");
        assert!(expected.ends_with(suffix), "depth {depth} profile {expected:?} ends with {suffix}");

        let mut h = Harness::builder()
            .with_context(app.ctx().clone())
            .with_size(egui::vec2(420.0, 440.0))
            .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| info_panel(app, ui), app);
        PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
        h.step();
        assert!(h.query_by_label(&expected).is_some(), "Info shows {expected} for {depth}-bit");
    }
}

#[test]
fn info_panel_options_dialog_toggles_and_persists_status_items() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 400, "height": 300, "resolution": 100, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
    let cmd = panel_options_command(&app);

    // Panel Options… is enabled in the Info panel menu and opens InfoPanelOptionsDialog.
    let info = registry::entry("info").unwrap();
    let state = (info.states)(&app, info.id).iter().find(|(c, _)| c == &cmd).expect("state for info.panelOptions").1.clone();
    assert_eq!(state, CommandState::new().enabled(true));

    let ctx = app.ctx().clone();
    assert!(registry::run_fired(&mut app, &ctx, &cmd));
    assert!(app.framework.dialogs.get::<InfoPanelOptionsDialog>().is_some(), "Panel Options opens the dialog");

    // Cancel leaves options unchanged.
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(480.0, 400.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            let ctx = ui.ctx().clone();
            app.framework.dialogs.run(ui);
            crate::dialogs::take_results(app, &ctx);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.step();

    for label in ["Document Profile", "Document Dimensions", "Layer Count"] {
        let cb = h.get_by_role_and_label(Role::CheckBox, label);
        assert_eq!(cb.accesskit_node().toggled(), Some(Toggled::False), "{label} starts unchecked");
    }
    h.get_by_role_and_label(Role::CheckBox, "Document Profile").click();
    h.step();
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.step();
    assert_eq!(h.state().ui.info_options, InfoPanelOptions::default(), "Cancel discards changes");

    // Re-open, enable Document Profile and Layer Count, click OK -> applied, invalidated and persisted.
    let version_before = region_versions::panel(h.state(), "info");
    let ctx = h.state().ctx().clone();
    assert!(registry::run_fired(h.state_mut(), &ctx, &cmd));
    h.step();
    h.get_by_role_and_label(Role::CheckBox, "Document Profile").click();
    h.step();
    h.get_by_role_and_label(Role::CheckBox, "Layer Count").click();
    h.step();
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.step();

    let expected = InfoPanelOptions { document_profile: true, document_dimensions: false, layer_count: true };
    assert_eq!(h.state().ui.info_options, expected, "OK applies selected Status Information items");
    assert_ne!(region_versions::panel(h.state(), "info"), version_before, "Info panel version invalidates when options change");

    // Mutating only ui.info_options (with no preference write / settings_rev bump) still invalidates the Info panel version.
    let version_after_ok = region_versions::panel(h.state(), "info");
    h.state_mut().ui.info_options.document_dimensions = true;
    assert_ne!(region_versions::panel(h.state(), "info"), version_after_ok, "Info panel version hashes ui.info_options directly");
    h.state_mut().ui.info_options = expected;

    // Restoring from saved preferences recovers the saved options.
    h.state_mut().ui.info_options = InfoPanelOptions::default();
    restore_options(h.state_mut());
    assert_eq!(h.state().ui.info_options, expected, "saved options restore cleanly");

    // Turning an option off and persisting updates the saved value.
    h.state_mut().ui.info_options.layer_count = false;
    persist_options(h.state_mut());
    h.state_mut().ui.info_options = InfoPanelOptions::default();
    restore_options(h.state_mut());
    assert_eq!(h.state().ui.info_options, InfoPanelOptions { document_profile: true, document_dimensions: false, layer_count: false },);

    // Direct confirm() path returns current dialog state.
    let mut dialog = InfoPanelOptionsDialog::new(expected);
    assert_eq!(StackDialog::confirm(&mut dialog, &h.ctx), Some(expected));
    let _ = DialogResult::Ok(expected);
}

#[test]
fn info_panel_options_survive_startup_migration_across_relaunches() {
    let saved = InfoPanelOptions { document_profile: true, document_dimensions: true, layer_count: false };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.ui.info_options = saved;
    persist_options(&mut app);
    let persisted_prefs = app.session.prefs().clone();

    // First relaunch runs restore_options then move_memories, matching PhotocraftApp::new.
    let mut first_relaunch = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    first_relaunch.session.edit_prefs(|p| *p = persisted_prefs);
    restore_options(&mut first_relaunch);
    first_relaunch.framework.move_memories(&mut first_relaunch.session);
    assert_eq!(first_relaunch.ui.info_options, saved);
    assert!(first_relaunch.session.prefs().dialogs.contains_key(OPTIONS_PREF), "move_memories keeps ui.infoPanelOptions in Preferences.dialogs");

    // Second relaunch restores from the post-migration preferences and still recovers the saved flags.
    let post_migration_prefs = first_relaunch.session.prefs().clone();
    let mut second_relaunch = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    second_relaunch.session.edit_prefs(|p| *p = post_migration_prefs);
    restore_options(&mut second_relaunch);
    assert_eq!(second_relaunch.ui.info_options, saved, "saved options survive startup migration");
}

#[test]
fn info_panel_options_dialog_is_driven_through_automation_without_gui() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let ctx = app.ctx().clone();
    let cmd = panel_options_command(&app);
    assert!(registry::run_fired(&mut app, &ctx, &cmd));

    let id = app.framework.dialogs.get::<InfoPanelOptionsDialog>().expect("dialog open").id().value().to_string();
    let dialogs = call(&mut app, &ctx, "ui.inspect", json!({}))["result"]["dialogs"].as_array().cloned().unwrap_or_default();
    let entry = dialogs.iter().find(|d| d["id"].as_str() == Some(id.as_str())).expect("dialog listed in ui.inspect");
    assert_eq!(entry["fields"], json!({"documentProfile": false, "documentDimensions": false, "layerCount": false}));

    assert_eq!(call(&mut app, &ctx, "ui.dialog.set", json!({"dialog": id, "field": "documentProfile", "value": true}))["ok"], true);
    assert_eq!(call(&mut app, &ctx, "ui.dialog.set", json!({"dialog": id, "field": "documentDimensions", "value": true}))["ok"], true);
    assert_eq!(call(&mut app, &ctx, "ui.dialog.set", json!({"dialog": id, "field": "layerCount", "value": true}))["ok"], true);
    assert_eq!(call(&mut app, &ctx, "ui.dialog.set", json!({"dialog": id, "field": "unknownField", "value": true}))["ok"], false);
    assert_eq!(call(&mut app, &ctx, "ui.dialog.set", json!({"dialog": id, "field": "layerCount", "value": "yes"}))["ok"], false);

    assert_eq!(call(&mut app, &ctx, "ui.dialog.confirm", json!({"dialog": id}))["ok"], true);
    let expected = InfoPanelOptions { document_profile: true, document_dimensions: true, layer_count: true };
    assert_eq!(app.ui.info_options, expected, "confirming via automation updates app.ui.info_options");
    assert_eq!(app.session.prefs().dialogs.get(OPTIONS_PREF), Some(&json!({"documentProfile": true, "documentDimensions": true, "layerCount": true})));
}
