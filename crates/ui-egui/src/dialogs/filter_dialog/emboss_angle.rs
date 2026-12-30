//! The Angle row of Filter › Stylize › Emboss (#29756) and Oil Paint (#31306): a dial over one turn beside a field that takes whole degrees from
//! -360 to 360. The framework's angle row with that range points its dial at the closest angle to the current one, so a
//! click could give 225 for -135, or 360 for 0, which Emboss draws as 180 and Oil Paint as 0. Here a click always gives -180 to 180.

use craft::behavior::NumberCodec;
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft::ui::dialog::Alert;
use craft::ui::layout_components::Row;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamWords};
use craft::ui::runtime::env::{Env, Label, UnitKind};
use craft::ui::runtime::memory::{MemoryStage, SaveKey, saved_value, set_saved_value};
use craft::ui::text::{NumberField, RangeAlert};
use craft::ui::value_drag::AngleDial;

use crate::PhotocraftApp;

pub(super) const COMMAND: &str = "filter.stylize.emboss";
const OIL_PAINT: &str = "filter.stylize.oilPaint";
const KEY: &str = "angle";

/// Whether the filter `command` has this Angle row.
pub(super) fn draws(command: &str) -> bool {
    matches!(command, COMMAND | OIL_PAINT)
}

/// A smart filter or filter layer made before Oil Paint's Angle was whole can hold a fraction. `command`'s editor opens on
/// the nearest whole degree, so its field, preview and OK agree. Cancel leaves the filter as it was.
pub(super) fn open_whole(command: &str, opening: &mut DialogFields) {
    if command == OIL_PAINT
        && let Some(angle) = opening.number(KEY)
    {
        opening.set(KEY, angle.round());
    }
}

/// The Angle row of `command` labelled `label`, over the schema's `min` to `max`.
pub(super) fn param(command: &str, label: Label, min: f64, max: f64, default: f64) -> Param {
    let emboss = command == COMMAND;
    // The direction a whole turn either way is drawn in.
    let whole_turn = if emboss { 180.0 } else { 0.0 };
    Param::custom(KEY, label.clone(), move |ui, fields, cx| {
        let value = fields.number(KEY).filter(|v| v.is_finite()).unwrap_or(default).clamp(min, max);
        let field_name = Env::of(ui).words::<ParamWords>().angle_field.fill(&[("name", label.as_str())]);
        let session = text_session(ui, fields);
        let row = Row::new().show(ui, |ui, _| {
            let dial =
                AngleDial::new(Bind::given(one_turn(value, whole_turn)).reset(one_turn(default, whole_turn))).label(label.clone()).id_salt("dial").show(ui);
            cx.gesture(&dial.events);
            let codec = NumberCodec::new(Env::of(ui).units().reader(Some(UnitKind::Degrees)), 0);
            let field = NumberField::new(field_name.clone(), Bind::given(Some(value)).reset(Some(default)))
                .codec(codec)
                .range(min..=max)
                .commit_decimals(0)
                .edit_target(session)
                .id_salt("field")
                .show(ui);
            cx.gesture(&field.edit.events);
            cx.unparsed(field.edit.unparsed);
            if let Some(alert) = field.out_of_range.clone() {
                ui.ctx().data_mut(|d| d.insert_temp(alert_id(), Some((emboss, alert, Env::of(ui)))));
                // The Enter that left the field raises the alert and does not also confirm the dialog.
                cx.unparsed(true);
            }
            if let Some(v) = dial.value().copied().or(field.edit.value().copied().flatten()) {
                fields.set(KEY, if emboss { v } else { v.round() });
                ui.ctx().data_mut(|d| d.get_temp_mut_or_default::<TextSession>(session_id()).left = Some(fields.clone()));
            }
        });
        row.output
    })
    .opens_with(default)
    .on_set(if emboss { |fields, key, value| set(fields, key, value, true) } else { |fields, key, value| set(fields, key, value, false) })
}

/// The dialog's values as the row last left them, and how often they changed outside it.
#[derive(Clone, Default)]
struct TextSession {
    left: Option<DialogFields>,
    outside: u64,
}

fn session_id() -> egui::Id {
    egui::Id::unique("pc-emboss-angle-session")
}

/// The field's edit target: another one once the values changed outside the row, by the dialog's Undo or Redo too, so
/// the field's own Undo can't step through text typed before that.
fn text_session(ui: &egui::Ui, fields: &DialogFields) -> u64 {
    ui.ctx().data_mut(|d| {
        let session = d.get_temp_mut_or_default::<TextSession>(session_id());
        if session.left.as_ref() != Some(fields) {
            session.left = Some(fields.clone());
            session.outside += 1;
        }
        session.outside
    })
}

/// `angle` as the dial shows it: the direction the filter draws, within half a turn. A whole turn either way is `whole_turn`.
fn one_turn(angle: f64, whole_turn: f64) -> f64 {
    if angle.abs() == 360.0 {
        whole_turn
    } else if angle > 180.0 {
        angle - 360.0
    } else if angle < -180.0 {
        angle + 360.0
    } else {
        angle
    }
}

/// Scripted field edits follow the filter's Angle contract.
fn set(fields: &mut DialogFields, key: &str, value: serde_json::Value, emboss: bool) -> Result<(), String> {
    let angle = value.as_f64().filter(|v| (-360.0..=360.0).contains(v) && (emboss || v.fract() == 0.0)).ok_or_else(|| {
        let kind = if emboss { "a number" } else { "a whole number" };
        format!("{key} takes {kind} from -360 to 360")
    })?;
    fields.set(key, FieldValue::Number(angle));
    Ok(())
}

/// The Angle of the last confirmed dialog `command` (Emboss, Oil Paint or a New Filter Layer of one), which that dialog opens with.
pub(super) fn remembered(ctx: &egui::Context, command: &str) -> Option<f64> {
    let key = SaveKey::named(crate::dialogs::params::memory_scope(command));
    let angle = MemoryStage::peek_saved::<Option<DialogFields>>(ctx, &key)?.number(KEY).filter(|v| (-360.0..=360.0).contains(v))?;
    Some(if super::filter_of(command) == OIL_PAINT { angle.round() } else { angle })
}

/// Keeps the Angle of a confirmed dialog `command` beside the dialog's other saved values: the framework's memory leaves out the
/// rows an app draws.
pub(super) fn remember(ctx: &egui::Context, command: &str, fields: &DialogFields) {
    let Some(angle) = fields.number(KEY) else { return };
    let key = SaveKey::named(crate::dialogs::params::memory_scope(command));
    let mut saved = saved_value::<Option<DialogFields>>(ctx, &key).unwrap_or_default();
    saved.set(KEY, angle);
    set_saved_value::<Option<DialogFields>>(ctx, &key, Some(saved));
}

/// Where the Angle field leaves its range alert for [`show_alert`].
fn alert_id() -> egui::Id {
    egui::Id::unique("pc-emboss-angle-alert")
}

/// Opens the Angle field's range alert, titled as the dialog.
pub(crate) fn show_alert(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some((emboss, alert, env)) = ctx.data_mut(|d| d.remove_temp::<Option<(bool, RangeAlert, Env)>>(alert_id())).flatten() else { return };
    let title = if emboss { tl!("Emboss") } else { tl!("Oil Paint") };
    let _ = crate::dialogs::alerts::show(app, Alert::range(title, &alert, &env));
}
