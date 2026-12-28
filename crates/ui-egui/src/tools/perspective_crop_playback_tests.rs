//! #18090: a played action's Perspective Crop step with its dialog toggle on opens the tool's session on the stored quad,
//! W, H and resolution instead of cropping at once, as the reference application does. ↵ crops with what the session
//! shows and the action plays on; Esc cancels and stops the playback. Agents keep playing the stored settings. Plays go
//! through the Actions panel's Play, and ↵ and Esc through the app's key route.

use craft::draw::ui::crop::CropLength;
use craft::ui::runtime::env::UnitKind;
use egui::{Key, Modifiers};
use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};

use super::*;
use crate::canvas::testing::{self, frame};

/// The step's quad on the 400 × 300 document: a skewed one, so its perspective size is not the stored W × H.
const CORNERS: [[f64; 2]; 4] = [[40.0, 30.0], [360.0, 40.0], [350.0, 270.0], [50.0, 260.0]];

/// `Crop Then Layer` = Perspective Crop to 200 × 100 (its dialog toggle on when `dialog`), then a new layer "After".
fn action(dialog: bool) -> Action {
    let mut action = Action::new(
        "Crop Then Layer",
        vec![
            ActionStep::new("image.perspectiveCrop", json!({"corners": CORNERS, "width": 200, "height": 100, "center": [200, 150]})),
            ActionStep::new("layer.new.layer", json!({"name": "After"})),
        ],
    );
    if dialog {
        action.dialogs.insert(0);
    }
    action
}

/// A 400 × 300 document, the Move tool, and `actions` in the Actions panel.
fn app_with(actions: impl IntoIterator<Item = Action>) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = Tool::Move;
    app.ui.extras.snap = false;
    for action in actions {
        app.session.actions_mut().list.push(action).unwrap();
    }
    testing::shown(&mut app);
    app
}

/// The Actions panel's Play on the action at `index`.
fn play(app: &mut PhotocraftApp, index: usize) -> Value {
    let played = crate::actions::play_targets(app, &[index], 0, 0).unwrap().expect("the action played");
    frame(app);
    played
}

fn size(app: &PhotocraftApp) -> (u32, u32) {
    let size = app.session.active().unwrap().doc.size;
    (size.width, size.height)
}

fn after_layers(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.walk().iter().filter(|(_, _, l)| l.name == "After").count()
}

fn waiting(app: &PhotocraftApp) -> bool {
    !app.paused_playbacks.is_empty()
}

/// Takes back everything the last play did.
fn undo_all(app: &mut PhotocraftApp) {
    while app.session.active().unwrap().history.past_len() > 0 {
        app.run("edit.undo", json!({})).unwrap();
    }
    assert_eq!((size(app), after_layers(app)), ((400, 300), 0), "the document as it was opened");
}

/// Play stops at the step with the session open on the stored quad and W × H, nothing cropped and nothing after it run;
/// ↵ crops with the session's fields as edited there (W typed over) and the action plays on to its last step. An
/// imported step (the recorded descriptor of an `.atn` file) opens the session on what its descriptor holds.
#[test]
fn the_dialog_toggle_opens_a_session_on_the_stored_quad_and_enter_plays_on() {
    let (bytes, _) = photocraft_engine::atn_cmds::export("Crops", &[&action(true)], &[], false).unwrap();
    let mut app = app_with([action(true)]);
    let app = &mut *app;
    let opened = |app: &PhotocraftApp, played: &Value| {
        assert!(played.get("paused").is_some(), "the play waits at the step: {played}");
        assert_eq!((size(app), after_layers(app)), ((400, 300), 0), "nothing cropped yet and the next step waits");
        assert_eq!(app.ui.tool, Tool::PerspectiveCrop, "the Perspective Crop tool is chosen");
        assert_eq!(quad(app), Some(CORNERS), "the session shows the stored quad");
        let fields = &app.ui.tool_options.perspective_crop;
        assert_eq!(fields.width, Some(CropLength::new(200.0, UnitKind::Pixels)), "the stored W");
        assert_eq!(fields.height, Some(CropLength::new(100.0, UnitKind::Pixels)), "the stored H");
        assert!(waiting(app));
    };
    let played = play(app, 0);
    opened(app, &played);
    assert!(app.ui.tool_options.perspective_crop.resolution.is_empty(), "no stored resolution: the field is empty");

    // The person changes W in the session; ↵ crops with it.
    app.ui.tool_options.perspective_crop.width = Some(CropLength::new(120.0, UnitKind::Pixels));
    testing::key(app, Key::Enter, Modifiers::NONE);
    assert_eq!(size(app), (120, 100), "the crop takes the session's W and the stored H");
    assert_eq!(after_layers(app), 1, "the action played on after the crop");
    assert_eq!(quad(app), None, "the session ended");
    assert!(!waiting(app), "nothing waits any more");
    assert!(!app.ui.status_error, "{}", app.ui.status);

    undo_all(app);
    app.ui.tool = Tool::Move;
    app.ui.tool_options.perspective_crop = Default::default();
    app.run("actions.load", json!({"data": photocraft_engine::paint::tile::b64_encode(&bytes)})).unwrap();
    let index = app.session.actions().list.actions().len() - 1;
    let step = &app.session.actions().list.actions()[index].steps[0];
    assert!(step.params.get(photocraft_engine::atn_cmds::CROP_SOURCE).is_some(), "the step keeps its descriptor: {}", step.params);
    let played = play(app, index);
    opened(app, &played);
    testing::key(app, Key::Enter, Modifiers::NONE);
    assert_eq!((size(app), after_layers(app)), ((200, 100), 1), "the imported step crops and plays on");
}

/// Esc in the session cancels: nothing is cropped, the rest of the action doesn't run, and the playback stops with a
/// message in the status bar. A session left another way (another document comes to the front and drops the quad) stops
/// it too, so no action waits for a session that is gone.
#[test]
fn a_cancelled_or_dropped_session_stops_the_playback() {
    let mut app = app_with([action(true)]);
    let app = &mut *app;
    play(app, 0);
    assert_eq!(quad(app), Some(CORNERS));
    testing::key(app, Key::Escape, Modifiers::NONE);
    assert_eq!((size(app), after_layers(app)), ((400, 300), 0), "nothing cropped and no next step");
    assert_eq!(quad(app), None, "the session ended");
    assert!(!waiting(app), "nothing waits for the session any more");
    assert_eq!(app.ui.status, "Action playback stopped");

    play(app, 0);
    assert!(waiting(app));
    app.run("file.new", json!({"width": 50, "height": 40})).unwrap();
    testing::shown(app);
    assert!(!waiting(app), "the playback no longer waits");
    assert_eq!(after_layers(app), 0, "and runs nothing more");
    app.session.set_active(0);
    frame(app);
    assert_eq!((size(app), after_layers(app)), ((400, 300), 0), "the first document is not cropped");
}

/// Without the dialog toggle, and for agents with it on, the step crops at once with its stored settings.
#[test]
fn without_the_toggle_or_for_agents_the_step_crops_at_once() {
    let mut app = app_with([action(false), action(true)]);
    let app = &mut *app;
    for (index, automation) in [(0, false), (1, true)] {
        app.automation_input = automation;
        let played = play(app, index);
        assert!(played.get("paused").is_none(), "action {index}, automation {automation}: {played}");
        assert_eq!((size(app), after_layers(app)), ((200, 100), 1), "action {index}, automation {automation}: the stored W × H");
        assert_eq!(quad(app), None, "no session");
        assert!(!waiting(app));
        undo_all(app);
    }
}
