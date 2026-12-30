//! Emboss and Motion Blur's Angle row (#29756, #31149): a dial over one turn beside a field that takes whole degrees from
//! -360 to 360. The framework's angle row with that range points its dial at the closest angle to the current one, so a
//! click could give 225 for -135, or 360 for 0, which Emboss draws as 180. Here a click always gives -180 to 180.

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
const KEY: &str = "angle";

/// The Angle row labelled `label`, over the schema's `min` to `max`.
pub(super) fn param(label: Label, min: f64, max: f64, default: f64, motion_blur: bool) -> Param {
    Param::custom(KEY, label.clone(), move |ui, fields, cx| {
        let value = fields.number(KEY).filter(|v| v.is_finite()).unwrap_or(default).clamp(min, max);
        let field_name = Env::of(ui).words::<ParamWords>().angle_field.fill(&[("name", label.as_str())]);
        let session = text_session(ui, fields);
        let row = Row::new().show(ui, |ui, _| {
            let direction = |angle| one_turn(angle, motion_blur);
            let dial = AngleDial::new(Bind::given(direction(value)).reset(direction(default))).label(label.clone()).id_salt("dial").show(ui);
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
                ui.ctx().data_mut(|d| d.insert_temp(alert_id(), Some((alert, Env::of(ui), motion_blur))));
                // The Enter that left the field raises the alert and does not also confirm the filter.
                cx.unparsed(true);
            }
            if let Some(v) = dial.value().copied().or(field.edit.value().copied().flatten()) {
                fields.set(KEY, v);
                ui.ctx().data_mut(|d| d.get_temp_mut_or_default::<TextSession>(session_id()).left = Some(fields.clone()));
            }
        });
        row.output
    })
    .opens_with(default)
    .on_set(set)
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

/// The direction within half a turn. Emboss alone draws a whole turn as 180.
fn one_turn(angle: f64, motion_blur: bool) -> f64 {
    if !motion_blur && angle.abs() == 360.0 {
        180.0
    } else if angle > 180.0 {
        angle - 360.0
    } else if angle < -180.0 {
        angle + 360.0
    } else {
        angle
    }
}

/// A value set from outside the row, by a script, is refused past the range, as the framework's angle row does.
fn set(fields: &mut DialogFields, key: &str, value: serde_json::Value) -> Result<(), String> {
    let angle = value.as_f64().filter(|v| (-360.0..=360.0).contains(v)).ok_or_else(|| format!("{key} takes a number from -360 to 360"))?;
    fields.set(key, FieldValue::Number(angle));
    Ok(())
}

/// The last confirmed Angle for this filter or its New Filter Layer dialog.
pub(super) fn remembered(ctx: &egui::Context, command: &str) -> Option<f64> {
    let key = SaveKey::named(crate::dialogs::params::memory_scope(command));
    MemoryStage::peek_saved::<Option<DialogFields>>(ctx, &key)?.number(KEY).filter(|v| (-360.0..=360.0).contains(v))
}

/// Keep the custom row beside the form's other saved values.
pub(super) fn remember(ctx: &egui::Context, command: &str, angle: f64) {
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
    let Some((mut alert, env, motion_blur)) = ctx.data_mut(|d| d.remove_temp::<Option<(RangeAlert, Env, bool)>>(alert_id())).flatten() else { return };
    let title = if motion_blur {
        // Motion Blur's range messages give plain limits (#31157).
        alert.unit_kind = None;
        tl!("Motion Blur")
    } else {
        tl!("Emboss")
    };
    let _ = crate::dialogs::alerts::show(app, Alert::range(title, &alert, &env));
}
