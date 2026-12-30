//! Timeline playback over the control channel: the `timeline.state`, `timeline.play` and `timeline.stop {rewind?}`
//! methods and the `timeline` entry of `ui.inspect`.
//!
//! Playback is the Timeline panel's (`panels/timeline_ui.rs`): the methods run what its transport's Play/Pause and
//! Stop buttons run, so a client gets what a person at the panel gets and no more. The playhead moves only when the
//! panel's body moves it, in the passes that draw the panel.

use photocraft_engine::EngineError;
use photocraft_engine::error::AutomationErrorCode;

use super::params::ok;
use super::{ControlRequest, PhotocraftApp, Reply, Value, control_error, json};
use crate::{panel_docking, timeline_ui};

/// The Timeline panel's id in the registry.
const PANEL: &str = "timeline";

/// The playback methods. Each replies [`state`]; `timeline.state` only reads it, with or without a document.
pub(super) fn methods(app: &mut PhotocraftApp, ctx: &egui::Context, req: &ControlRequest) -> Option<Reply> {
    let done = match req.method.as_str() {
        "timeline.state" => Ok(()),
        "timeline.play" => play(app, ctx),
        "timeline.stop" => stop(app, ctx, &req.params),
        _ => return None,
    };
    Some(match done {
        Ok(()) => ok(state(app)),
        Err(error) => control_error(error),
    })
}

/// `timeline.play`: the Timeline panel comes to the front, where its transport is drawn, and its Play/Pause is
/// pressed unless it plays already.
fn play(app: &mut PhotocraftApp, ctx: &egui::Context) -> photocraft_engine::Result<()> {
    behind_no_dialog(app, "timeline.play")?;
    if app.session.active().is_none() {
        return Err(EngineError::NoDocument);
    }
    if !has_timeline(app) {
        return Err(disabled("the document has no timeline: create one first (`timeline.create`)".into()));
    }
    if !panel_docking::is_front(app, PANEL) {
        panel_docking::show_panel(app, PANEL, Some(true)).map_err(disabled)?;
    }
    if !timeline_ui::plays_active(app) {
        // A clock still running for the document that was active before stops first; the button's press comes after the
        // panel's pass has stopped it.
        if app.ui.timeline.playing() {
            timeline_ui::stop(app);
        }
        timeline_ui::play_pause(app, ctx.input(|i| i.time));
    }
    Ok(())
}

/// `timeline.stop {rewind?}`: the transport's Stop. Without `rewind` it only pauses, which a dialog does not hold
/// back; with it the playhead then goes to the first frame, as when the button is pressed while paused.
fn stop(app: &mut PhotocraftApp, ctx: &egui::Context, params: &Value) -> photocraft_engine::Result<()> {
    let rewind = match params.get("rewind") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(rewind)) => *rewind,
        Some(_) => {
            return Err(EngineError::Automation {
                code: AutomationErrorCode::InvalidParameters,
                message: "timeline.stop: `rewind` must be true or false".into(),
            });
        }
    };
    if rewind {
        behind_no_dialog(app, "timeline.stop with `rewind`")?;
    }
    timeline_ui::pause(app, ctx.input(|i| i.time), rewind)
}

/// Refuses `what` while a dialog is open: the panel under it takes no input, and the playhead moving under a dialog
/// would change the frame the dialog works on.
fn behind_no_dialog(app: &PhotocraftApp, what: &str) -> photocraft_engine::Result<()> {
    if app.dialog_open() {
        return Err(disabled(format!("{what} is unavailable while a modal dialog is open; close the dialog first")));
    }
    Ok(())
}

/// A refusal for a reason the caller can act on, with the `command_disabled` code.
fn disabled(message: String) -> EngineError {
    EngineError::Automation { code: AutomationErrorCode::CommandDisabled, message }
}

fn has_timeline(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|d| d.doc.timeline.is_some())
}

/// Whether the active document's timeline plays: the panel's clock runs for that document and there is a timeline for it.
/// A clock left running after its timeline went, or after another document became the active one, is stopped by the
/// panel's next pass, and does not count before that either.
fn playing(app: &PhotocraftApp) -> bool {
    timeline_ui::plays_active(app) && has_timeline(app)
}

/// What each method replies: whether the Timeline panel is open, whether the timeline plays, and the frame the
/// playhead is on (`null` without a document or a timeline).
fn state(app: &PhotocraftApp) -> Value {
    let frame = app.session.active().and_then(|d| d.doc.timeline.as_ref()).map(|timeline| timeline.current);
    json!({"open": panel_docking::is_checked(app, PANEL), "playing": playing(app), "frame": frame})
}

/// `ui.inspect`'s `timeline`: whether the panel is open and whether the active document's timeline plays.
pub(super) fn inspect(app: &PhotocraftApp) -> Value {
    json!({"open": panel_docking::is_checked(app, PANEL), "playing": playing(app)})
}
