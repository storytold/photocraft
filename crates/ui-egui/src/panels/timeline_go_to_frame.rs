//! Go to Frame: the Timeline's dialog that moves the playhead to a typed frame. A double-click on the panel's frame
//! readout and the panel menu open it. Frames count from 1, as the readout shows them.

use craft::ui::contract::Bind;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::access::{Politeness, announce};
use craft::ui::runtime::env::Label;
use craft::ui::runtime::focus::Initial;
use photocraft_doc::{DocId, Timeline};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::params;

pub(crate) const KEY: &str = "timeline.goToFrame";
const FRAME: &str = "frame";

fn timeline(app: &PhotocraftApp) -> Option<&Timeline> {
    app.session.active()?.doc.timeline.as_ref()
}

/// Why the playhead cannot be moved now: there is no timeline, or a job runs whose result a moved playhead would discard.
fn refusal(app: &PhotocraftApp) -> Option<String> {
    let job = || app.session.active_job().map(|_| tl!("Wait until the running job has finished, then go to the frame.").to_owned());
    app.session.disabled_reason("timeline.setFrame").map(|why| tl!(why.as_str()).to_owned()).or_else(job)
}

/// Whether the dialog can open now.
pub(crate) fn available(app: &PhotocraftApp) -> bool {
    refusal(app).is_none() && !app.dialog_open()
}

/// Opens the dialog on the playhead's frame, selected to be typed over, or says why it cannot.
pub(crate) fn open(app: &mut PhotocraftApp) {
    let dialog = || app.dialog_open().then(|| tl!("Close the open dialog first.").to_owned());
    if let Some(reason) = refusal(app).or_else(dialog) {
        crate::notices::error(app, reason);
        return;
    }
    let Some((document, timeline)) = app.session.active().and_then(|state| Some((state.doc.id.0, state.doc.timeline.as_ref()?))) else { return };
    let (current, last) = ((timeline.current + 1) as f64, timeline.duration.max(1) as f64);
    // `frameDocument`: OK is refused when another document became the active one (`check_frame_document`).
    let captured = json!({ "frameDocument": document, "duration": timeline.duration });
    let rows = vec![Param::new(FRAME, tl!("Frame"), ParamKind::number(Some(1.0), Some(last), current, 1.0, 0)).numeric_only().whole_only().clamp_quietly()];
    let fields = DialogFields::from_pairs([(FRAME, FieldValue::Number(current))]);
    params::open_param_unsaved(app, KEY, fields, captured, move |fields| {
        ParamDialog::new(KEY, tl!("Go to Frame"), rows.clone()).values(Bind::bound(fields)).shaped(|dialog| dialog.initial_focus(Initial::Field))
    });
}

/// Whether the parameter dialog `key` is this one (its `ParamFamily` row).
pub(crate) fn owns(key: &str) -> bool {
    key == KEY
}

/// The document the dialog is about: it closes with it.
pub(crate) fn document(captured: &Value) -> Option<DocId> {
    captured.get("frameDocument").and_then(Value::as_u64).map(DocId)
}

/// Refuses OK while the playhead cannot be moved, and when the timeline no longer has the length the number was held to.
pub(crate) fn check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    if let Some(reason) = refusal(app) {
        return Err(Label::from(reason));
    }
    let opened = params::captured(app, &result.key).get("duration").and_then(Value::as_u64);
    if timeline(app).map(|timeline| timeline.duration as u64) != opened {
        return Err(Label::from(tl!("The length of the timeline changed. Open Go to Frame again.")));
    }
    Ok(())
}

/// The command OK runs for the typed frame; its frames count from 0.
pub(crate) fn command(frame: f64) -> (&'static str, Value) {
    ("timeline.setFrame", json!({ "frame": (frame.round().max(1.0) as u64) - 1 }))
}

/// OK: moves the playhead, then stops playback, which would pull it back.
pub(crate) fn run(app: &mut PhotocraftApp, ctx: &egui::Context, result: ParamResult) {
    let Some(frame) = result.fields.number(FRAME) else { return };
    let (id, params) = command(frame);
    let here = timeline(app).is_some_and(|timeline| params["frame"] == timeline.current);
    // On the same frame only playback has something to stop.
    if !here || app.ui.timeline.playing() {
        if let Err(error) = app.run(id, params) {
            crate::notices::error(app, error.to_string());
            return;
        }
        super::timeline_ui::stop(app);
    }
    if let Some(timeline) = timeline(app) {
        announce(ctx, super::timeline_ui::frame_readout(timeline.current, timeline.duration), Politeness::Polite);
    }
}
