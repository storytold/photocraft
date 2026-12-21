//! #14260: committed engine memory restores Convert to Profile without shared-form overrides.
use super::*;
use craft::ui::runtime::memory::set_saved_value;
use photocraft_engine::prefs::SavedPrefsExt;

const COMMAND: &str = photocraft_engine::color_cmds::CONVERT_PROFILE_MEMORY;

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), Default::default())
}

fn document(app: &mut PhotocraftApp, mode: &str) {
    app.run("file.new", json!({"width": 4, "height": 4, "background": "#c81e1e"})).unwrap();
    if mode != "rgb" {
        app.run(&format!("image.mode.{mode}"), json!({})).unwrap();
    }
    app.sync_views();
}

fn passes(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    for _ in 0..3 {
        crate::testing::run_ui(&ctx, Default::default(), |ui| crate::dialogs::run(app, ui));
    }
}

fn opened(app: &mut PhotocraftApp) -> (DialogId, Value) {
    let id = open(app, COMMAND).unwrap();
    passes(app);
    let form = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
    (id, command_params(COMMAND, form.fields()))
}

fn cancel(app: &mut PhotocraftApp, id: DialogId) {
    let ctx = app.ctx().clone();
    crate::dialogs::cancel(app, &ctx, id).unwrap();
    passes(app);
}

fn set(app: &mut PhotocraftApp, id: DialogId, key: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
}

#[test]
fn fresh_destinations_change_only_the_measured_sources_and_leave_option_defaults() {
    for (mode, expected) in [
        ("rgb", "working-rgb"),
        ("cmyk", "working-rgb"),
        ("lab", "working-rgb"),
        ("indexedColor", "working-rgb"),
        ("grayscale", "srgb"),
        ("multichannel", "srgb"),
    ] {
        let mut app = app();
        document(&mut app, mode);
        let (id, fields) = opened(&mut app);
        assert_eq!(fields["profile"], expected, "{mode}");
        for (key, value) in [
            ("intent", json!("relative")),
            ("bpc", json!(true)),
            ("dither", json!(matches!(mode, "rgb" | "cmyk" | "lab" | "indexedColor"))),
            ("flatten", json!(false)),
        ] {
            assert_eq!(fields[key], value, "fresh {mode}: {key}");
        }
        cancel(&mut app, id);
    }
}

#[test]
fn a_scripted_cross_mode_conversion_restores_its_source_destination_and_global_options() {
    let mut app = app();
    document(&mut app, "rgb");
    app.run("layer.new.layer", json!({})).unwrap();
    app.run(COMMAND, json!({"profile": "coated-cmyk", "intent": "saturation", "bpc": false, "dither": true, "flatten": true})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.mode, photocraft_doc::ColorMode::Cmyk);
    let (id, fields) = opened(&mut app);
    assert_eq!(fields["profile"], "working-rgb", "no destination has been used from CMYK yet");
    cancel(&mut app, id);
    document(&mut app, "rgb");
    app.run("layer.new.layer", json!({})).unwrap();
    let (id, fields) = opened(&mut app);
    assert_eq!(fields["profile"], "working-cmyk", "memory belongs to the pre-conversion RGB source");
    for (key, value) in [("intent", json!("saturation")), ("bpc", json!(false)), ("dither", json!(true)), ("flatten", json!(true))] {
        assert_eq!(fields[key], value, "{key}");
    }
    cancel(&mut app, id);
}

#[test]
fn dialog_ok_remembers_after_conversion_but_preview_and_cancel_do_not() {
    let mut app = app();
    document(&mut app, "rgb");
    let (id, _) = opened(&mut app);
    set(&mut app, id, "profile", json!("adobe-rgb-compat"));
    set(&mut app, id, "intent", json!("saturation"));
    set(&mut app, id, "dither", json!(true));
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    passes(&mut app);
    let before = app.session.prefs().dialogs[COMMAND].clone();
    let original = app.session.active().unwrap().doc.clone();
    let history = app.session.active().unwrap().history.past_len();
    let (id, fields) = opened(&mut app);
    assert_eq!(fields["profile"], "working-rgb");
    assert_eq!(fields["intent"], "saturation");
    set(&mut app, id, "profile", json!("coated-cmyk"));
    set(&mut app, id, "intent", json!("absolute"));
    passes(&mut app);
    let form = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
    let params = command_params(COMMAND, form.fields());
    assert!(preview_document(&original, app.session.active().unwrap().active_layer, COMMAND, &params, 1).is_some());
    assert_eq!(app.session.prefs().dialogs[COMMAND], before, "preview has its own session");
    cancel(&mut app, id);
    assert_eq!(app.session.prefs().dialogs[COMMAND], before);
    assert_eq!(app.session.active().unwrap().doc, original);
    assert_eq!(app.session.active().unwrap().history.past_len(), history);
    let (id, fields) = opened(&mut app);
    assert_eq!(fields["profile"], "working-rgb");
    assert_eq!(fields["intent"], "saturation");
    cancel(&mut app, id);
}

#[test]
fn engine_memory_survives_app_startup_migration_and_a_settings_restart() {
    let mut app = app();
    document(&mut app, "grayscale");
    app.run(COMMAND, json!({"profile": "adobe-rgb-compat", "intent": "absolute", "flatten": true})).unwrap();
    let memory = app.session.prefs().dialogs[COMMAND].clone();
    let mut session = photocraft_engine::Session::new();
    assert!(session.load_prefs_json(&app.session.prefs_to_json()).unwrap().is_empty());
    let mut restarted = PhotocraftApp::new(session, Default::default());
    assert_eq!(restarted.session.prefs().dialogs[COMMAND], memory, "startup must not move engine-owned preferences away");
    document(&mut restarted, "grayscale");
    let (id, fields) = opened(&mut restarted);
    assert_eq!(fields["profile"], "working-rgb");
    assert_eq!(fields["intent"], "absolute");
    assert_eq!(fields["flatten"], true);
    cancel(&mut restarted, id);
}

#[test]
fn old_form_preferences_are_fallbacks_and_never_override_a_committed_conversion() {
    let mut app = app();
    document(&mut app, "rgb");
    let mut old = DialogFields::new();
    old.set("profile", FieldValue::Text("display-p3".into()));
    old.set("intent", FieldValue::Text("absolute".into()));
    old.set("rasterizePlaced", FieldValue::Bool(true));
    set_saved_value::<Option<DialogFields>>(app.ctx(), &SaveKey::named(crate::dialogs::params::memory_scope(COMMAND)), Some(old));
    let (id, fields) = opened(&mut app);
    assert_eq!(fields["profile"], "display-p3");
    assert_eq!(fields["intent"], "absolute");
    assert_eq!(fields["rasterizePlaced"], true);
    cancel(&mut app, id);
    app.run(COMMAND, json!({"profile": "sgray", "intent": "saturation"})).unwrap();
    document(&mut app, "rgb");
    let (id, fields) = opened(&mut app);
    assert_eq!(fields["profile"], "working-gray");
    assert_eq!(fields["intent"], "saturation");
    assert_eq!(fields["rasterizePlaced"], true, "unowned form options keep their existing memory");
    cancel(&mut app, id);
}

#[test]
fn a_no_op_conversion_keeps_legacy_form_fallbacks() {
    let mut app = app();
    document(&mut app, "rgb");
    app.run("edit.assignProfile", json!({"profile": "display-p3"})).unwrap();
    let mut legacy = DialogFields::new();
    legacy.set("profile", FieldValue::Text("display-p3".into()));
    legacy.set("intent", FieldValue::Text("absolute".into()));
    let ctx = app.ctx().clone();
    let key = SaveKey::named(crate::dialogs::params::memory_scope(COMMAND));
    set_saved_value(&ctx, &key, Some(legacy));
    let (id, fields) = opened(&mut app);
    assert_eq!(fields["profile"], "display-p3");
    assert_eq!(fields["intent"], "absolute");
    let history = app.session.active().unwrap().history.past_len();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    passes(&mut app);
    assert_eq!(app.session.active().unwrap().history.past_len(), history, "the current profile was already Display P3");
    assert!(!app.session.prefs().dialogs.contains_key(COMMAND), "no conversion replaced the legacy fallbacks");
    let (id, fields) = opened(&mut app);
    assert_eq!(fields["profile"], "display-p3");
    assert_eq!(fields["intent"], "absolute");
    cancel(&mut app, id);
}

#[test]
fn legacy_engine_fields_and_unmeasured_destination_memory_keep_their_existing_behavior() {
    let mut session = photocraft_engine::Session::new();
    session.edit_prefs(|prefs| {
        prefs.dialogs.insert(COMMAND.into(), json!({"profile": "display-p3", "intent": "absolute", "rasterizePlaced": true}));
    });
    let mut app = PhotocraftApp::new(session, Default::default());
    document(&mut app, "multichannel");
    let (id, fields) = opened(&mut app);
    assert_eq!(fields["profile"], "display-p3");
    assert_eq!(fields["intent"], "absolute");
    assert_eq!(fields["rasterizePlaced"], true);
    let spec = photocraft_engine::commands::find(COMMAND).unwrap();
    assert!(params(&mut app, COMMAND, spec.params).iter().find(|p| p.key == "profile").unwrap().is_remembered());
    cancel(&mut app, id);
    document(&mut app, "rgb");
    assert!(!params(&mut app, COMMAND, spec.params).iter().find(|p| p.key == "profile").unwrap().is_remembered());
}

#[test]
fn conversion_preview_preserves_live_scratch_and_cache_settings() {
    // Process-wide settings must be tested outside the parallel UI test process.
    const CHILD: &str = "PHOTOCRAFT_CONVERT_PREVIEW_SETTINGS_TEST_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "dialogs::filter_dialog::convert_profile_memory_tests::conversion_preview_preserves_live_scratch_and_cache_settings"])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success(), "isolated preview settings test failed: {status}");
        return;
    }

    let mut app = app();
    document(&mut app, "rgb");
    let scratch = tempfile::tempdir().unwrap();
    app.session.edit_prefs(|prefs| {
        prefs.performance.memory_usage_percent = None;
        prefs.performance.memory_usage_mb = 2048;
        prefs.performance.effect_cache_mb = 128;
        prefs.scratch_disks.disks = vec![photocraft_engine::prefs::ScratchDisk { path: scratch.path().to_string_lossy().into_owned(), enabled: true }];
    });
    // The configured memory ceiling, not the tile budget: the residency worker moves that with the
    // process's live memory between samples.
    let live = || {
        let spill = photocraft_raster::spill::stats();
        let ceiling = photocraft_raster::memory::stats().1.process_ceiling_bytes;
        (spill.dir, ceiling, photocraft_compose::effect_cache_budget(), photocraft_raster::memory::configuration_generation())
    };
    let before = live();
    assert_eq!(before.0.as_deref(), Some(scratch.path()));
    assert_eq!(before.1, 2048 * 1024 * 1024);
    assert_eq!(before.2, 128 * 1024 * 1024);
    let original = app.session.active().unwrap().doc.clone();
    let params = json!({"profile": "adobe-rgb-compat", "intent": "saturation"});
    assert!(preview_document(&original, app.session.active().unwrap().active_layer, COMMAND, &params, 1).is_some());
    assert_eq!(live(), before, "a throwaway preview must not apply its default preferences");
    assert_eq!(app.session.active().unwrap().doc, original);
    assert!(!app.session.prefs().dialogs.contains_key(COMMAND), "preview memory belongs to the throwaway session");
    app.session.edit_prefs(|prefs| prefs.scratch_disks.disks.clear());
}

#[test]
fn confirmed_rasterize_choice_beats_the_older_engine_fallback() {
    let mut app = app();
    document(&mut app, "rgb");
    app.session.edit_prefs(|prefs| {
        prefs.dialogs.insert(COMMAND.into(), json!({"rasterizePlaced": true}));
    });
    let (id, fields) = opened(&mut app);
    assert_eq!(fields["rasterizePlaced"], true, "without form memory, keep the engine fallback");
    set(&mut app, id, "profile", json!("display-p3"));
    set(&mut app, id, "rasterizePlaced", json!(false));
    let ctx = app.ctx().clone();
    let history = app.session.active().unwrap().history.past_len();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    passes(&mut app);
    assert_eq!(app.session.active().unwrap().history.past_len(), history + 1);
    assert_eq!(app.session.prefs().dialogs[COMMAND]["rasterizePlaced"], true, "engine preference remains a fallback");
    let (id, fields) = opened(&mut app);
    assert_eq!(fields["rasterizePlaced"], false, "retain the newer successful dialog choice");
    cancel(&mut app, id);
}

#[test]
fn unmeasured_profile_uses_hosted_choice_but_measured_destination_still_wins() {
    let mut app = app();
    app.session.edit_prefs(|prefs| {
        prefs.dialogs.insert(COMMAND.into(), json!({"profile": "display-p3", "destinations": {"Rgb": "working-gray"}}));
    });
    let mut form = DialogFields::new();
    form.set("profile", FieldValue::Text("adobe-rgb-compat".into()));
    set_saved_value(&app.ctx().clone(), &SaveKey::named(crate::dialogs::params::memory_scope(COMMAND)), Some(form));
    for (mode, expected) in [("multichannel", "adobe-rgb-compat"), ("rgb", "working-gray")] {
        document(&mut app, mode);
        let (id, fields) = opened(&mut app);
        assert_eq!(fields["profile"], expected, "{mode}");
        cancel(&mut app, id);
    }
}
