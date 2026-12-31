//! The playback methods as a control client sees them. What the transport's buttons do in the panel is tested with
//! the panel, in `panels/timeline_ui.rs`.

use craft::timeline::ui::TransportWords;
use craft::ui::dialog::{PromptKind, StandardPrompt};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::*;

fn call(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (req, _rx) = ControlRequest::new(method, params);
    match handle(app, &ctx, &req) {
        Reply::Done(v) => v,
        _ => panic!("{method}: expected an immediate reply"),
    }
}

fn state(app: &mut PhotocraftApp) -> Value {
    let reply = call(app, "timeline.state", json!({}));
    assert_eq!(reply["ok"], true, "{reply}");
    reply["result"].clone()
}

/// A document with a timeline of 24 frames, the playhead on `frame`, and the Timeline panel closed.
fn app_with_timeline(frame: usize) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    crate::panel_docking::show_panel(&mut app, "timeline", Some(false)).unwrap();
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("timeline.create", json!({"duration": 24, "fps": 12.0})).unwrap();
    app.run("timeline.setFrame", json!({"frame": frame})).unwrap();
    app
}

#[test]
fn play_without_a_document_or_a_timeline_is_refused_and_says_which() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let before = state(&mut app);
    let no_document = call(&mut app, "timeline.play", json!({}));
    assert_eq!(no_document["ok"], false, "{no_document}");
    assert_eq!(no_document["errorCode"], "no_document", "{no_document}");

    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    let no_timeline = call(&mut app, "timeline.play", json!({}));
    assert_eq!(no_timeline["ok"], false, "{no_timeline}");
    assert_ne!(no_timeline["error"], no_document["error"], "each refusal names what is missing");
    assert!(no_timeline["error"].as_str().is_some_and(|why| why.contains("timeline")), "{no_timeline}");
    assert_eq!(state(&mut app), before, "a refused play opens no panel and starts nothing");
}

#[test]
fn play_shows_the_panel_and_asked_again_goes_on_playing() {
    let mut app = app_with_timeline(6);
    assert_eq!(state(&mut app), json!({"open": false, "playing": false, "frame": 6}));

    let played = call(&mut app, "timeline.play", json!({}));
    assert_eq!(played["ok"], true, "{played}");
    assert_eq!(played["result"], json!({"open": true, "playing": true, "frame": 6}), "{played}");
    assert_eq!(state(&mut app), played["result"], "the reply is the state");

    // Play is not the button's toggle: asked again, it does not pause.
    let again = call(&mut app, "timeline.play", json!({}));
    assert_eq!(again["result"]["playing"], true, "{again}");
}

#[test]
fn stop_pauses_on_the_playhead_s_frame_and_with_rewind_goes_to_the_first_frame() {
    let mut app = app_with_timeline(6);
    call(&mut app, "timeline.play", json!({}));
    let stopped = call(&mut app, "timeline.stop", json!({}));
    assert_eq!(stopped["result"]["playing"], false, "{stopped}");
    assert_eq!(stopped["result"]["frame"], 6, "a plain stop leaves the playhead: {stopped}");

    call(&mut app, "timeline.play", json!({}));
    let rewound = call(&mut app, "timeline.stop", json!({"rewind": true}));
    assert_eq!(rewound["result"]["playing"], false, "{rewound}");
    assert_eq!(rewound["result"]["frame"], 0, "{rewound}");
}

#[test]
fn a_rewind_that_is_no_boolean_is_an_invalid_parameter_and_stops_nothing() {
    let mut app = app_with_timeline(6);
    let playing = call(&mut app, "timeline.play", json!({}))["result"].clone();
    let refused = call(&mut app, "timeline.stop", json!({"rewind": "yes"}));
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(refused["errorCode"], "invalid_parameters", "{refused}");
    assert_eq!(state(&mut app), playing, "playback goes on and the playhead stays");
}

/// The panel under a dialog takes no input, and a playhead moved under a dialog changes the frame the dialog works on.
#[test]
fn behind_a_dialog_play_and_rewind_are_refused_and_a_plain_stop_still_pauses() {
    let mut app = app_with_timeline(6);
    let playing = call(&mut app, "timeline.play", json!({}))["result"].clone();
    app.framework.dialogs.open(StandardPrompt::new(PromptKind::TrashMask));

    let rewind = call(&mut app, "timeline.stop", json!({"rewind": true}));
    assert_eq!(rewind["errorCode"], "command_disabled", "{rewind}");
    assert_eq!(state(&mut app), playing, "the refused rewind neither paused nor moved the playhead");

    let paused = call(&mut app, "timeline.stop", json!({}));
    assert_eq!(paused["result"]["playing"], false, "{paused}");

    let play = call(&mut app, "timeline.play", json!({}));
    assert_eq!(play["errorCode"], "command_disabled", "{play}");
    assert_eq!(state(&mut app)["playing"], false, "the refused play started nothing");
}

/// The methods and the transport's buttons run one playback: each sees what the other started or stopped.
#[test]
fn the_transport_s_buttons_and_the_methods_share_one_playback() {
    let app = app_with_timeline(6);
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 700.0))
        .with_step_dt(0.001)
        .build_ui_state(|ui, app| crate::timeline_ui::body(app, ui), app);
    h.run_steps(2);

    h.get_by_label(TransportWords::default().play_stop.as_str()).click();
    h.run_steps(2);
    assert_eq!(state(h.state_mut())["playing"], true, "the button's Play is the methods' playing");
    call(h.state_mut(), "timeline.stop", json!({}));
    h.run_steps(2);
    assert!(!h.state().ui.timeline.playing(), "the method's stop pauses the panel's transport");

    // The Stop button pauses a playing timeline and rewinds a paused one: after the method's Play it pauses.
    call(h.state_mut(), "timeline.play", json!({}));
    h.run_steps(2);
    h.get_by_label("Stop").click();
    h.run_steps(2);
    let stopped = state(h.state_mut());
    assert_eq!(stopped["playing"], false, "{stopped}");
    assert_eq!(stopped["frame"], 6, "the button saw the method's Play as playing, so it did not rewind: {stopped}");
}

/// The clock belongs to the document Play was pressed on: another document does not count as playing, also before the
/// panel's next pass stops the clock, and Play starts its own playback.
#[test]
fn play_after_another_document_became_active_plays_that_document() {
    let mut app = app_with_timeline(6);
    call(&mut app, "timeline.play", json!({}));
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("timeline.create", json!({"duration": 24, "fps": 12.0})).unwrap();
    app.run("timeline.setFrame", json!({"frame": 2})).unwrap();
    assert_eq!(state(&mut app)["playing"], false, "the first document's playback is not this one's");

    let played = call(&mut app, "timeline.play", json!({}));
    assert_eq!(played["result"], json!({"open": true, "playing": true, "frame": 2}), "{played}");
}

/// Playback moves the playhead after `timeline.play` as after the button, in the passes that draw the panel.
#[test]
fn the_playhead_advances_after_play() {
    let app = app_with_timeline(6);
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 700.0))
        .with_step_dt(0.05)
        .build_ui_state(|ui, app| crate::timeline_ui::body(app, ui), app);
    h.run_steps(2);
    call(h.state_mut(), "timeline.play", json!({}));
    h.run_steps(6);
    let now = state(h.state_mut());
    assert_eq!(now["playing"], true, "{now}");
    assert!(now["frame"].as_u64().is_some_and(|frame| frame > 6), "{now}");
}
