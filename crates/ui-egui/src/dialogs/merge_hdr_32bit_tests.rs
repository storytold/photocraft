//! #14019, using authored grayscale ramps: display-only white point and the post-merge RAW Develop handoff.
use super::merge_hdr_dialog::{self as hdr, COMMAND, TONING, WHITE_POINT};
use crate::PhotocraftApp;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param, ParamKind};
use craft::ui::runtime::env::Label;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use serde_json::{Value, json};

fn ramp_sources(depth: u32, width: u32, height: u32) -> photocraft_engine::Session {
    let mut session = photocraft_engine::Session::new();
    for grey in [0.15, 0.65] {
        session
            .execute("file.new", json!({"width":width,"height":height,"depth":depth,"background":"backgroundColor","backgroundColor":[grey,grey,grey]}))
            .unwrap();
        let state = session.active_mut().unwrap();
        let surface = std::sync::Arc::make_mut(state.doc_mut()).layers[0].surface_mut().unwrap();
        let fmt = surface.format();
        let mut data = vec![0.0; width as usize * height as usize * fmt.channels()];
        for (i, pixel) in data.chunks_exact_mut(fmt.channels()).enumerate() {
            let value = grey as f32 * (0.1 + (i % width as usize) as f32 / width as f32);
            photocraft_raster::from_rgba_into(&fmt, [value, value, value, 1.0], pixel);
        }
        surface.write_region(photocraft_geom::Rect::new(0, 0, width as i32, height as i32), &data);
    }
    session
}
fn sources() -> photocraft_engine::Session {
    ramp_sources(8, 8, 6)
}
/// An authored bracket: a dim field and a seven-times-white highlight, at 1/16 and 1 exposure.
/// The long exposure clips the highlight; the short one keeps it, while most of its field is below the well-exposed range.
fn high_range_sources() -> photocraft_engine::Session {
    let mut session = sources();
    for index in 0..2 {
        assert!(session.set_active(index));
        let state = session.active_mut().unwrap();
        let surface = std::sync::Arc::make_mut(state.doc_mut()).layers[0].surface_mut().unwrap();
        let fmt = surface.format();
        let mut data = vec![0.0; 8 * 6 * fmt.channels()];
        let exposure = if index == 0 { 1.0 / 16.0 } else { 1.0 };
        for (i, pixel) in data.chunks_exact_mut(fmt.channels()).enumerate() {
            let column = i % 8;
            let radiance = if column == 7 { 7.0 } else { 0.03 + 0.005 * column as f32 };
            let signal = photocraft_color::convert::linear_to_srgb((radiance * exposure).min(1.0));
            photocraft_raster::from_rgba_into(&fmt, [signal, signal, signal, 1.0], pixel);
        }
        surface.write_region(photocraft_geom::Rect::new(0, 0, 8, 6), &data);
    }
    session
}
fn input() -> Value {
    json!({"useOpenDocuments":true,"align":false,"exposures":[0,2],"mode":"32"})
}
fn fields() -> DialogFields {
    let mut fields = DialogFields::new();
    fields.set("useOpenDocuments", true);
    fields.set("align", false);
    fields.set("exposures", FieldValue::Json(json!([0, 2])));
    fields.set("mode", "32");
    fields
}
/// The same authored ramps saved by our PNG writer, keeping source identity stable when a merge adds a document.
fn source_paths() -> Vec<String> {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let nr = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("photocraft-hdr32-{}-{nr}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = sources();
    (0..2)
        .map(|i| {
            let mut isolated = photocraft_engine::Session::new();
            isolated.add_document(source.documents()[i].doc.as_ref().clone(), None);
            let path = dir.join(format!("source-{i}.png")).to_string_lossy().into_owned();
            isolated.execute("file.saveACopy", json!({"path":path})).unwrap();
            path
        })
        .collect()
}
fn source_fields() -> DialogFields {
    let mut fields = fields();
    fields.set("useOpenDocuments", false);
    fields.set("paths", FieldValue::Json(json!(source_paths())));
    fields
}
fn base_rows() -> Vec<Param> {
    vec![
        Param::new(
            "mode",
            "Mode",
            ParamKind::choice(vec![("32".into(), "32 Bit".into()), ("16".into(), "16 Bit".into()), ("8".into(), "8 Bit".into())], Some("32".into())),
        ),
        Param::new(
            "method",
            "Method",
            ParamKind::choice(
                vec![("localAdaptation".into(), "Local Adaptation".into()), ("exposureGamma".into(), "Exposure and Gamma".into())],
                Some("localAdaptation".into()),
            ),
        ),
        Param::new("removeGhosts", "Remove Ghosts", ParamKind::bool(false)),
    ]
}
fn open(app: &mut PhotocraftApp) -> craft::ui::dialog::DialogId {
    hdr::open(app, base_rows(), source_fields(), Value::Null, Label::from("Merge to HDR Pro"))
}
fn values(app: &PhotocraftApp, id: craft::ui::dialog::DialogId) -> &DialogFields {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields()
}
fn set(app: &mut PhotocraftApp, id: craft::ui::dialog::DialogId, key: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
    super::testing::show(app);
    super::testing::show(app);
    wait_preview(app, id);
}
fn wait_preview(app: &mut PhotocraftApp, id: craft::ui::dialog::DialogId) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while values(app, id).text("mode") == Some("32")
        && values(app, id).bool("__previewReady") != Some(true)
        && values(app, id).text("__previewError").is_none_or(str::is_empty)
    {
        assert!(std::time::Instant::now() < until, "the tiny authored preview must finish");
        std::thread::yield_now();
        super::testing::show(app);
    }
}
fn set_h(h: &mut Harness<'static, Box<PhotocraftApp>>, id: craft::ui::dialog::DialogId, key: &str, value: Value) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
    h.run_steps(3);
    wait_h_preview(h, id);
}
fn wait_h_preview(h: &mut Harness<'static, Box<PhotocraftApp>>, id: craft::ui::dialog::DialogId) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while values(h.state(), id).text("mode") == Some("32")
        && values(h.state(), id).bool("__previewReady") != Some(true)
        && values(h.state(), id).text("__previewError").is_none_or(str::is_empty)
    {
        assert!(std::time::Instant::now() < until, "the tiny authored preview must finish");
        std::thread::yield_now();
        h.run_steps(1);
    }
}
fn document_pixels(doc: &photocraft_doc::Document) -> Vec<[f32; 4]> {
    let surface = doc.layers.first().unwrap().surface().unwrap();
    (0..doc.size.height as i32).flat_map(|y| (0..doc.size.width as i32).map(move |x| surface.rgba(x, y))).collect()
}
fn pixels(session: &photocraft_engine::Session) -> Vec<[f32; 4]> {
    document_pixels(&session.active().unwrap().doc)
}
fn harness(session: photocraft_engine::Session) -> Harness<'static, Box<PhotocraftApp>> {
    Harness::builder().with_size(egui::vec2(1440.0, 1000.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), session, Default::default())
    })
}
#[test]
fn white_point_brightens_only_the_preview_and_the_histogram_is_of_the_merged_radiance() {
    for depth in [8, 16, 32] {
        let session = ramp_sources(depth, 8, 6);
        let preview = photocraft_engine::photo_cmds::hdr_white_point_preview(&session, &input()).unwrap();
        assert_eq!(session.documents().len(), 2);
        assert_eq!(preview.histogram.iter().sum::<u64>(), 48);
        let right = hdr::display_pixels(&preview.pixels, preview.white, 1.0);
        let left = hdr::display_pixels(&preview.pixels, preview.white, 0.25);
        assert!(left.iter().zip(&right).all(|(a, b)| a >= b));
        assert!(left.iter().zip(&right).any(|(a, b)| a > b));
        let mut a = ramp_sources(depth, 8, 6);
        let mut b = ramp_sources(depth, 8, 6);
        let mut view = fields();
        view.set(WHITE_POINT, 1.0);
        let right_command = super::filter_dialog::command_params(COMMAND, &view);
        view.set(WHITE_POINT, 0.25);
        let left_command = super::filter_dialog::command_params(COMMAND, &view);
        assert_eq!(right_command, left_command, "the view scale never enters the command");
        assert!(left_command.get(WHITE_POINT).is_none());
        a.execute(COMMAND, right_command).unwrap();
        b.execute(COMMAND, left_command).unwrap();
        assert_eq!(pixels(&a), pixels(&b));
        assert_eq!(pixels(&a), preview.pixels);
        assert_eq!(a.active().unwrap().doc.depth, photocraft_color::SampleType::F32);
        let linear = craft::cms::builtin::Builtin::LinearSrgb.profile().to_bytes();
        assert_eq!(a.active().unwrap().doc.icc_profile.as_ref().unwrap().as_slice(), linear.as_slice());
    }
}
#[test]
fn preview_storage_is_bounded_while_the_histogram_counts_the_full_image() {
    let session = ramp_sources(16, 513, 2);
    let preview = photocraft_engine::photo_cmds::hdr_white_point_preview(&session, &input()).unwrap();
    assert!(preview.width <= 512 && preview.height <= 512);
    assert_eq!(preview.pixels.len(), preview.width * preview.height);
    assert_eq!(preview.histogram.iter().sum::<u64>(), 513 * 2);
    assert!(preview.pixels.len() < 513 * 2);
}
#[test]
fn optional_toning_preparation_preserves_values_above_white_and_the_linear_profile() {
    let mut plain = high_range_sources();
    let mut toning = high_range_sources();
    let mut params = input();
    params["exposures"] = json!([-4, 0]);
    plain.execute(COMMAND, params.clone()).unwrap();
    params[TONING] = json!(true);
    toning.execute(COMMAND, params).unwrap();
    let expected = pixels(&plain);
    assert!(expected.iter().any(|pixel| pixel.iter().take(3).any(|value| *value > 1.0)), "the fixture actually carries HDR values");
    assert_eq!(pixels(&toning), expected, "Smart Object then Flatten does not bake the display white point or clip HDR values");
    assert_eq!(toning.active().unwrap().doc.depth, photocraft_color::SampleType::F32);
    assert_eq!(toning.active().unwrap().doc.icc_profile, plain.active().unwrap().doc.icc_profile);
    assert_eq!(toning.active().unwrap().history.past_len(), 2);
}
#[test]
fn the_32bit_form_disables_method_preset_and_white_point_until_toning_is_off() {
    let mut h = harness(sources());
    let id = open(h.state_mut());
    h.run_steps(3);
    assert!(h.get_by_label("Method").accesskit_node().is_disabled());
    assert!(h.get_by_label("Preset").accesskit_node().is_disabled());
    assert!(white_disabled(&h));
    assert!(h.query_by_label("Tone in RAW Develop").is_some());
    set_h(&mut h, id, TONING, json!(false));
    h.run_steps(3);
    assert!(!white_disabled(&h));
    assert!(h.query_by_label("OK").is_some());
    set_h(&mut h, id, "mode", json!("16"));
    h.run_steps(3);
    assert!(!h.get_by_label("Method").accesskit_node().is_disabled());
    assert!(h.query_by_label("White Point Preview").is_none());
}
#[test]
fn toning_off_keeps_the_background_and_only_mode_and_toning_are_remembered() {
    let mut app = PhotocraftApp::new(sources(), Default::default());
    let id = open(&mut app);
    super::testing::show(&mut app);
    set(&mut app, id, TONING, json!(false));
    set(&mut app, id, "mode", json!("16"));
    set(&mut app, id, "method", json!("exposureGamma"));
    set(&mut app, id, "removeGhosts", json!(true));
    set(&mut app, id, "mode", json!("32"));
    set(&mut app, id, WHITE_POINT, json!(0.25));
    super::testing::confirm(&mut app, id).unwrap();
    assert!(app.raw.is_none());
    assert_eq!(app.session.active().unwrap().doc.layers.len(), 1);
    assert_eq!(app.session.active().unwrap().doc.layers[0].name, "Background");
    let again = open(&mut app);
    super::testing::show(&mut app);
    let fields = values(&app, again);
    assert_eq!(fields.text("mode"), Some("32"));
    assert_eq!(fields.bool(TONING), Some(false));
    assert_eq!(fields.text("method"), Some("localAdaptation"));
    assert_eq!(fields.bool("removeGhosts"), Some(false));
    assert_eq!(fields.number(WHITE_POINT), Some(1.0));
}
#[test]
fn eight_and_sixteen_bit_depths_and_the_hidden_toning_choice_survive_the_next_run() {
    for (mode, depth) in [("16", photocraft_color::SampleType::U16), ("8", photocraft_color::SampleType::U8)] {
        let mut app = PhotocraftApp::new(sources(), Default::default());
        let id = open(&mut app);
        super::testing::show(&mut app);
        set(&mut app, id, TONING, json!(false));
        set(&mut app, id, "mode", json!(mode));
        set(&mut app, id, "method", json!("exposureGamma"));
        set(&mut app, id, "removeGhosts", json!(true));
        super::testing::confirm(&mut app, id).unwrap();
        assert_eq!(app.session.active().unwrap().doc.depth, depth);
        assert!(app.raw.is_none());
        let again = open(&mut app);
        super::testing::show(&mut app);
        let fields = values(&app, again);
        assert_eq!(fields.text("mode"), Some(mode));
        assert_eq!(fields.bool(TONING), Some(false));
        assert_eq!(fields.text("method"), Some("localAdaptation"));
        assert_eq!(fields.bool("removeGhosts"), Some(false));
    }
}
#[test]
fn raw_develop_handoff_and_cancel_leave_the_32bit_result_intact() {
    let mut app = PhotocraftApp::new(sources(), Default::default());
    let id = open(&mut app);
    super::testing::show(&mut app);
    super::testing::confirm(&mut app, id).unwrap();
    assert!(app.raw.is_some(), "the existing RAW Develop opens on the merged result");
    let before = pixels(&app.session);
    let count = app.session.documents().len();
    let steps = app.session.active().unwrap().history.past_len();
    assert_eq!(steps, 2, "Smart Object conversion then Flatten Image");
    let ctx = app.ctx().clone();
    super::camera_raw_ui::menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui":{"set":{"exposure":1.0}}})).unwrap().unwrap();
    assert_eq!(pixels(&app.session), before, "RAW preview edits are not committed pixels");
    let repeat = json!({"toneInRaw":true,"documentId":app.session.active().unwrap().doc.id.0});
    assert!(hdr::handoff(&mut app, &ctx, &repeat).is_err(), "an existing editor is not replaced");
    assert!(app.raw.is_some());
    super::camera_raw_ui::menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui":{"cancel":true}})).unwrap().unwrap();
    assert!(app.raw.is_none());
    assert_eq!(app.session.documents().len(), count);
    assert_eq!(pixels(&app.session), before);
    assert_eq!(app.session.active().unwrap().history.past_len(), steps);
    app.run("edit.undo", json!({})).unwrap();
    assert!(matches!(app.session.active().unwrap().doc.layers[0].content, photocraft_doc::LayerContent::Smart(_)));
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(pixels(&app.session), before);
}
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn confirming_hdr_drains_the_preview_before_starting_the_final_command() {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::sync_channel,
    };
    use std::time::{Duration, Instant};

    static PREVIEW_EXITED: AtomicBool = AtomicBool::new(false);
    static MERGE_STARTED: AtomicBool = AtomicBool::new(false);
    struct PreviewResources;
    impl Drop for PreviewResources {
        fn drop(&mut self) {
            PREVIEW_EXITED.store(true, Ordering::Release);
        }
    }
    fn verify_final_start(command: &str, _: &Value) -> photocraft_engine::Result<()> {
        if command == COMMAND {
            assert!(PREVIEW_EXITED.load(Ordering::Acquire), "the final merge must not start before preview resources are dropped");
            MERGE_STARTED.store(true, Ordering::Release);
        }
        Ok(())
    }

    let mut app = PhotocraftApp::new(sources(), Default::default());
    let id = open(&mut app);
    let ctx = app.ctx().clone();
    let (started, observed) = sync_channel(1);
    let preview = hdr::start_test_preview(&ctx, id, move |job| {
        let _resources = PreviewResources;
        started.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !job.cancelled() {
            assert!(Instant::now() < deadline, "the confirmation must cancel its preview");
            std::thread::yield_now();
        }
        Err("test preview canceled".into())
    });
    assert!(preview.is_ok(), "could not start the held HDR preview: {preview:?}");
    observed.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(!PREVIEW_EXITED.load(Ordering::Acquire), "the preview is live at confirmation");
    app.session.authorize = Some(verify_final_start);

    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert!(MERGE_STARTED.load(Ordering::Acquire), "confirmation still runs the merge synchronously");
    assert_eq!(app.session.documents().len(), 3, "confirmation produces the merged document");
    assert!(app.raw.is_some(), "confirmation still hands off to RAW Develop");
}

#[test]
fn a_failed_handoff_does_not_tone_another_document_or_discard_the_result() {
    let mut app = PhotocraftApp::new(sources(), Default::default());
    let mut params = input();
    params[TONING] = json!(true);
    let reply = app.run(COMMAND, params).unwrap();
    let before = pixels(&app.session);
    let merged = app.session.active().unwrap().doc.id;
    app.run("file.new", json!({"width":3,"height":2})).unwrap();
    let count = app.session.documents().len();
    let ctx = app.ctx().clone();
    assert!(hdr::handoff(&mut app, &ctx, &reply).is_err());
    assert!(app.raw.is_none());
    assert_eq!(app.session.documents().len(), count);
    let result = app.session.documents().iter().find(|state| state.doc.id == merged).unwrap();
    assert_eq!(document_pixels(&result.doc), before);
    assert_eq!(result.history.past_len(), 2);
}
#[test]
fn alt_reset_restores_default_toning_even_when_the_opening_memory_was_off() {
    let mut h = harness(sources());
    let first = open(h.state_mut());
    h.run_steps(3);
    set_h(&mut h, first, TONING, json!(false));
    super::testing::confirm(h.state_mut(), first).unwrap();
    h.run_steps(3);
    let id = open(h.state_mut());
    h.run_steps(3);
    assert_eq!(values(h.state(), id).bool(TONING), Some(false));
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::ALT));
    h.run_steps(2);
    let at = h.get_by_label("Reset").rect().center();
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::ALT });
        h.run_steps(1);
    }
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run_steps(3);
    assert_eq!(values(h.state(), id).bool(TONING), Some(true));
    assert_eq!(values(h.state(), id).number(WHITE_POINT), Some(1.0));
    set_h(&mut h, id, TONING, json!(false));
    h.run_steps(3);
    assert!(!white_disabled(&h), "reset restores cache-derived availability too");
}
#[test]
fn ordinary_depth_opens_do_not_merge_and_a_32bit_proxy_is_cached_across_slider_changes() {
    let mut app = PhotocraftApp::new(sources(), Default::default());
    let mut fields = fields();
    fields.set("mode", "16");
    let id = hdr::open(&mut app, base_rows(), fields, Value::Null, Label::from("Merge to HDR Pro"));
    for _ in 0..3 {
        super::testing::show(&mut app);
    }
    assert_eq!(values(&app, id).int("__previewAttempts"), None);
    set(&mut app, id, "mode", json!("32"));
    assert_eq!(values(&app, id).int("__previewAttempts"), Some(1));
    set(&mut app, id, TONING, json!(false));
    set(&mut app, id, WHITE_POINT, json!(0.25));
    for _ in 0..3 {
        super::testing::show(&mut app);
    }
    assert_eq!(values(&app, id).int("__previewAttempts"), Some(1));
    assert_eq!(app.session.documents().len(), 2);
}
#[test]
fn preview_failure_is_reported_without_changing_documents_or_retrying_each_frame() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let id = hdr::open(&mut app, base_rows(), fields(), Value::Null, Label::from("Merge to HDR Pro"));
    for _ in 0..3 {
        super::testing::show(&mut app);
    }
    wait_preview(&mut app, id);
    let fields = values(&app, id);
    assert_eq!(fields.bool("__previewReady"), Some(false));
    assert!(!fields.text("__previewError").unwrap().is_empty());
    assert_eq!(fields.int("__previewAttempts"), Some(1));
    assert!(app.session.documents().is_empty());
    super::testing::cancel(&mut app, id).unwrap();
}
#[test]
fn white_point_preview_has_an_image_role_and_announces_each_result_once() {
    use craft::ui::runtime::frame::take_output;
    use egui::accesskit::Role;

    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let ready_text = "White point preview ready.";
    let failed_text = "HDR preview could not be prepared. Check the source files and reopen the dialog.";
    for (ready, session) in [(true, sources()), (false, photocraft_engine::Session::new())] {
        let mut h = harness(session);
        let id = hdr::open(h.state_mut(), base_rows(), fields(), Value::Null, Label::from("Merge to HDR Pro"));
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let mut statuses = Vec::new();
        let mut step = |h: &mut Harness<'static, Box<PhotocraftApp>>| {
            h.run_steps(1);
            statuses.extend(take_output(&h.ctx).announcements.into_iter().filter(|text| text == ready_text || text == failed_text));
        };
        while values(h.state(), id).bool("__previewReady") != Some(true) && values(h.state(), id).text("__previewError").is_none_or(str::is_empty) {
            assert!(std::time::Instant::now() < until, "the tiny preview must finish");
            std::thread::yield_now();
            step(&mut h);
        }
        for _ in 0..4 {
            step(&mut h);
        }
        let image = h.query_by_role_and_label(Role::Image, "Set White Point Preview:");
        if ready {
            let image = image.expect("the painted preview and histogram have a named image role");
            assert!(image.rect().width() > 0.0 && image.rect().height() > 0.0);
        } else {
            assert!(image.is_none(), "the failure text is not an image");
        }
        assert_eq!(statuses, [if ready { ready_text } else { failed_text }], "only the terminal change is announced");
    }
}

#[test]
fn preview_preparation_honors_the_existing_automation_read_policy() {
    static CHECKS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    fn deny_preview(_: &str, _: &Value) -> photocraft_engine::Result<()> {
        CHECKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Err(photocraft_engine::EngineError::Other("preview policy denied".into()))
    }
    CHECKS.store(0, std::sync::atomic::Ordering::Relaxed);
    let policy: crate::services::AutomationAuthorizeFn = deny_preview;
    let services = crate::Services { automation_authorize: Some(policy), ..Default::default() };
    let mut app = PhotocraftApp::new(sources(), services);
    app.automation_input = true;
    // This fixture opens directly, outside app.run, which normally installs the live gate.
    app.session.authorize = Some(policy);
    let id = open(&mut app);
    super::testing::show(&mut app);
    assert_eq!(CHECKS.load(std::sync::atomic::Ordering::Relaxed), 1, "the first preview attempt consults the live gate");
    assert_eq!(values(&app, id).int("__previewAttempts"), Some(1));
    for _ in 0..2 {
        super::testing::show(&mut app);
    }
    assert_eq!(CHECKS.load(std::sync::atomic::Ordering::Relaxed), 1);
    assert_eq!(values(&app, id).bool("__previewReady"), Some(false));
    assert_eq!(values(&app, id).int("__previewAttempts"), Some(1));
    assert_eq!(values(&app, id).text("__previewError"), Some("preview policy denied"));
    assert_eq!(app.session.documents().len(), 2);
}
#[test]
fn cancelling_the_settings_dialog_creates_no_result_or_raw_editor() {
    let mut app = PhotocraftApp::new(sources(), Default::default());
    let id = open(&mut app);
    super::testing::show(&mut app);
    super::testing::cancel(&mut app, id).unwrap();
    assert_eq!(app.session.documents().len(), 2);
    assert!(app.raw.is_none());
}
fn white_disabled(h: &Harness<'_, Box<PhotocraftApp>>) -> bool {
    let controls: Vec<_> = h
        .query_all_by_label("White Point Preview")
        .filter(|node| matches!(node.accesskit_node().role(), egui::accesskit::Role::Slider | egui::accesskit::Role::SpinButton))
        .collect();
    assert_eq!(controls.len(), 2, "the slider and its numeric field both expose their state");
    let disabled = controls[0].accesskit_node().is_disabled();
    assert!(controls.iter().all(|node| node.accesskit_node().is_disabled() == disabled), "the slider and numeric field agree");
    disabled
}
fn snapshot(h: &mut Harness<'static, Box<PhotocraftApp>>, id: craft::ui::dialog::DialogId, name: &str) {
    if let Some(dir) = std::env::var_os("PHOTOCRAFT_HDR_SNAPSHOTS") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fields = values(h.state(), id);
        let access = json!({"mode":fields.text("mode"),"toning":fields.bool(TONING),"whitePoint":fields.number(WHITE_POINT),
            "methodDisabled":h.get_by_label("Method").accesskit_node().is_disabled(),
            "presetDisabled":h.get_by_label("Preset").accesskit_node().is_disabled(),
            "whitePointDisabled":white_disabled(h)});
        std::fs::write(dir.join(format!("{name}.json")), serde_json::to_vec_pretty(&access).unwrap()).unwrap();
        h.render().unwrap().save(dir.join(format!("{name}.png"))).unwrap();
    }
}
#[test]
fn the_existing_source_to_settings_route_renders_the_32bit_controls_and_commits_unchanged_radiance() {
    let mut h = harness(photocraft_engine::Session::new());
    let paths = source_paths();
    let id = crate::view_cmds::dialogs::open_merge_hdr_settings(h.state_mut(), &paths, false, Some(&[0.0, 2.0])).unwrap();
    h.run_steps(4);
    set_h(&mut h, id, "mode", json!("32"));
    assert!(h.query_by_label("Tone in RAW Develop").is_some());
    snapshot(&mut h, id, "hdr32-toning-on");
    set_h(&mut h, id, TONING, json!(false));
    h.run_steps(3);
    snapshot(&mut h, id, "hdr32-white-point-right");
    set_h(&mut h, id, WHITE_POINT, json!(0.25));
    h.run_steps(3);
    snapshot(&mut h, id, "hdr32-white-point-left");
    h.get_by_label("OK").click();
    h.run_steps(4);
    assert_eq!(h.state().session.active().unwrap().doc.depth, photocraft_color::SampleType::F32);
    assert!(h.state().raw.is_none());
    assert_eq!(h.state().session.active().unwrap().doc.layers[0].name, "Background");
}

#[test]
fn the_linear_white_point_proxy_is_srgb_encoded_before_byte_quantization() {
    let samples = [[0.0, 0.18, 0.5, 0.25], [0.003_130_8, 1.0, 4.0, 0.75]];
    assert_eq!(hdr::display_pixels(&samples, 1.0, 1.0), vec![0, 118, 188, 255, 10, 255, 255, 255]);
    assert_eq!(samples[0], [0.0, 0.18, 0.5, 0.25], "encoding changes only display bytes");
    assert_eq!(hdr::display_pixels(&[[0.09, 0.25, 0.5, 1.0]], 1.0, 0.5), vec![118, 188, 255, 255]);
}

#[test]
fn a_completed_preview_rechecks_authorization_before_it_becomes_visible() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static CHECKS: AtomicUsize = AtomicUsize::new(0);
    fn deny_completed(_: &str, _: &Value) -> photocraft_engine::Result<()> {
        CHECKS.fetch_add(1, Ordering::Relaxed);
        Err(photocraft_engine::EngineError::Other("preview permission changed".into()))
    }
    CHECKS.store(0, Ordering::Relaxed);
    let mut app = PhotocraftApp::new(sources(), Default::default());
    app.automation_input = true;
    let id = open(&mut app);
    // Polling precedes starting: this first pump captures an unrestricted source snapshot but cannot publish it.
    hdr::feed(&mut app);
    assert_eq!(values(&app, id).int("__previewAttempts"), Some(1));
    assert_eq!(values(&app, id).bool("__previewReady"), Some(false));
    app.session.authorize = Some(deny_completed);
    wait_preview(&mut app, id);
    assert_eq!(values(&app, id).bool("__previewReady"), Some(false));
    assert_eq!(values(&app, id).text("__previewError"), Some("preview permission changed"));
    assert_eq!(CHECKS.load(Ordering::Relaxed), 1, "only completion sees the newly installed live gate");
    assert_eq!(app.session.documents().len(), 2);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn rapid_mode_switches_discard_canceled_work_and_clear_readiness_for_a_new_generation() {
    use egui::accesskit::Role;
    use std::sync::mpsc::{Receiver, TryRecvError};

    fn pick(h: &mut Harness<'static, Box<PhotocraftApp>>, id: craft::ui::dialog::DialogId, key: egui::Key, option: &str, depth: &str) {
        // The closed Select commits an arrow-key pick; no popup or programmatic field update is involved.
        assert!(h.query_by_role_and_label(Role::ListBox, "Mode").is_none());
        h.get_by_role_and_label(Role::ComboBox, "Mode").focus();
        h.run_steps(3);
        assert!(h.get_by_role_and_label(Role::ComboBox, "Mode").is_focused());
        h.key_press(key);
        h.run_steps(3);
        assert!(h.get_by_role_and_label(Role::ComboBox, "Mode").is_focused());
        assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Mode").accesskit_node().value().as_deref(), Some(option));
        assert_eq!(values(h.state(), id).text("mode"), Some(depth));
        assert!(h.query_by_role_and_label(Role::ListBox, "Mode").is_none());
    }
    fn started(h: &mut Harness<'static, Box<PhotocraftApp>>, receiver: &Receiver<photocraft_engine::jobs::JobCtx>) -> photocraft_engine::jobs::JobCtx {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            match receiver.try_recv() {
                Ok(job) => return job,
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => panic!("the expected preparation did not start"),
            }
            assert!(std::time::Instant::now() < until, "the next generation must acquire the single worker slot");
            std::thread::yield_now();
            h.run_steps(1);
        }
    }
    let mut h = harness(sources());
    let (release_first, first) = hdr::hold_next_preview(&h.ctx);
    let id = open(h.state_mut());
    h.run_steps(3);
    let first_job = started(&mut h, &first);
    assert_eq!(values(h.state(), id).bool("__previewReady"), Some(false));
    assert_eq!(values(h.state(), id).int("__previewAttempts"), Some(1));
    pick(&mut h, id, egui::Key::ArrowDown, "16 Bit", "16");
    assert!(first_job.cancelled(), "leaving32-bit cancels its owned preparation");
    pick(&mut h, id, egui::Key::ArrowUp, "32 Bit", "32");
    assert_eq!(values(h.state(), id).bool("__previewReady"), Some(false));
    assert_eq!(values(h.state(), id).int("__previewAttempts"), Some(1), "the canceled computation still occupies the slot");
    let (release_second, second) = hdr::hold_next_preview(&h.ctx);
    release_first.send(()).unwrap();
    let second_job = started(&mut h, &second);
    assert!(!second_job.cancelled());
    assert_eq!(values(h.state(), id).bool("__previewReady"), Some(false), "the canceled result cannot become Ready, even with identical visible parameters");
    assert_eq!(values(h.state(), id).int("__previewAttempts"), Some(2));
    release_second.send(()).unwrap();
    wait_h_preview(&mut h, id);
    assert_eq!(values(h.state(), id).bool("__previewReady"), Some(true));

    // A previously ready cache must also clear while changed source settings prepare their next generation.
    pick(&mut h, id, egui::Key::ArrowDown, "16 Bit", "16");
    h.get_by_role_and_label(Role::CheckBox, "Remove Ghosts").focus();
    h.run_steps(3);
    assert!(h.get_by_role_and_label(Role::CheckBox, "Remove Ghosts").is_focused());
    h.key_press(egui::Key::Space);
    h.run_steps(3);
    assert_eq!(h.get_by_role_and_label(Role::CheckBox, "Remove Ghosts").accesskit_node().toggled(), Some(egui::accesskit::Toggled::True));
    assert_eq!(values(h.state(), id).bool("removeGhosts"), Some(true));
    let (release_third, third) = hdr::hold_next_preview(&h.ctx);
    pick(&mut h, id, egui::Key::ArrowUp, "32 Bit", "32");
    let third_job = started(&mut h, &third);
    assert!(!third_job.cancelled());
    assert_eq!(values(h.state(), id).bool("__previewReady"), Some(false));
    assert_eq!(values(h.state(), id).int("__previewAttempts"), Some(3));
    release_third.send(()).unwrap();
    wait_h_preview(&mut h, id);
    assert_eq!(values(h.state(), id).bool("__previewReady"), Some(true));
    assert_eq!(h.state().session.documents().len(), 2, "preview generations never create output documents");
}
