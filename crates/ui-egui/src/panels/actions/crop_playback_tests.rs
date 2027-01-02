use craft::behavior::geometry::CropBox;
use craft::behavior::kurbo::Rect;
use craft::draw::ui::crop::{CropLength, CropRatio, ResolutionUnit};
use craft::ui::runtime::env::UnitKind;
use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::actions::play;
use crate::crop_ui;
use crate::state::Tool;

fn new_doc_app(w: u32, h: u32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": w, "height": h, "background": "white"})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Move;
    app
}

fn add_action(app: &mut PhotocraftApp, name: &str, steps: Vec<(&str, Value)>, dialogs: &[usize]) {
    let mut action = Action::new(name, steps.into_iter().map(|(c, p)| ActionStep::from((c.to_string(), p))).collect());
    for &i in dialogs {
        action.dialogs.insert(i);
    }
    app.session.actions_mut().list.push(action).unwrap();
}

/// Commits the paused crop, then runs the next pass's drain, which resumes the rest of the action.
fn commit(app: &mut PhotocraftApp) -> bool {
    let committed = crop_ui::apply(app);
    crop_ui::drain_action_resume(app);
    committed
}

fn doc_size(app: &PhotocraftApp) -> (u32, u32) {
    let s = app.session.active().unwrap().doc.size;
    (s.width, s.height)
}

fn layer_names(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().doc.walk().into_iter().map(|(_, _, l)| l.name.clone()).collect()
}

#[test]
fn crop_step_with_dialog_toggle_pauses_and_resumes_after_aspect_ratio_adjustment() {
    let mut app = new_doc_app(200, 100);
    add_action(
        &mut app,
        "CropAndAdd",
        vec![
            ("image.crop", json!({"x": 10, "y": 10, "width": 160, "height": 80, "deleteCroppedPixels": false})),
            ("layer.new.layer", json!({"name": "AfterCrop"})),
        ],
        &[0],
    );

    let v = play(&mut app, &json!({"action": "CropAndAdd"})).unwrap();
    assert_eq!((v["ran"].as_u64(), v["paused"]["step"].as_u64()), (Some(0), Some(0)), "{v}");
    assert_eq!(v["paused"]["dialog"], crop_ui::ACTION_CROP, "{v}");
    assert_eq!(app.ui.tool, Tool::Crop);
    assert!(crop_ui::pending(&app));
    assert!(!app.ui.tool_options.crop.delete_pixels);
    assert_eq!(doc_size(&app), (200, 100), "document is not cropped while paused");
    assert!(!layer_names(&app).contains(&"AfterCrop".to_string()), "remaining steps wait for commit");

    // Run a real canvas frame so CropTool binds the document and adopts the recorded frame.
    crate::canvas::testing::frame(&mut app);
    let shown = crop_ui::frame(&app).expect("recorded crop frame is shown");
    assert_eq!(shown.rect, Rect::new(10.0, 10.0, 170.0, 90.0));
    assert_eq!(shown.angle, 0.0);

    // User picks a 1:1 aspect ratio in the Crop options bar and refits the frame before committing.
    let before = app.ui.tool_options.crop.clone();
    app.ui.tool_options.crop.ratio = CropRatio::sides(1.0, 1.0);
    crop_ui::refit(&mut app, &before, false);
    let adjusted = crop_ui::frame(&app).expect("refitted crop frame");
    // A ratio keeps the recorded frame's width and centre as far as the 200 × 100 canvas allows.
    let square = Rect::new(40.0, 0.0, 140.0, 100.0);
    let off = [adjusted.rect.x0 - square.x0, adjusted.rect.y0 - square.y0, adjusted.rect.x1 - square.x1, adjusted.rect.y1 - square.y1];
    assert!(off.iter().all(|d| d.abs() < 1e-3), "1:1 square ratio: {adjusted:?}");

    assert!(commit(&mut app));
    assert_eq!(doc_size(&app), (100, 100), "commit applies the user-adjusted aspect ratio");
    assert!(layer_names(&app).contains(&"AfterCrop".to_string()), "commit resumes remaining steps");
    assert!(app.paused_playbacks.paused.is_empty());
    assert!(app.paused_playbacks.crop.is_none());
    assert!(app.ui.status.starts_with("Played"), "{}", app.ui.status);
}

#[test]
fn crop_step_with_dialog_toggle_cancel_stops_action_without_cropping() {
    let mut app = new_doc_app(200, 100);
    add_action(
        &mut app,
        "CropCancel",
        vec![("image.crop", json!({"x": 20, "y": 10, "width": 100, "height": 60})), ("layer.new.layer", json!({"name": "AfterCrop"}))],
        &[0],
    );

    let v = play(&mut app, &json!({"action": "CropCancel"})).unwrap();
    assert_eq!(v["paused"]["dialog"], crop_ui::ACTION_CROP, "{v}");
    crate::canvas::testing::frame(&mut app);
    crop_ui::discard(&mut app);

    assert_eq!(doc_size(&app), (200, 100), "cancel leaves document size unchanged");
    assert!(!layer_names(&app).contains(&"AfterCrop".to_string()), "cancel stops remaining steps");
    assert!(app.paused_playbacks.paused.is_empty());
    assert!(app.paused_playbacks.crop.is_none());
    assert_eq!(app.ui.status, "Action playback stopped");
}

#[test]
fn crop_step_without_dialog_toggle_or_automated_runs_immediately() {
    let mut app = new_doc_app(200, 100);
    add_action(
        &mut app,
        "AutoCrop",
        vec![("image.crop", json!({"x": 10, "y": 10, "width": 160, "height": 80})), ("layer.new.layer", json!({"name": "AfterCrop"}))],
        &[],
    );

    let v = play(&mut app, &json!({"action": "AutoCrop"})).unwrap();
    assert_eq!(v["ran"], 2, "{v}");
    assert!(v.get("paused").is_none(), "{v}");
    assert_eq!(doc_size(&app), (160, 80));
    assert!(layer_names(&app).contains(&"AfterCrop".to_string()));
    assert_eq!(app.ui.tool, Tool::Move);

    // Programmatic/automation playback ignores the dialog toggle and executes headlessly.
    let mut headless = new_doc_app(200, 100);
    add_action(
        &mut headless,
        "AutoCrop",
        vec![("image.crop", json!({"x": 10, "y": 10, "width": 160, "height": 80})), ("layer.new.layer", json!({"name": "AfterCrop"}))],
        &[0],
    );
    headless.automation_input = true;
    let v = play(&mut headless, &json!({"action": "AutoCrop"})).unwrap();
    assert_eq!(v["ran"], 2, "{v}");
    assert!(v.get("paused").is_none(), "{v}");
    assert_eq!(doc_size(&headless), (160, 80));
    assert!(layer_names(&headless).contains(&"AfterCrop".to_string()));
}

#[test]
fn crop_step_with_dialog_toggle_loads_target_size_and_allows_override() {
    let mut app = new_doc_app(200, 100);
    add_action(
        &mut app,
        "SizedCrop",
        vec![
            ("image.crop", json!({"x": 0, "y": 0, "width": 200, "height": 100, "targetWidth": 100, "targetHeight": 50, "resolution": 150})),
            ("layer.new.layer", json!({"name": "AfterSized"})),
        ],
        &[0],
    );

    let v = play(&mut app, &json!({"action": "SizedCrop"})).unwrap();
    assert_eq!(v["paused"]["dialog"], crop_ui::ACTION_CROP, "{v}");
    assert_eq!(app.ui.tool_options.crop.ratio, CropRatio::Size);
    assert_eq!(app.ui.tool_options.crop.size.width, Some(CropLength::new(100.0, UnitKind::Pixels)));
    assert_eq!(app.ui.tool_options.crop.size.height, Some(CropLength::new(50.0, UnitKind::Pixels)));
    assert_eq!(app.ui.tool_options.crop.size.resolution, "150");

    // User changes target crop size & resolution before committing.
    app.ui.tool_options.crop.size.width = Some(CropLength::new(60.0, UnitKind::Pixels));
    app.ui.tool_options.crop.size.height = Some(CropLength::new(60.0, UnitKind::Pixels));
    app.ui.tool_options.crop.size.resolution = "300".into();
    app.ui.tool_options.crop.size.resolution_unit = ResolutionUnit::PixelsPerInch;
    assert!(commit(&mut app));

    assert_eq!(doc_size(&app), (60, 60));
    assert!((app.session.active().unwrap().doc.resolution_dpi - 300.0).abs() < 1e-3);
    assert!(layer_names(&app).contains(&"AfterSized".to_string()));
}

#[test]
fn crop_step_with_dialog_toggle_fails_when_crop_already_open() {
    let mut app = new_doc_app(200, 100);
    app.ui.tool = Tool::Crop;
    crate::canvas::testing::frame(&mut app);
    let hand_frame = CropBox::new(Rect::new(5.0, 5.0, 55.0, 45.0), 0.0);
    app.canvas_tools.crop.tool.crop_to(hand_frame);
    assert!(crop_ui::pending(&app));

    add_action(&mut app, "CropStep", vec![("image.crop", json!({"x": 10, "y": 10, "width": 100, "height": 50}))], &[0]);
    let v = play(&mut app, &json!({"action": "CropStep"})).unwrap();
    assert_eq!(v["failed"]["error"], "Crop is already open", "{v}");
    assert_eq!(crop_ui::frame(&app), Some(hand_frame), "hand-opened crop frame stays intact");

    // Discard hand crop, start action crop, then verify a second action crop fails cleanly.
    crop_ui::discard(&mut app);
    let v = play(&mut app, &json!({"action": "CropStep"})).unwrap();
    assert_eq!(v["paused"]["dialog"], crop_ui::ACTION_CROP, "{v}");
    let v2 = play(&mut app, &json!({"action": "CropStep"})).unwrap();
    assert_eq!(v2["failed"]["error"], "Crop is already open for another action", "{v2}");
    assert!(app.paused_playbacks.crop.is_some());
}

#[test]
fn crop_step_with_dialog_toggle_aborts_if_active_document_changes() {
    let mut app = new_doc_app(200, 100);
    add_action(
        &mut app,
        "CropDocGuard",
        vec![("image.crop", json!({"x": 10, "y": 10, "width": 100, "height": 60})), ("layer.new.layer", json!({"name": "AfterCrop"}))],
        &[0],
    );

    let v = play(&mut app, &json!({"action": "CropDocGuard"})).unwrap();
    assert_eq!(v["paused"]["dialog"], crop_ui::ACTION_CROP, "{v}");
    crate::canvas::testing::frame(&mut app);

    // Switch to another document while paused.
    app.run("file.new", json!({"width": 80, "height": 80, "background": "white"})).unwrap();
    app.sync_views();
    crop_ui::each_pass(&mut app);

    for st in app.session.documents() {
        assert!(!st.doc.walk().iter().any(|(_, _, l)| l.name == "AfterCrop"), "remaining step must not run on another document");
    }
    assert!(app.paused_playbacks.paused.is_empty());
    assert!(app.paused_playbacks.crop.is_none());
    assert!(app.ui.status_error, "{}", app.ui.status);
    assert!(app.ui.status.contains("document"), "{}", app.ui.status);
}

#[test]
fn consecutive_dialog_toggled_crop_steps_pause_and_resume_in_order() {
    let mut app = new_doc_app(200, 120);
    add_action(
        &mut app,
        "TwoCrops",
        vec![
            ("image.crop", json!({"x": 10, "y": 10, "width": 160, "height": 100})),
            ("image.crop", json!({"x": 10, "y": 10, "width": 80, "height": 50})),
            ("layer.new.layer", json!({"name": "Finished"})),
        ],
        &[0, 1],
    );

    let v = play(&mut app, &json!({"action": "TwoCrops"})).unwrap();
    assert_eq!((v["paused"]["step"].as_u64(), v["paused"]["dialog"].as_str()), (Some(0), Some(crop_ui::ACTION_CROP)), "{v}");
    crate::canvas::testing::frame(&mut app);
    assert!(commit(&mut app));

    // Step 0 committed (160x100) and playback immediately paused at step 1 (80x50).
    assert_eq!(doc_size(&app), (160, 100));
    assert!(app.paused_playbacks.crop.is_some());
    assert!(!layer_names(&app).contains(&"Finished".to_string()));
    crate::canvas::testing::frame(&mut app);
    assert_eq!(crop_ui::frame(&app).map(|f| f.rect), Some(Rect::new(10.0, 10.0, 90.0, 60.0)));

    assert!(commit(&mut app));
    assert_eq!(doc_size(&app), (80, 50));
    assert!(layer_names(&app).contains(&"Finished".to_string()));
    assert!(app.paused_playbacks.paused.is_empty());
    assert!(app.paused_playbacks.crop.is_none());
}

#[test]
fn crop_step_with_dialog_toggle_empty_params_opens_on_selection_or_canvas() {
    let mut app = new_doc_app(200, 100);
    app.run("select.rect", json!({"x": 20, "y": 15, "width": 80, "height": 50})).unwrap();
    add_action(&mut app, "MenuCrop", vec![("image.crop", json!({})), ("layer.new.layer", json!({"name": "AfterMenuCrop"}))], &[0]);

    let v = play(&mut app, &json!({"action": "MenuCrop"})).unwrap();
    assert_eq!(v["paused"]["dialog"], crop_ui::ACTION_CROP, "{v}");
    assert_eq!(crop_ui::frame(&app).map(|f| f.rect), Some(Rect::new(20.0, 15.0, 100.0, 65.0)));

    crate::canvas::testing::frame(&mut app);
    assert!(commit(&mut app));
    assert_eq!(doc_size(&app), (80, 50));
    assert!(layer_names(&app).contains(&"AfterMenuCrop".to_string()));
}

fn deny_crop(id: &str, _p: &Value) -> photocraft_engine::Result<()> {
    if id == "image.crop" { Err(photocraft_engine::EngineError::Other("crop denied".into())) } else { Ok(()) }
}

#[test]
fn crop_step_with_dialog_toggle_keeps_crop_open_when_commit_is_denied() {
    let mut app = new_doc_app(200, 100);
    add_action(
        &mut app,
        "GuardedCrop",
        vec![("image.crop", json!({"x": 10, "y": 10, "width": 100, "height": 60})), ("layer.new.layer", json!({"name": "AfterGuarded"}))],
        &[0],
    );

    let v = play(&mut app, &json!({"action": "GuardedCrop"})).unwrap();
    assert_eq!(v["paused"]["dialog"], crop_ui::ACTION_CROP, "{v}");
    crate::canvas::testing::frame(&mut app);

    app.session.authorize = Some(deny_crop);
    assert!(!commit(&mut app), "denied crop commit is rejected");
    app.session.authorize = None;
    assert_eq!(doc_size(&app), (200, 100), "document stays uncropped after denial");
    assert!(app.ui.status_error && app.ui.status.contains("crop denied"), "{}", app.ui.status);
    assert!(app.paused_playbacks.crop.is_some(), "paused crop stays open for retry or cancel");
    assert!(!layer_names(&app).contains(&"AfterGuarded".to_string()));

    // Retrying once allowed commits and resumes cleanly.
    assert!(commit(&mut app));
    assert_eq!(doc_size(&app), (100, 60));
    assert!(layer_names(&app).contains(&"AfterGuarded".to_string()));
    assert!(app.paused_playbacks.paused.is_empty());
}

#[test]
fn escape_on_the_canvas_cancels_a_paused_crop_step() {
    let mut app = new_doc_app(200, 100);
    add_action(
        &mut app,
        "CropEsc",
        vec![("image.crop", json!({"x": 20, "y": 10, "width": 100, "height": 60})), ("layer.new.layer", json!({"name": "AfterCrop"}))],
        &[0],
    );

    let v = play(&mut app, &json!({"action": "CropEsc"})).unwrap();
    assert_eq!(v["paused"]["dialog"], crop_ui::ACTION_CROP, "{v}");
    // Frames of the region query and the canvas pass load the recorded frame once the tool has made its own.
    crate::canvas::testing::frame(&mut app);
    crate::canvas::testing::frame(&mut app);
    assert_eq!(crop_ui::frame(&app).map(|f| f.rect), Some(Rect::new(20.0, 10.0, 120.0, 70.0)));

    crate::canvas::testing::key(&mut app, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(app.paused_playbacks.crop.is_none(), "Esc ends the paused crop");
    assert!(app.paused_playbacks.paused.is_empty());
    assert_eq!(doc_size(&app), (200, 100));
    assert!(!layer_names(&app).contains(&"AfterCrop".to_string()));
    assert_eq!(app.ui.status, "Action playback stopped");
}

#[test]
fn crop_step_with_dialog_toggle_accepts_the_engines_angle_range() {
    let mut app = new_doc_app(200, 100);
    add_action(&mut app, "TurnedCrop", vec![("image.crop", json!({"x": 40, "y": 20, "width": 100, "height": 50, "angle": 450}))], &[0]);
    let v = play(&mut app, &json!({"action": "TurnedCrop"})).unwrap();
    assert_eq!(v["paused"]["dialog"], crop_ui::ACTION_CROP, "{v}");
    assert!((crop_ui::frame(&app).unwrap().angle - 90.0).abs() < 1e-9);
    crop_ui::discard(&mut app);

    add_action(&mut app, "TooTurned", vec![("image.crop", json!({"x": 40, "y": 20, "width": 100, "height": 50, "angle": 3601}))], &[0]);
    let v = play(&mut app, &json!({"action": "TooTurned"})).unwrap();
    assert!(v["failed"]["error"].as_str().is_some_and(|e| e.contains("3600")), "{v}");
}

#[test]
fn crop_step_with_dialog_toggle_keeps_the_recorded_resample_and_resolution() {
    let mut app = new_doc_app(200, 100);
    add_action(
        &mut app,
        "Recorded",
        vec![("image.crop", json!({"x": 0, "y": 0, "width": 200, "height": 100, "targetWidth": 50, "targetHeight": 25, "resample": "nearest"}))],
        &[0],
    );
    play(&mut app, &json!({"action": "Recorded"})).unwrap();
    assert_eq!(app.paused_playbacks.crop.and_then(|c| c.resample), Some("nearest"));
    crate::canvas::testing::frame(&mut app);
    assert!(commit(&mut app));
    assert_eq!(doc_size(&app), (50, 25));

    // A resolution with no target size still sets the document's resolution when the paused crop commits.
    let mut app = new_doc_app(200, 100);
    add_action(&mut app, "ResOnly", vec![("image.crop", json!({"x": 0, "y": 0, "width": 100, "height": 50, "resolution": 144}))], &[0]);
    play(&mut app, &json!({"action": "ResOnly"})).unwrap();
    crate::canvas::testing::frame(&mut app);
    assert!(commit(&mut app));
    assert_eq!(doc_size(&app), (100, 50));
    assert!((app.session.active().unwrap().doc.resolution_dpi - 144.0).abs() < 1e-3);

    let mut app = new_doc_app(200, 100);
    add_action(
        &mut app,
        "NoResample",
        vec![("image.crop", json!({"x": 0, "y": 0, "width": 200, "height": 100, "targetWidth": 50, "targetHeight": 25, "resample": "none"}))],
        &[0],
    );
    let v = play(&mut app, &json!({"action": "NoResample"})).unwrap();
    assert!(v["failed"]["error"].as_str().is_some_and(|e| e.contains("resampling")), "{v}");
}

#[test]
fn a_refused_crop_commit_after_the_gate_keeps_the_action_history_suspended() {
    let mut app = new_doc_app(200, 100);
    add_action(
        &mut app,
        "Refused",
        vec![
            ("layer.renameLayer", json!({"name": "Prefix"})),
            ("image.crop", json!({"x": 0, "y": 0, "width": 200, "height": 100, "targetWidth": 300000, "targetHeight": 300000})),
            ("layer.new.layer", json!({"name": "AfterRefused"})),
        ],
        &[1],
    );
    let v = play(&mut app, &json!({"action": "Refused"})).unwrap();
    assert_eq!(v["paused"]["dialog"], crop_ui::ACTION_CROP, "{v}");
    crate::canvas::testing::frame(&mut app);
    let token = app.paused_playbacks.crop.unwrap().token;
    assert!(app.paused_playbacks.paused[&token].history.is_some());

    assert!(!commit(&mut app), "the engine refuses a target past the resampling budget");
    assert!(app.ui.status_error, "{}", app.ui.status);
    assert!(app.paused_playbacks.crop.is_some(), "the crop stays open");
    assert!(app.paused_playbacks.paused[&token].history.is_some(), "the history is suspended again, so edits made meanwhile stay out of the action");

    // A smaller target commits through the re-suspended continuation.
    app.ui.tool_options.crop.size.width = Some(CropLength::new(50.0, UnitKind::Pixels));
    app.ui.tool_options.crop.size.height = Some(CropLength::new(25.0, UnitKind::Pixels));
    assert!(commit(&mut app));
    assert_eq!(doc_size(&app), (50, 25));
    assert!(layer_names(&app).contains(&"AfterRefused".to_string()));
    assert!(app.paused_playbacks.paused.is_empty());
}

#[test]
fn escape_right_after_the_pause_cancels_the_crop_step_and_keeps_the_selection() {
    let mut app = new_doc_app(200, 100);
    app.run("select.rect", json!({"x": 20, "y": 15, "width": 80, "height": 50})).unwrap();
    add_action(
        &mut app,
        "CropEarlyEsc",
        vec![("image.crop", json!({"x": 20, "y": 10, "width": 100, "height": 60})), ("layer.new.layer", json!({"name": "AfterCrop"}))],
        &[0],
    );
    let v = play(&mut app, &json!({"action": "CropEarlyEsc"})).unwrap();
    assert_eq!(v["paused"]["dialog"], crop_ui::ACTION_CROP, "{v}");
    assert!(app.canvas_tools.crop.tool.frame().is_none(), "no canvas pass has made a frame yet");

    crate::canvas::testing::key(&mut app, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(app.paused_playbacks.crop.is_none(), "Esc ends the paused crop");
    assert!(app.paused_playbacks.paused.is_empty());
    assert!(!layer_names(&app).contains(&"AfterCrop".to_string()));
    assert_eq!(app.ui.status, "Action playback stopped");
    assert!(app.session.active().unwrap().doc.selection.is_some(), "Esc cancelled the crop, not the selection");
}

#[test]
fn a_recorded_no_resample_crop_takes_the_preference_once_the_user_adds_a_target_size() {
    let mut app = new_doc_app(200, 100);
    add_action(
        &mut app,
        "NoneThenSize",
        vec![("image.crop", json!({"x": 0, "y": 0, "width": 200, "height": 100, "resample": "none"})), ("layer.new.layer", json!({"name": "AfterNone"}))],
        &[0],
    );
    play(&mut app, &json!({"action": "NoneThenSize"})).unwrap();
    app.ui.tool_options.crop.ratio = CropRatio::Size;
    app.ui.tool_options.crop.size.width = Some(CropLength::new(50.0, UnitKind::Pixels));
    app.ui.tool_options.crop.size.height = Some(CropLength::new(25.0, UnitKind::Pixels));
    crate::canvas::testing::frame(&mut app);
    assert!(commit(&mut app), "{}", app.ui.status);
    assert_eq!(doc_size(&app), (50, 25));
    assert!(layer_names(&app).contains(&"AfterNone".to_string()));
}

fn user_crop_options(app: &mut PhotocraftApp) {
    let opts = &mut app.ui.tool_options.crop;
    opts.delete_pixels = true;
    opts.fill = craft::draw::ui::crop::CropFill::Background;
    opts.ratio = CropRatio::sides(4.0, 3.0);
}

#[test]
fn a_paused_crop_step_leaves_the_users_crop_options_alone_once_it_ends() {
    use craft::draw::ui::crop::CropFill;

    let step = json!({"x": 10, "y": 10, "width": 100, "height": 50, "deleteCroppedPixels": false, "contentAware": true});
    for ending in ["cancel", "commit", "escape"] {
        let mut app = new_doc_app(200, 100);
        user_crop_options(&mut app);
        let own = app.ui.tool_options.crop.clone();
        add_action(&mut app, "Opts", vec![("image.crop", step.clone())], &[0]);
        play(&mut app, &json!({"action": "Opts"})).unwrap();
        assert!(!app.ui.tool_options.crop.delete_pixels, "the bar shows the step's options while paused");
        assert_eq!(app.ui.tool_options.crop.fill, CropFill::ContentAware);

        // What is remembered between sessions stays the user's while the step is paused.
        let ctx = crate::canvas::testing::ctx(&app);
        crate::tool_memory::persist(&mut app, &ctx);
        let saved = app.session.prefs().tool_options.clone();
        assert!(saved.pointer("/crop/deletePixels").is_none_or(|v| v != &json!(false)), "{saved}");
        assert!(saved.pointer("/crop/fill").is_none_or(|v| v != &json!("contentAware")), "{saved}");

        crate::canvas::testing::frame(&mut app);
        match ending {
            "cancel" => crop_ui::discard(&mut app),
            "escape" => crate::canvas::testing::key(&mut app, egui::Key::Escape, egui::Modifiers::NONE),
            _ => {
                app.ui.tool_options.crop.ratio = CropRatio::Free;
                assert!(commit(&mut app), "{}", app.ui.status);
            }
        }
        assert!(app.paused_playbacks.crop.is_none(), "{ending}");
        assert_eq!(app.ui.tool_options.crop, own, "{ending}: the options are the user's again");
    }
}

#[test]
fn consecutive_paused_crop_steps_put_back_the_first_users_options() {
    let mut app = new_doc_app(200, 120);
    user_crop_options(&mut app);
    let own = app.ui.tool_options.crop.clone();
    add_action(
        &mut app,
        "TwoOpts",
        vec![
            ("image.crop", json!({"x": 10, "y": 10, "width": 160, "height": 100, "deleteCroppedPixels": false})),
            ("image.crop", json!({"x": 10, "y": 10, "width": 80, "height": 50, "deleteCroppedPixels": false})),
        ],
        &[0, 1],
    );
    play(&mut app, &json!({"action": "TwoOpts"})).unwrap();
    crate::canvas::testing::frame(&mut app);
    assert!(commit(&mut app));
    assert!(app.paused_playbacks.crop.is_some());
    assert!(!app.ui.tool_options.crop.delete_pixels);
    crate::canvas::testing::frame(&mut app);
    assert!(commit(&mut app));
    assert_eq!(app.ui.tool_options.crop, own);
}

/// A document whose only artboard covers the whole canvas, as the Artboard tool leaves a new one.
fn give_canvas_artboard(app: &mut PhotocraftApp) {
    use photocraft_doc::{Artboard, Group, Layer, LayerContent};

    let bounds = app.session.active().unwrap().doc.bounds();
    let mut board = Artboard::new(bounds);
    board.preset = "original preset".into();
    let page = Layer::new("Page", LayerContent::Group(Group { children: vec![], expanded: true, artboard: Some(board), frame_stroke: None }));
    app.session
        .edit("board", |doc, _| {
            doc.layers.push(page);
            Ok(())
        })
        .unwrap();
}

fn canvas_board(app: &PhotocraftApp) -> (photocraft_doc::Rect, String) {
    let doc = &app.session.active().unwrap().doc;
    let board = &doc.artboards()[0].2;
    (board.rect, board.preset.clone())
}

#[test]
fn a_rectangle_less_crop_step_left_on_the_selection_leaves_the_artboard_alone_as_without_the_dialog() {
    for dialog in [false, true] {
        let mut app = new_doc_app(200, 100);
        give_canvas_artboard(&mut app);
        app.run("select.rect", json!({"x": 20, "y": 15, "width": 80, "height": 50})).unwrap();
        add_action(&mut app, "SelCrop", vec![("image.crop", json!({}))], if dialog { &[0] } else { &[] });
        play(&mut app, &json!({"action": "SelCrop"})).unwrap();
        if dialog {
            crate::canvas::testing::frame(&mut app);
            assert!(commit(&mut app), "{}", app.ui.status);
        }
        assert_eq!(doc_size(&app), (80, 50), "dialog {dialog}");
        let (rect, preset) = canvas_board(&app);
        assert_eq!(rect, photocraft_doc::Rect::new(-20, -15, 180, 85), "dialog {dialog}: the board keeps its size");
        assert_eq!(preset, "original preset", "dialog {dialog}");
    }
}

#[test]
fn a_rectangle_less_crop_step_the_user_changed_crops_to_the_frame_they_chose() {
    let mut app = new_doc_app(200, 100);
    give_canvas_artboard(&mut app);
    app.run("select.rect", json!({"x": 20, "y": 15, "width": 80, "height": 50})).unwrap();
    add_action(&mut app, "SelCrop", vec![("image.crop", json!({}))], &[0]);
    play(&mut app, &json!({"action": "SelCrop"})).unwrap();
    crate::canvas::testing::frame(&mut app);
    let before = app.ui.tool_options.crop.clone();
    app.ui.tool_options.crop.ratio = CropRatio::sides(1.0, 1.0);
    crop_ui::refit(&mut app, &before, false);
    assert!(commit(&mut app), "{}", app.ui.status);
    let (w, h) = doc_size(&app);
    assert_eq!(w, h, "the square frame is cropped to, not the selection");
    assert_eq!(canvas_board(&app).0, photocraft_doc::Rect::new(0, 0, w as i32, h as i32), "a chosen frame fits the board to it");
}

#[test]
fn a_recorded_target_size_without_a_method_keeps_the_engines_default_whatever_the_preference() {
    let mut app = new_doc_app(200, 100);
    app.session.edit_prefs(|p| p.general.image_interpolation = photocraft_engine::prefs::Interpolation::Nearest);
    add_action(&mut app, "Sized", vec![("image.crop", json!({"x": 0, "y": 0, "width": 200, "height": 100, "targetWidth": 50, "targetHeight": 25}))], &[0]);
    play(&mut app, &json!({"action": "Sized"})).unwrap();
    assert_eq!(app.paused_playbacks.crop.and_then(|c| c.resample), Some("bicubic"));
    crate::canvas::testing::frame(&mut app);
    assert!(commit(&mut app), "{}", app.ui.status);
    assert_eq!(doc_size(&app), (50, 25));
}

#[test]
fn switching_to_an_open_document_while_paused_resets_the_users_fill_that_comes_back() {
    use craft::draw::ui::crop::CropFill;

    let mut app = new_doc_app(200, 100);
    app.run("file.new", json!({"width": 80, "height": 80, "background": "white"})).unwrap();
    app.sync_views();
    assert!(app.session.set_active(0));
    app.sync_views();
    app.ui.tool_options.crop.fill = CropFill::ContentAware;
    add_action(&mut app, "Fill", vec![("image.crop", json!({"x": 10, "y": 10, "width": 100, "height": 60}))], &[0]);
    play(&mut app, &json!({"action": "Fill"})).unwrap();
    crate::canvas::testing::frame(&mut app);

    // Another document that was already open becomes active: Fill goes back to its default entry, as it does without
    // a paused action, and stays there once the step ends.
    assert!(app.session.set_active(1));
    app.sync_views();
    crop_ui::each_pass(&mut app);
    assert!(app.paused_playbacks.crop.is_none());
    assert_eq!(app.ui.tool_options.crop.fill, CropFill::Background);
}

#[test]
fn a_commit_resumes_the_action_on_the_next_pass_whoever_made_it() {
    let mut app = new_doc_app(200, 100);
    add_action(
        &mut app,
        "Deferred",
        vec![("image.crop", json!({"x": 10, "y": 10, "width": 100, "height": 60})), ("layer.new.layer", json!({"name": "AfterDeferred"}))],
        &[0],
    );
    play(&mut app, &json!({"action": "Deferred"})).unwrap();
    crate::canvas::testing::frame(&mut app);

    // Done in the task bar and the canvas menu call `apply` inside a canvas pass: the document is cropped at once, but
    // the steps after the crop wait for the next pass.
    assert!(crop_ui::apply(&mut app), "{}", app.ui.status);
    assert_eq!(doc_size(&app), (100, 60));
    assert!(!layer_names(&app).contains(&"AfterDeferred".to_string()), "the rest of the action does not run inside the pass");
    assert!(app.paused_playbacks.pending_crop_resume.is_some());

    crop_ui::drain_action_resume(&mut app);
    assert!(layer_names(&app).contains(&"AfterDeferred".to_string()));
    assert!(app.paused_playbacks.pending_crop_resume.is_none());
    assert!(app.paused_playbacks.paused.is_empty());
}

#[test]
fn a_committed_crop_does_not_resume_on_another_document() {
    let mut app = new_doc_app(200, 100);
    add_action(
        &mut app,
        "Elsewhere",
        vec![("image.crop", json!({"x": 10, "y": 10, "width": 100, "height": 60})), ("layer.new.layer", json!({"name": "AfterElsewhere"}))],
        &[0],
    );
    play(&mut app, &json!({"action": "Elsewhere"})).unwrap();
    crate::canvas::testing::frame(&mut app);
    assert!(crop_ui::apply(&mut app), "{}", app.ui.status);

    // A command that runs before the next pass brings another document to the front.
    app.run("file.new", json!({"width": 80, "height": 80, "background": "white"})).unwrap();
    app.sync_views();
    crop_ui::drain_action_resume(&mut app);

    for st in app.session.documents() {
        assert!(!st.doc.walk().iter().any(|(_, _, l)| l.name == "AfterElsewhere"), "the rest of the action must not run on another document");
    }
    assert!(app.paused_playbacks.paused.is_empty());
    assert!(app.paused_playbacks.pending_crop_resume.is_none());
    assert!(app.ui.status_error && app.ui.status.contains("document"), "{}", app.ui.status);
}

#[test]
fn a_rectangle_less_crop_step_with_no_selection_refuses_the_untouched_frame_as_without_the_dialog() {
    let mut direct = new_doc_app(200, 100);
    add_action(&mut direct, "Bare", vec![("image.crop", json!({})), ("layer.new.layer", json!({"name": "AfterBare"}))], &[]);
    let v = play(&mut direct, &json!({"action": "Bare"})).unwrap();
    assert!(v["failed"]["error"].as_str().is_some_and(|e| e.contains("nothing to crop")), "{v}");

    let mut app = new_doc_app(200, 100);
    add_action(&mut app, "Bare", vec![("image.crop", json!({})), ("layer.new.layer", json!({"name": "AfterBare"}))], &[0]);
    let v = play(&mut app, &json!({"action": "Bare"})).unwrap();
    assert_eq!(v["paused"]["dialog"], crop_ui::ACTION_CROP, "{v}");
    crate::canvas::testing::frame(&mut app);
    assert!(!commit(&mut app), "confirming the untouched full-canvas frame crops nothing");
    assert!(app.ui.status_error && app.ui.status.contains("nothing to crop"), "{}", app.ui.status);
    assert_eq!(doc_size(&app), (200, 100));
    assert!(app.paused_playbacks.crop.is_some(), "the crop stays open");
    assert!(!layer_names(&app).contains(&"AfterBare".to_string()));

    // A frame the user chose is an explicit rectangle and crops.
    let before = app.ui.tool_options.crop.clone();
    app.ui.tool_options.crop.ratio = CropRatio::sides(1.0, 1.0);
    crop_ui::refit(&mut app, &before, false);
    assert!(commit(&mut app), "{}", app.ui.status);
    let (w, h) = doc_size(&app);
    assert_eq!(w, h);
    assert!(layer_names(&app).contains(&"AfterBare".to_string()));
}

fn deny_new_layers(id: &str, _p: &Value) -> photocraft_engine::Result<()> {
    if id == "layer.new.layer" { Err(photocraft_engine::EngineError::Other("layers denied".into())) } else { Ok(()) }
}

#[test]
fn an_automated_confirmation_keeps_its_gate_for_the_steps_after_the_crop() {
    let mut app = new_doc_app(200, 100);
    add_action(
        &mut app,
        "Gated",
        vec![("image.crop", json!({"x": 10, "y": 10, "width": 100, "height": 60})), ("layer.new.layer", json!({"name": "AfterGated"}))],
        &[0],
    );
    // A person starts it: no gate. The confirmation comes through a control-channel menu call, which installs the
    // automation gate only while it runs; the policy admits the crop and denies the next step.
    play(&mut app, &json!({"action": "Gated"})).unwrap();
    crate::canvas::testing::frame(&mut app);
    app.session.authorize = Some(deny_new_layers);
    assert!(crop_ui::apply(&mut app), "{}", app.ui.status);
    app.session.authorize = None;
    crop_ui::drain_action_resume(&mut app);

    assert_eq!(doc_size(&app), (100, 60), "the confirmed crop stands");
    assert!(!layer_names(&app).contains(&"AfterGated".to_string()), "the step the policy denies does not run on a later pass");
    assert!(app.ui.status_error && app.ui.status.contains("layers denied"), "{}", app.ui.status);
    assert!(app.paused_playbacks.paused.is_empty());
}

#[test]
fn a_confirmation_without_any_gate_leaves_the_rest_of_the_action_ungated() {
    let mut app = new_doc_app(200, 100);
    add_action(
        &mut app,
        "Ungated",
        vec![("image.crop", json!({"x": 10, "y": 10, "width": 100, "height": 60})), ("layer.new.layer", json!({"name": "AfterUngated"}))],
        &[0],
    );
    play(&mut app, &json!({"action": "Ungated"})).unwrap();
    crate::canvas::testing::frame(&mut app);
    assert!(commit(&mut app), "{}", app.ui.status);
    assert!(layer_names(&app).contains(&"AfterUngated".to_string()));
}

#[test]
fn a_turned_recorded_crop_in_a_bitmap_document_is_refused_not_straightened() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100, "mode": "grayscale"})).unwrap();
    app.run("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Move;
    add_action(&mut app, "Turned", vec![("image.crop", json!({"x": 40, "y": 20, "width": 100, "height": 50, "angle": 30}))], &[0]);
    let v = play(&mut app, &json!({"action": "Turned"})).unwrap();
    assert!(v["failed"]["error"].as_str().is_some_and(|e| e.contains("Bitmap")), "{v}");
    assert_eq!(doc_size(&app), (200, 100));
    assert!(app.paused_playbacks.crop.is_none() && app.paused_playbacks.paused.is_empty());

    // An angle that is no turn at all is no angle there either.
    add_action(&mut app, "Upright", vec![("image.crop", json!({"x": 40, "y": 20, "width": 100, "height": 50, "angle": 360}))], &[0]);
    let v = play(&mut app, &json!({"action": "Upright"})).unwrap();
    assert_eq!(v["paused"]["dialog"], crop_ui::ACTION_CROP, "{v}");
}

#[test]
fn a_recorded_content_aware_fill_survives_the_sync_on_the_background_among_other_layers() {
    use craft::draw::ui::crop::CropFill;

    let mut app = new_doc_app(200, 100);
    app.run("layer.new.layer", json!({"name": "Other"})).unwrap();
    let background = app.session.active().unwrap().doc.layers.iter().find(|l| l.name == "Background").map(|l| l.id.0).unwrap();
    app.run("layer.select", json!({"layer": background})).unwrap();
    add_action(&mut app, "Extend", vec![("image.crop", json!({"x": -20, "y": 0, "width": 240, "height": 100, "contentAware": true}))], &[0]);
    play(&mut app, &json!({"action": "Extend"})).unwrap();
    assert_eq!(app.ui.tool_options.crop.fill, CropFill::ContentAware);
    crate::canvas::testing::frame(&mut app);
    app.sync_views();
    assert_eq!(app.ui.tool_options.crop.fill, CropFill::ContentAware, "the recorded fill stays while the step is paused");

    // Picking another Fill is the user's own change and ends the hold.
    app.ui.tool_options.crop.fill = CropFill::Background;
    app.sync_views();
    app.ui.tool_options.crop.fill = CropFill::ContentAware;
    app.sync_views();
    assert_eq!(app.ui.tool_options.crop.fill, CropFill::Background, "a later pick follows the manual rules");
    crop_ui::discard(&mut app);
}

#[test]
fn a_later_step_that_selects_a_crop_preset_keeps_its_options_once_the_action_resumes() {
    let mut app = new_doc_app(200, 100);
    app.run("tool.presets.new", json!({"name": "Square", "tool": "crop", "options": {"toolOptions": {"crop_ratio": "1:1"}}})).unwrap();
    add_action(
        &mut app,
        "CropThenPreset",
        vec![("image.crop", json!({"x": 10, "y": 10, "width": 160, "height": 80})), ("tool.presets.select", json!({"preset": "Square"}))],
        &[0],
    );
    play(&mut app, &json!({"action": "CropThenPreset"})).unwrap();
    crate::canvas::testing::frame(&mut app);
    assert!(commit(&mut app), "{}", app.ui.status);
    assert_eq!(app.ui.tool_options.crop.ratio, CropRatio::sides(1.0, 1.0), "the preset's ratio is not undone by the user's old options");
    assert!(app.paused_playbacks.crop_options.is_none());
}

#[test]
fn a_turned_action_crop_left_by_switching_documents_turns_its_view_upright() {
    let mut app = new_doc_app(200, 100);
    add_action(
        &mut app,
        "Turn",
        vec![("image.crop", json!({"x": 40, "y": 20, "width": 100, "height": 50, "angle": 20})), ("layer.new.layer", json!({"name": "AfterTurn"}))],
        &[0],
    );
    play(&mut app, &json!({"action": "Turn"})).unwrap();
    crate::canvas::testing::frame(&mut app);
    crate::canvas::testing::frame(&mut app);
    assert_ne!(app.ui.views[0].rotation, 0.0, "the view turned with the paused crop");

    app.run("file.new", json!({"width": 80, "height": 80, "background": "white"})).unwrap();
    app.sync_views();
    crop_ui::each_pass(&mut app);
    assert!(app.paused_playbacks.crop.is_none());
    assert_eq!(app.ui.views[0].rotation, 0.0, "the abandoned preview's turn is gone");
}

#[test]
fn a_committed_turned_action_crop_on_another_document_turns_its_view_upright() {
    let mut app = new_doc_app(200, 100);
    add_action(&mut app, "Turn", vec![("image.crop", json!({"x": 40, "y": 20, "width": 100, "height": 50, "angle": 20}))], &[0]);
    play(&mut app, &json!({"action": "Turn"})).unwrap();
    crate::canvas::testing::frame(&mut app);
    crate::canvas::testing::frame(&mut app);
    assert_ne!(app.ui.views[0].rotation, 0.0, "the view turned with the paused crop");

    app.run("file.new", json!({"width": 80, "height": 80, "background": "white"})).unwrap();
    app.sync_views();
    assert!(!crop_ui::apply(&mut app));
    assert_eq!(app.ui.views[0].rotation, 0.0, "the abandoned preview's turn is gone");
    assert!(app.paused_playbacks.crop.is_none());
}

#[test]
fn a_recorded_size_that_rounds_to_the_canvas_limit_opens_as_the_engine_reads_it() {
    let mut app = new_doc_app(200, 100);
    add_action(&mut app, "Wide", vec![("image.crop", json!({"x": 0, "y": 0, "width": 300000.25, "height": 1}))], &[0]);
    let v = play(&mut app, &json!({"action": "Wide"})).unwrap();
    assert_eq!(v["paused"]["dialog"], crop_ui::ACTION_CROP, "{v}");
    assert_eq!(app.paused_playbacks.crop.and_then(|c| c.initial_frame).map(|f| f.rect), Some(Rect::new(0.0, 0.0, 300_000.0, 1.0)));
    crop_ui::discard(&mut app);

    for (name, step) in [
        ("Over", json!({"x": 0, "y": 0, "width": 300000.6, "height": 1})),
        ("Far", json!({"x": 2147483647, "y": 0, "width": 10, "height": 1})),
        ("Coordinate", json!({"x": 3e9, "y": 0, "width": 10, "height": 1})),
        ("Empty", json!({"x": 0, "y": 0, "width": 0.4, "height": 1})),
    ] {
        add_action(&mut app, name, vec![("image.crop", step)], &[0]);
        let v = play(&mut app, &json!({"action": name})).unwrap();
        assert!(v["failed"]["error"].is_string(), "{name}: {v}");
        assert!(app.paused_playbacks.crop.is_none(), "{name}");
    }
}
