use super::*;
use egui_kittest::kittest::Queryable;
use photocraft_engine::prefs::SavedPrefsExt;

fn plugin_fields(app: &PhotocraftApp) -> &Map<String, Value> {
    &app.framework.dialogs.get::<crate::dialogs::plugin_dialog::PluginDialog>().unwrap().fields
}

fn plugin_fields_mut(app: &mut PhotocraftApp) -> &mut Map<String, Value> {
    &mut crate::dialogs::plugin_dialog::get_mut(app).unwrap().fields
}

const MENU: &str = "plugin.filter.local.skinsmooth.skin-smooth";
const ID: &str = "local.skinsmooth.skin-smooth";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("plugin.install", json!({"path":concat!(env!("CARGO_MANIFEST_DIR"), "/../plugins/tests/fixtures/skin-smooth.wasm")})).unwrap();
    app.run("file.new", json!({"width":16,"height":16})).unwrap();
    app
}

fn harness(size: egui::Vec2, theme: crate::theme::AppTheme) -> egui_kittest::Harness<'static, Box<PhotocraftApp>> {
    let app = app();
    let mut h = egui_kittest::Harness::builder()
        .with_size(size)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, theme.clone());
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, MENU, json!({})).unwrap();
    h.run_steps(12);
    h
}

fn choose(h: &mut egui_kittest::Harness<'static, Box<PhotocraftApp>>, name: &str) {
    h.query_all_by_label("Preset").last().unwrap().click();
    h.run_steps(3);
    h.get_by_label(name).click();
    h.run_steps(3);
}

#[test]
fn an_unmanaged_plugin_keeps_its_own_preset_parameter() {
    let mut app = app();
    app.run("plugin.install", json!({"path":concat!(env!("CARGO_MANIFEST_DIR"), "/../plugins/tests/fixtures/invert.wasm")})).unwrap();
    let fields = json!({"id":"org.photocraft.example.invert", "__command":"plugin.run",
        "__spec":r#"{"preset":"first|second"}"#, "preset":"first", "__presetValues":{"preset":"first"}});
    let mut fields = fields.as_object().unwrap().clone();
    fields.insert("preset".into(), json!("second"));
    sync_values(&mut fields);
    assert_eq!(fields["__presetDirty"], true, "the plug-in parameter is an editable setting");
}

#[test]
fn selected_builtin_survives_edits_and_reset_preserves_switches() {
    let mut app = app();
    crate::menus::invoke(&mut app, &egui::Context::default(), MENU, json!({})).unwrap();
    let mut fields = plugin_fields(&app).clone();
    assert_eq!(fields["__pluginPreset"], "builtin:natural");
    assert_eq!(fields["preset"], "manual");
    fields.insert("fine".into(), json!(12.0));
    fields.insert("skinOnly".into(), json!(false));
    fields.insert("__preview".into(), json!(true));
    sync_values(&mut fields);
    assert_eq!(fields["__presetDirty"], true);
    assert_eq!(fields["__pluginPreset"], "builtin:natural");
    reset(&saved(&app, ID), &mut fields);
    assert_eq!(fields["fine"], 45.0);
    assert_eq!(fields["skinOnly"], false);
    assert_eq!(fields["__preview"], true);
    assert_eq!(fields["__presetDirty"], false);
    assert!(select(&saved(&app, ID), &mut fields, "builtin:soft"));
    assert_eq!(fields["fine"], 70.0);
    assert_eq!(fields["skinOnly"], false);
    fields.insert("fine".into(), json!(70.0));
    sync_values(&mut fields);
    assert_eq!(fields["__presetDirty"], false, "slider float and manifest integer are equal");
    fields.insert("fine".into(), json!(13));
    reset(&saved(&app, ID), &mut fields);
    assert_eq!(fields["fine"], 70.0, "Alt+Reset uses the same selected baseline");
    assert_eq!(fields["skinOnly"], false);
    let m = photocraft_plugins::registry::get(ID).unwrap();
    assert_eq!(m.manifest().preset_values["soft"]["fine"], 70, "built-ins were not changed");
}

/// Drives the preset controls through cancel, save, Reset and delete while proving no document revision is committed.
#[test]
fn merged_menu_new_cancel_save_reset_and_delete() {
    let mut h = harness(egui::vec2(1280.0, 800.0), crate::theme::AppTheme::pro());
    assert!(h.query_by_label("Saved presets").is_none());
    h.query_all_by_label("Preset").last().unwrap().click();
    h.run_steps(3);
    assert!(h.query_by_label("Manual").is_none());
    for name in ["Natural", "Soft", "Clean"] {
        assert!(h.query_by_label(name).is_some());
    }
    h.get_by_label("Soft").click();
    h.run_steps(3);
    assert_eq!(plugin_fields(h.state())["fine"], 70.0);
    let revision = h.state().session.active().unwrap().revision;
    h.get_by_label("New…").click();
    h.run_steps(12);
    let name = h.query_all_by_label("Preset name").last().unwrap();
    assert!(name.is_focused());
    h.event(egui::Event::Text("Discarded".into()));
    h.run_steps(3);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(h.state().framework.dialogs.stack().ids().count(), 1);
    assert!(!h.state().session.prefs().dialogs.contains_key(&format!("plugin.presets.{ID}")));
    h.get_by_label("New…").click();
    h.run_steps(12);
    h.event(egui::Event::Text("Portrait".into()));
    h.run_steps(3);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().framework.dialogs.stack().ids().count(), 1);
    assert_eq!(plugin_fields(h.state())["__pluginPreset"], "saved:Portrait");
    plugin_fields_mut(h.state_mut()).insert("fine".into(), json!(12));
    h.run_steps(3);
    assert_eq!(plugin_fields(h.state())["__presetDirty"], true);
    h.get_by_label("Reset preset").click();
    h.run_steps(3);
    assert_eq!(plugin_fields(h.state())["fine"], 70.0);
    choose(&mut h, "Natural");
    choose(&mut h, "Portrait");
    assert_eq!(plugin_fields(h.state())["fine"], 70.0);
    h.get_by_label("Delete").click();
    h.run_steps(3);
    assert_eq!(plugin_fields(h.state())["__pluginPreset"], "builtin:natural");
    assert_eq!(plugin_fields(h.state())["fine"], 45.0);
    assert!(h.state().session.prefs().dialogs[&format!("plugin.presets.{ID}")].as_object().unwrap().is_empty());
    assert_eq!(h.state().session.active().unwrap().revision, revision, "preset operations never commit pixels");
}

#[test]
fn preset_and_switches_survive_cancel_and_reload_without_saving_drafts() {
    let mut h = harness(egui::vec2(1280.0, 1000.0), crate::theme::AppTheme::pro());
    h.state_mut().run("plugin.preset.save", json!({"id": ID, "name": "Portrait", "params": {"fine": 13}})).unwrap();
    h.run_steps(3);
    choose(&mut h, "Portrait");
    h.get_by_label("Skin Only").click();
    h.run_steps(3);
    h.get_by_label("Preview").click();
    h.run_steps(3);
    plugin_fields_mut(h.state_mut()).insert("fine".into(), json!(11));
    h.run_steps(3);
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    let mut restored = app();
    restored.session.load_prefs_json(&h.state().session.prefs_to_json()).unwrap();
    restored.framework.move_memories(&mut restored.session);
    crate::menus::invoke(&mut restored, &h.ctx, MENU, json!({})).unwrap();
    let fields = plugin_fields(&restored);
    assert_eq!(fields["__pluginPreset"], "saved:Portrait");
    assert_eq!(fields["fine"], 13.0, "the preset is restored, not the unsaved draft");
    assert_eq!(fields["skinOnly"], false);
    assert_eq!(fields["__preview"], true);
}

#[test]
fn startup_recovers_migrated_plugin_preferences_without_replacing_newer_choices() {
    let preset_key = format!("plugin.presets.{ID}");
    let choices_key = format!("plugin.choices.{ID}");
    let preset_scope = format!("photocraft.{preset_key}");
    let choices_scope = format!("photocraft.{choices_key}");
    for newer_choices in [false, true] {
        let mut app = app();
        app.session.prefs.edit(|prefs| {
            prefs.sections.insert(
                "remembered".into(),
                json!({(preset_scope.clone()): {"Portrait": {"fine": 13}},
                    (choices_scope.clone()): {"__pluginPreset": "saved:Portrait", "__preview": false},
                    "photocraft.filter.gaussianBlur": {"radius": 5}}),
            );
            if newer_choices {
                prefs.dialogs.insert(choices_key.clone(), json!({"__pluginPreset": "saved:Portrait", "__preview": true}));
            }
        });
        app.framework.move_memories(&mut app.session);
        crate::menus::invoke(&mut app, &egui::Context::default(), MENU, json!({})).unwrap();
        let fields = plugin_fields(&app);
        assert_eq!(fields["__pluginPreset"], "saved:Portrait");
        assert_eq!(fields["fine"], 13.0);
        assert_eq!(fields["__preview"], newer_choices);
        assert_eq!(app.session.prefs().sections["remembered"], json!({"photocraft.filter.gaussianBlur": {"radius": 5}}));
    }
}

/// Exercises name validation and a vanished parent so the UI cannot silently overwrite a preset.
#[test]
fn duplicate_names_and_orphaned_save_dialogs_do_not_overwrite_presets() {
    let mut h = harness(egui::vec2(1280.0, 800.0), crate::theme::AppTheme::pro());
    h.state_mut().run("plugin.preset.save", json!({"id":ID,"name":"Portrait","params":{"fine":13}})).unwrap();
    h.get_by_label("New…").click();
    h.run_steps(12);
    let id = h.state().framework.dialogs.stack().top().unwrap();
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "name", json!(" Portrait ")).unwrap();
    assert!(crate::dialogs::testing::confirm(h.state_mut(), id).is_err());
    assert_eq!(h.state().framework.dialogs.stack().ids().count(), 2, "invalid input leaves the name editor open");
    assert_eq!(h.state().session.prefs().dialogs[&format!("plugin.presets.{ID}")]["Portrait"]["fine"], 13.0);
    for name in ["", "\n", "a\nb", &"x".repeat(65)] {
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, "name", json!(name)).unwrap();
        assert!(crate::dialogs::testing::confirm(h.state_mut(), id).is_err());
    }
    crate::dialogs::testing::cancel(h.state_mut(), dialog_id("plugin.run")).unwrap();
    assert!(crate::dialogs::testing::confirm(h.state_mut(), id).is_err());
}

#[test]
fn preset_limit_keeps_the_draft_open_and_allows_retry_after_deletion() {
    let mut h = harness(egui::vec2(1280.0, 800.0), crate::theme::AppTheme::pro());
    let key = format!("plugin.presets.{ID}");
    for i in 0..64 {
        h.state_mut().run("plugin.preset.save", json!({"id":ID,"name":format!("Preset {i}"),"params":{"fine":13}})).unwrap();
    }
    assert!(h.state_mut().run("plugin.preset.save", json!({"id":ID,"name":"Preset 64","params":{"fine":13}})).is_err());
    let presets = h.state().session.prefs().dialogs[&key].clone();
    h.get_by_label("New…").click();
    h.run_steps(12);
    h.event(egui::Event::Text(" New portrait ".into()));
    h.run_steps(3);
    let id = h.state().framework.dialogs.stack().top().unwrap();
    assert!(crate::dialogs::testing::confirm(h.state_mut(), id).is_err());
    assert_eq!(h.state().framework.dialogs.stack().ids().count(), 2, "the preset limit must be checked before closing the editor");
    assert_eq!(h.state().framework.dialogs.get::<PresetName>().unwrap().name, " New portrait ", "keep the user's input intact");
    assert_eq!(h.state().session.prefs().dialogs[&key], presets, "a failed save leaves existing presets untouched");
    h.get_by_label("At most 64 presets per plug-in.");
    h.state_mut().run("plugin.preset.remove", json!({"id":ID,"name":"Preset 0"})).unwrap();
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    assert_eq!(h.state().framework.dialogs.stack().ids().count(), 1);
    assert_eq!(plugin_fields(h.state())["__pluginPreset"], "saved:New portrait");
    assert_eq!(h.state().session.prefs().dialogs[&key].as_object().unwrap().len(), 64);
}

#[test]
fn missing_saved_selection_falls_back_and_saved_selection_keeps_independent_skin_only() {
    let mut app = app();
    app.run("plugin.preset.save", json!({"id":ID,"name":"Natural","params":{"fine":17,"skinOnly":true}})).unwrap();
    app.session
        .prefs
        .edit(|prefs| prefs.dialogs.insert(format!("plugin.choices.{ID}"), json!({"__pluginPreset":"saved:Natural","skinOnly":false,"__preview":true})));
    crate::menus::invoke(&mut app, &egui::Context::default(), MENU, json!({})).unwrap();
    assert_eq!(plugin_fields(&app)["fine"], 17.0);
    assert_eq!(plugin_fields(&app)["skinOnly"], false);
    assert_eq!(plugin_fields(&app)["__pluginPreset"], "saved:Natural", "same label as a built-in is unambiguous");
    crate::dialogs::testing::cancel(&mut app, craft::ui::dialog::dialog_id("plugin.run")).unwrap();
    app.run("plugin.preset.remove", json!({"id":ID,"name":"Natural"})).unwrap();
    crate::menus::invoke(&mut app, &egui::Context::default(), MENU, json!({})).unwrap();
    assert_eq!(plugin_fields(&app)["__pluginPreset"], "builtin:natural");
    assert_eq!(plugin_fields(&app)["fine"], 45.0);
    assert_eq!(plugin_fields(&app)["skinOnly"], false);
}

/// Checks action visibility with short windows and maximum-length names across every theme.
#[test]
fn preset_header_and_new_dialog_fit_all_themes_and_short_windows() {
    for theme in crate::theme::AppTheme::all() {
        for size in [egui::vec2(800.0, 480.0), egui::vec2(1280.0, 800.0)] {
            let mut h = harness(size, theme.clone());
            let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            for label in ["Skin Smooth", "New…", "Delete", "Reset preset", "Preview", "OK", "Cancel"] {
                let rect = h.query_all_by_label(label).next().unwrap().rect();
                assert!(bounds.contains_rect(rect), "{theme:?} {size:?}: {label} {rect:?}");
            }
            assert!(h.get_by_label("New…").rect().bottom() < h.query_all_by_label("Fine").next().unwrap().rect().top());
            let long_name = "W".repeat(64);
            h.state_mut().run("plugin.preset.save", json!({"id":ID,"name":long_name,"params":{"fine":27}})).unwrap();
            choose(&mut h, &long_name);
            for label in ["New…", "Delete", "Reset preset"] {
                assert!(bounds.contains_rect(h.query_all_by_label(label).next().unwrap().rect()), "long preset name must not push actions out of view");
            }
            h.get_by_label("New…").click();
            h.run_steps(12);
            for label in ["New Preset", "Save"] {
                assert!(bounds.contains_rect(h.query_all_by_label(label).next().unwrap().rect()));
            }
        }
    }
}

#[test]
fn another_plugins_skin_only_colors_survive_builtin_preset_restore() {
    // Reuse the sandbox fixture with same-length, padded manifest data; its filter is never run.
    let mut bytes = include_bytes!("../../../../plugins/tests/fixtures/skin-smooth.wasm").to_vec();
    let start = bytes.windows(8).position(|w| w == b"{\n  \"id\"").unwrap();
    let mut stream = serde_json::Deserializer::from_slice(&bytes[start..]).into_iter::<Value>();
    let mut manifest = stream.next().unwrap().unwrap();
    let length = stream.byte_offset();
    manifest["id"] = json!("test.presets.colors");
    manifest["accelerator"] = json!("");
    manifest["params"]["skinOnly"] = json!({"type":"colors"});
    for values in manifest["presetValues"].as_object_mut().unwrap().values_mut() {
        values["skinOnly"] = json!([]);
    }
    let colors = json!([[0.7, 0.5, 0.4]]);
    manifest["presetValues"]["soft"]["skinOnly"] = colors.clone();
    let encoded = serde_json::to_vec(&manifest).unwrap();
    assert!(encoded.len() <= length);
    bytes[start..start + length].fill(b' ');
    bytes[start..start + encoded.len()].copy_from_slice(&encoded);
    photocraft_plugins::registry::install_bytes(&bytes).unwrap();
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.prefs.edit(|p| p.dialogs.insert("plugin.choices.test.presets.colors".into(), json!({"__pluginPreset":"builtin:soft"})));
    let mut fields = json!({"id":"test.presets.colors","__command":"plugin.run","skinOnly":[]}).as_object().unwrap().clone();
    restore_choices(&app, &mut fields);
    assert_eq!(fields["skinOnly"], colors);
    assert_eq!(crate::filter_dialog::params_of(&fields)["skinOnly"], colors);
}
