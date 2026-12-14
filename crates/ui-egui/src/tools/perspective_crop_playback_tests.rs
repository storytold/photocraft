//! #18090: a played action's Perspective Crop step with its dialog toggle on opens the tool's session on the stored quad,
//! W, H and resolution instead of cropping at once, as the reference application does. ↵ crops with what the session
//! shows and the action plays on; Esc cancels and stops the playback. Agents keep playing the stored settings. Plays go
//! through the Actions panel's Play, and ↵ and Esc go in as window events.

use craft::draw::ui::crop::CropLength;
use craft::ui::runtime::env::UnitKind;
use egui::{Event, Key, Modifiers, vec2};
use egui_kittest::Harness;
use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};

use super::*;

type App = Harness<'static, Box<PhotocraftApp>>;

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

/// A 400 × 300 document shown at 100 %, the Move tool, and `action` in the Actions panel.
fn harness(action: Action) -> App {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        app.ui.tool = Tool::Move;
        app.ui.extras.snap = false;
        app
    });
    h.state_mut().session.actions_mut().list.push(action).unwrap();
    h.run_steps(8);
    h
}

/// The Actions panel's Play on the first action.
fn play(h: &mut App) -> Value {
    let played = crate::actions::play_targets(h.state_mut(), &[0], 0, 0).unwrap().expect("the action played");
    h.run_steps(2);
    played
}

fn key(h: &mut App, k: Key) {
    h.input_mut().events.extend([
        Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE },
        Event::Key { key: k, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE },
    ]);
    h.run_steps(3);
}

fn size(h: &App) -> (u32, u32) {
    let size = h.state().session.active().unwrap().doc.size;
    (size.width, size.height)
}

fn after_layers(h: &App) -> usize {
    h.state().session.active().unwrap().doc.walk().iter().filter(|(_, _, l)| l.name == "After").count()
}

fn waiting(h: &App) -> bool {
    !h.state().paused_playbacks.paused.is_empty()
}

/// Play stops at the step with the session open on the stored quad and W × H, nothing cropped and nothing after it run;
/// ↵ crops with the session's fields as edited there (W typed over) and the action plays on to its last step.
#[test]
fn the_dialog_toggle_opens_a_session_on_the_stored_quad_and_enter_plays_on() {
    let mut h = harness(action(true));
    let played = play(&mut h);
    assert!(played.get("paused").is_some(), "the play waits at the step: {played}");
    assert_eq!(size(&h), (400, 300), "nothing cropped yet");
    assert_eq!(after_layers(&h), 0, "the next step waits");
    let app = h.state();
    assert_eq!(app.ui.tool, Tool::PerspectiveCrop, "the Perspective Crop tool is chosen");
    assert_eq!(quad(app), Some(CORNERS), "the session shows the stored quad");
    let fields = &app.ui.tool_options.perspective_crop;
    assert_eq!(fields.width, Some(CropLength::new(200.0, UnitKind::Pixels)), "the stored W");
    assert_eq!(fields.height, Some(CropLength::new(100.0, UnitKind::Pixels)), "the stored H");
    assert!(fields.resolution.is_empty(), "no stored resolution: the field is empty");
    assert!(waiting(&h));

    // The person changes W in the session; ↵ crops with it.
    h.state_mut().ui.tool_options.perspective_crop.width = Some(CropLength::new(120.0, UnitKind::Pixels));
    key(&mut h, Key::Enter);
    assert_eq!(size(&h), (120, 100), "the crop takes the session's W and the stored H");
    assert_eq!(after_layers(&h), 1, "the action played on after the crop");
    assert_eq!(quad(h.state()), None, "the session ended");
    assert!(!waiting(&h), "nothing waits any more");
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
}

/// Esc in the session cancels: nothing is cropped, the rest of the action doesn't run, and the playback stops with a
/// message in the status bar.
#[test]
fn escape_cancels_the_session_and_stops_the_playback() {
    let mut h = harness(action(true));
    play(&mut h);
    assert_eq!(quad(h.state()), Some(CORNERS));
    key(&mut h, Key::Escape);
    assert_eq!(size(&h), (400, 300), "nothing cropped");
    assert_eq!(after_layers(&h), 0, "the playback stopped before the next step");
    assert_eq!(quad(h.state()), None, "the session ended");
    assert!(!waiting(&h), "nothing waits for the session any more");
    assert_eq!(h.state().ui.status, "Action playback stopped");
}

/// A session left another way (another document comes to the front and drops the quad) stops the playback too, so no
/// action waits for a session that is gone.
#[test]
fn a_session_dropped_by_a_document_switch_stops_the_playback() {
    let mut h = harness(action(true));
    play(&mut h);
    h.state_mut().run("file.new", json!({"width": 50, "height": 40})).unwrap();
    h.run_steps(4);
    assert!(!waiting(&h), "the playback no longer waits");
    assert_eq!(after_layers(&h), 0, "and runs nothing more");
    h.state_mut().session.set_active(0);
    h.run_steps(2);
    assert_eq!(size(&h), (400, 300), "the first document is not cropped");
}

/// Without the dialog toggle, and for agents with it on, the step crops at once with its stored settings.
#[test]
fn without_the_toggle_or_for_agents_the_step_crops_at_once() {
    for (dialog, automation) in [(false, false), (true, true)] {
        let mut h = harness(action(dialog));
        h.state_mut().automation_input = automation;
        let played = play(&mut h);
        assert!(played.get("paused").is_none(), "dialog {dialog}, automation {automation}: {played}");
        assert_eq!(size(&h), (200, 100), "dialog {dialog}, automation {automation}: the stored W × H");
        assert_eq!(after_layers(&h), 1);
        assert_eq!(quad(h.state()), None, "no session");
        assert!(!waiting(&h));
    }
}

/// An imported step (the recorded descriptor of an `.atn` file) opens the session on the corners and W × H its playback
/// reads from that descriptor, and ↵ crops to them.
#[test]
fn an_imported_step_opens_the_session_on_its_recorded_settings() {
    let (bytes, _) = photocraft_engine::atn_cmds::export("Crops", &[&action(true)], &[], false).unwrap();
    let mut h = harness(Action::new("Unused", vec![ActionStep::new("layer.new.layer", json!({"name": "Unused"}))]));
    h.state_mut().run("actions.load", json!({"data": photocraft_engine::paint::tile::b64_encode(&bytes)})).unwrap();
    let index = h.state().session.actions().list.actions().iter().position(|a| a.name == "Crop Then Layer").expect("the action loaded");
    let step = &h.state().session.actions().list.actions()[index].steps[0];
    assert!(step.params.get(photocraft_engine::atn_cmds::CROP_SOURCE).is_some(), "the step keeps its descriptor: {}", step.params);
    crate::actions::play_targets(h.state_mut(), &[index], 0, 0).unwrap();
    h.run_steps(2);
    assert_eq!(quad(h.state()), Some(CORNERS), "the recorded quad");
    assert_eq!(h.state().ui.tool_options.perspective_crop.width, Some(CropLength::new(200.0, UnitKind::Pixels)));
    key(&mut h, Key::Enter);
    assert_eq!(size(&h), (200, 100));
    assert_eq!(after_layers(&h), 1);
}
