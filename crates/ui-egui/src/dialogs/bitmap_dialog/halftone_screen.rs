//! Halftone Screen (#28996): the dialog the reference application opens when the Bitmap dialog is confirmed with
//! Halftone Screen… as its method. Frequency (in lines/inch or lines/centimeter), Angle and Shape, OK and Cancel; it
//! opens on the Frequency field. The Load… and Save… buttons of the reference dialog are not measured and left out.
//!
//! It is no command's form. The Bitmap dialog's OK is parked here ([`open`]) with the parameters it built, and OK
//! in this dialog finishes that conversion with the three values typed here: one `image.mode.bitmap` run, one
//! history state, one recorded step. Cancel or Escape ends the conversion; the Bitmap dialog does not come back.
//! The three values and the Frequency unit are remembered at a successful OK, for every document
//! ([`last_used`]); the Bitmap dialog carries them as fields without rows, so its preview shows the screen OK
//! would make.
//!
//! The dialog has a key of its own, so `ui.inspect`, `ui.dialog.set` and `ui.dialog.confirm` drive it like the other
//! parameter dialogs. `image.mode.bitmap` itself takes `frequency`, `angle` and `shape` as before and asks nothing.

use craft::ui::contract::Bind;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, NumberUnit, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::UnitKind;
use craft::ui::runtime::memory::{SaveKey, saved_value, set_saved_value};
use photocraft_doc::DocId;
use serde_json::{Value, json};

use super::{CM, COMMAND, FREQUENCY, SHAPES};
use crate::PhotocraftApp;
use crate::dialogs::{filter_dialog, params};

/// The dialog's key.
pub(crate) const KEY: &str = "image.mode.bitmap.halftoneScreen";
pub(super) const FREQUENCY_KEY: &str = "frequency";
pub(super) const ANGLE_KEY: &str = "angle";
pub(super) const SHAPE_KEY: &str = "shape";
const UNIT_KEY: &str = "frequency.unit";

/// PhotoCraft's settings before any were confirmed: 53 lines/inch, 45 degrees, Round.
pub(super) const FACTORY: (f64, f64, &str) = (53.0, 45.0, "round");

/// Whether `key` is the Halftone Screen dialog's.
pub(crate) fn owns(key: &str) -> bool {
    key == KEY
}

/// Whether a confirmed Bitmap dialog with `params` asks for the screen here before it converts.
pub(crate) fn asks(command: &str, params: &Value) -> bool {
    command == COMMAND && params.get("method").and_then(Value::as_str) == Some("halftone")
}

/// The three rows.
fn rows() -> Vec<Param> {
    let shapes = SHAPES.iter().map(|(id, label)| (id.to_string(), tl!(label).into())).collect();
    vec![
        Param::number_with_units(
            FREQUENCY_KEY,
            tl!("Frequency:"),
            FACTORY.0,
            1.0,
            3,
            vec![
                NumberUnit::new("lpi", UnitKind::LinesPerInch, tl!("Lines/Inch"), 1.0),
                NumberUnit::new("lpcm", UnitKind::LinesPerCentimetre, tl!("Lines/Centimeter"), CM),
            ],
        )
        .bounds(Some(FREQUENCY.0), Some(FREQUENCY.1)),
        Param::new(ANGLE_KEY, tl!("Angle:"), ParamKind::angle(FACTORY.1)),
        Param::new(SHAPE_KEY, tl!("Shape:"), ParamKind::choice(shapes, Some(FACTORY.2.to_string()))),
    ]
}

/// The dialog: it opens on its first field, Frequency, as the reference application's does.
fn build() -> impl for<'b> Fn(&'b mut DialogFields) -> ParamDialog<'b> + Send + 'static {
    // Bound, so automation reads and confirms the values typed, and the rows show the ones it sets.
    |fields: &mut DialogFields| ParamDialog::new(KEY, tl!("Halftone Screen"), rows()).values(Bind::bound(fields)).opens_on_field(true)
}

fn memory_key() -> SaveKey {
    SaveKey::named(params::memory_scope(KEY))
}

/// The frequency (lines/inch), angle and shape of the last successful OK, else [`FACTORY`]. A remembered value the
/// command would refuse is not used.
pub(super) fn last_used(ctx: &egui::Context) -> (f64, f64, String) {
    let saved = saved_value::<Option<DialogFields>>(ctx, &memory_key()).unwrap_or_default();
    let frequency = saved.number(FREQUENCY_KEY).filter(|v| (FREQUENCY.0..=FREQUENCY.1).contains(v)).unwrap_or(FACTORY.0);
    let angle = saved.number(ANGLE_KEY).filter(|v| (-180.0..=180.0).contains(v)).unwrap_or(FACTORY.1);
    let shape = saved.text(SHAPE_KEY).filter(|shape| SHAPES.iter().any(|(id, _)| id == shape)).unwrap_or(FACTORY.2);
    (frequency, angle, shape.to_owned())
}

/// A frequency (lines/inch) of a step's or dialog's `params` the command uses as it is: within the bounds of the row.
pub(super) fn valid_frequency(params: &Value) -> Option<f64> {
    params.get(FREQUENCY_KEY).and_then(Value::as_f64).filter(|v| (FREQUENCY.0..=FREQUENCY.1).contains(v))
}

/// An angle of `params` the command accepts: -180 to 180 degrees.
pub(super) fn valid_angle(params: &Value) -> Option<f64> {
    params.get(ANGLE_KEY).and_then(Value::as_f64).filter(|v| (-180.0..=180.0).contains(v))
}

/// A shape of `params` the command knows: one of [`SHAPES`].
pub(super) fn valid_shape(params: &Value) -> Option<&str> {
    params.get(SHAPE_KEY).and_then(Value::as_str).filter(|shape| SHAPES.iter().any(|(id, _)| id == shape))
}

/// What the confirmed Bitmap dialog goes on with at OK here.
#[derive(Clone)]
pub(crate) enum Then {
    /// The conversion, as a step of the paused action `token` names when there is one.
    Convert(Option<u64>),
    /// The Record Again of the step whose editor the Bitmap dialog was.
    RecordAgain,
}

/// The confirmed Bitmap dialog, kept while this dialog is open.
#[derive(Clone)]
struct Parked {
    result: ParamResult,
    params: Value,
    captured: Value,
    then: Then,
    document: Option<DocId>,
}

fn parked_id() -> egui::Id {
    egui::Id::unique("photocraft.bitmap.halftoneScreen.parked")
}

fn take_parked(ctx: &egui::Context) -> Option<Parked> {
    ctx.data_mut(|data| data.remove_temp::<Option<Parked>>(parked_id())).flatten()
}

/// The command's refusal for this document (a mode it cannot convert), if any: what the second OK would say.
pub(crate) fn refused(app: &PhotocraftApp) -> Result<(), String> {
    let spec = photocraft_engine::commands::find(COMMAND).ok_or("the Bitmap command is not installed")?;
    (spec.enabled)(&app.session)?;
    Ok(())
}

/// The open Halftone Screen dialog, if any.
pub(crate) fn waiting(app: &PhotocraftApp) -> Option<craft::ui::dialog::DialogId> {
    app.framework.dialogs.open_dialogs().into_iter().find(|open| open.key.as_deref() == Some(KEY)).map(|open| open.id)
}

/// A Bitmap dialog confirmed while a screen is still asked for, with any method, ends the waiting conversion first: a
/// playing action stops at its step, a Record Again keeps its step, and the dialog closes. The Bitmap dialog's id is the
/// same for every opening, so the later dialog would otherwise take over the earlier one's action or editor.
pub(crate) fn supersede(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some(parked) = take_parked(ctx) else { return };
    // The later Bitmap dialog's live preview is on the canvas: ending the earlier conversion leaves it alone.
    let preview = app.filter_preview.take();
    release(app, &parked);
    if let Some(open) = waiting(app) {
        let _ = crate::dialogs::cancel(app, ctx, open);
    }
    app.filter_preview = preview;
}

/// Keeps the screen of a conversion that ran: for every document, and the next opening's.
pub(crate) fn remember(ctx: &egui::Context, fields: &DialogFields) {
    set_saved_value::<Option<DialogFields>>(ctx, &memory_key(), Some(ParamDialog::remembered(&rows(), fields)));
}

/// Opens the dialog for the Bitmap dialog confirmed with `result`: `params` are the command parameters that dialog
/// built and `captured` its per-open state. The fields open with the values the Bitmap dialog carried (the last used
/// ones, or a recorded step's in its editor) and the unit of the last OK.
pub(crate) fn open(app: &mut PhotocraftApp, result: ParamResult, params: Value, captured: Value, then: Then) -> Result<Value, String> {
    let ctx = app.ctx().clone();
    // What the command would refuse at the second OK (a mode it cannot convert) is said at this one, before the screen is
    // asked for.
    // The Bitmap dialog is gone, and so is its preview: this dialog has none.
    app.filter_preview = None;
    refused(app)?;
    let (frequency, angle, shape) = last_used(&ctx);
    let mut fields = DialogFields::new();
    // A value the command would refuse or clamp (a hand-made or imported step's) is not carried: the last used one is.
    fields.set(FREQUENCY_KEY, FieldValue::Number(valid_frequency(&params).unwrap_or(frequency)));
    fields.set(ANGLE_KEY, FieldValue::Number(valid_angle(&params).unwrap_or(angle)));
    fields.set(SHAPE_KEY, FieldValue::Text(valid_shape(&params).map_or(shape, str::to_owned)));
    let saved = saved_value::<Option<DialogFields>>(&ctx, &memory_key()).unwrap_or_default();
    if let Some(unit) = saved.text(UNIT_KEY).filter(|unit| matches!(*unit, "lpi" | "lpcm")) {
        fields.set(UNIT_KEY, FieldValue::Text(unit.to_owned()));
    }
    let document = app.session.active().map(|st| st.doc.id);
    // A conversion still waiting here (a script confirmed another Bitmap dialog meanwhile) ends: this one takes its place.
    if let Some(superseded) = take_parked(&ctx) {
        release(app, &superseded);
    }
    ctx.data_mut(|data| data.insert_temp(parked_id(), Some(Parked { result, params, captured, then, document })));
    let id = params::open_param_unsaved(app, KEY, fields, json!({"document": document.map(|id| id.0)}), build());
    Ok(crate::menus::invoke::dialog_reply(id))
}

/// The document the dialog is about: it closes with it.
pub(crate) fn document(captured: &Value) -> Option<DocId> {
    captured.get("document").and_then(Value::as_u64).map(DocId)
}

/// Ends what the parked Bitmap dialog was part of without running it: a playing action stops at its step, and a
/// Record Again keeps its step.
fn release(app: &mut PhotocraftApp, parked: &Parked) {
    match parked.then {
        Then::Convert(Some(token)) => crate::actions::stopped(app, token),
        Then::Convert(None) => {}
        Then::RecordAgain => crate::actions::record_again::cancel(app, parked.result.id),
    }
}

/// Cancel or Escape: the conversion ends here. The document and its history are as they were, and the Bitmap dialog
/// does not reopen.
pub(crate) fn cancel(app: &mut PhotocraftApp, ctx: &egui::Context, dialog: craft::ui::dialog::DialogId) {
    // A dialog that is open again under the same id belongs to a later conversion, which keeps what it parked.
    if app.framework.dialogs.stack().contains(dialog) {
        return;
    }
    if let Some(parked) = take_parked(ctx) {
        release(app, &parked);
    }
}

/// OK: the parked conversion with the screen confirmed here.
pub(crate) fn run(app: &mut PhotocraftApp, ctx: &egui::Context, result: ParamResult) {
    let Some(parked) = take_parked(ctx) else {
        crate::dialogs::alerts::report_error(app, "the Halftone Screen dialog has no Bitmap conversion to finish");
        return;
    };
    if let Err(error) = finish(app, ctx, parked, &result) {
        // The status and the notice say it in the interface language; the command's own error stays English.
        crate::notices::error(app, crate::app::refusal_status(&error));
    }
}

fn finish(app: &mut PhotocraftApp, ctx: &egui::Context, mut parked: Parked, result: &ParamResult) -> Result<Value, String> {
    // The Bitmap dialog was confirmed on one document: never convert another one that became active since.
    if app.session.active().map(|st| st.doc.id) != parked.document {
        release(app, &parked);
        return Err("the document the Bitmap dialog was confirmed on is no longer the active one".into());
    }
    // The unit is not a command parameter; it goes along with the values for what is remembered after the run.
    if let Some(unit) = result.fields.get(UNIT_KEY).cloned() {
        parked.result.fields.set(UNIT_KEY, unit);
    }
    let screen = [FREQUENCY_KEY, ANGLE_KEY, SHAPE_KEY].map(|key| (key, result.fields.get(key).cloned()));
    let Some(object) = parked.params.as_object_mut() else {
        release(app, &parked);
        return Err("the Bitmap dialog left no parameters".into());
    };
    for (key, value) in screen {
        let Some(value) = value else { continue };
        match &value {
            FieldValue::Number(number) => object.insert(key.to_owned(), json!(number)),
            FieldValue::Text(text) => object.insert(key.to_owned(), json!(text)),
            _ => continue,
        };
        // The Bitmap dialog's own values follow, for what reads them after the run.
        parked.result.fields.set(key, value);
    }
    match parked.then {
        Then::RecordAgain => crate::actions::record_again::confirm(app, parked.result.id, COMMAND, parked.params),
        // The screen is remembered by `filter_dialog::finish` once the conversion ran, before a playing action resumes.
        Then::Convert(token) => filter_dialog::finish(app, ctx, COMMAND, parked.params, &parked.captured, &parked.result, token),
    }
}
