//! Go to Frame: the Timeline's dialog that moves the playhead to a typed frame. A double-click on the panel's frame
//! readout and the panel menu open it. Frames count from 1, as the readout shows them.

use craft::ui::contract::Bind;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::focus::Initial;
use serde_json::json;

use crate::PhotocraftApp;

const KEY: &str = "timeline.goToFrame";
const FRAME: &str = "frame";

/// Whether the dialog can open: the active document has a timeline, and no job runs that a moved playhead would spoil.
pub(crate) fn available(app: &PhotocraftApp) -> bool {
    app.session.is_enabled("timeline.setFrame") && app.session.active_job().is_none()
}

/// Opens the dialog on the playhead's frame, selected to be typed over. `None` when it is not [`available`].
pub(crate) fn open(app: &mut PhotocraftApp) -> Option<DialogId> {
    if !available(app) {
        return None;
    }
    let state = app.session.active()?;
    let timeline = state.doc.timeline.as_ref()?;
    let (current, last) = ((timeline.current + 1) as f64, timeline.duration.max(1) as f64);
    // OK is refused when another document became the active one (`check_frame_document`).
    let captured = json!({ "frameDocument": state.doc.id.0 });
    let rows = vec![Param::new(FRAME, tl!("Frame"), ParamKind::number(Some(1.0), Some(last), current, 1.0, 0)).numeric_only().clamp_quietly()];
    let fields = DialogFields::from_pairs([(FRAME, FieldValue::Number(current))]);
    Some(crate::dialogs::params::open_param_unsaved(app, KEY, fields, captured, move |fields| {
        ParamDialog::new(KEY, tl!("Go to Frame"), rows.clone()).values(Bind::bound(fields)).shaped(|dialog| dialog.initial_focus(Initial::Field))
    }))
}

/// Whether the parameter dialog `key` is this one (its `ParamFamily` row).
pub(crate) fn owns(key: &str) -> bool {
    key == KEY
}

/// OK: stops playback, which would pull the playhead back, and moves the playhead.
pub(crate) fn run(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    let Some(frame) = result.fields.number(FRAME) else { return };
    super::timeline_ui::stop(app);
    if let Err(error) = app.run("timeline.setFrame", json!({ "frame": (frame.round() as u64).saturating_sub(1) })) {
        crate::notices::error(app, error.to_string());
    }
}
