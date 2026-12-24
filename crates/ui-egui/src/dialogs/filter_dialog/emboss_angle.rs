//! Filter › Stylize › Emboss's Angle row (#29756): a dial over one turn beside a field that takes whole degrees from
//! -360 to 360. The framework's angle row with that range points its dial at the closest angle to the current one, so a
//! click could give 225 for -135, or 360 for 0, which Emboss draws as 180. Here a click always gives -180 to 180.

use craft::behavior::NumberCodec;
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft::ui::dialog::Alert;
use craft::ui::layout_components::Row;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamWords};
use craft::ui::runtime::env::{Env, Label, UnitKind};
use craft::ui::text::{NumberField, RangeAlert};
use craft::ui::value_drag::AngleDial;

use crate::PhotocraftApp;

const KEY: &str = "angle";

/// The Angle row labelled `label`, over the schema's `min` to `max`.
pub(super) fn param(label: Label, min: f64, max: f64, default: f64) -> Param {
    Param::custom(KEY, label.clone(), move |ui, fields, cx| {
        let value = fields.number(KEY).filter(|v| v.is_finite()).unwrap_or(default).clamp(min, max);
        let field_name = Env::of(ui).words::<ParamWords>().angle_field.fill(&[("name", label.as_str())]);
        let row = Row::new().show(ui, |ui, _| {
            let dial = AngleDial::new(Bind::given(one_turn(value)).reset(one_turn(default))).label(label.clone()).id_salt("dial").show(ui);
            cx.gesture(&dial.events);
            let codec = NumberCodec::new(Env::of(ui).units().reader(Some(UnitKind::Degrees)), 0);
            let field = NumberField::new(field_name.clone(), Bind::given(Some(value)).reset(Some(default)))
                .codec(codec)
                .range(min..=max)
                .commit_decimals(0)
                .id_salt("field")
                .show(ui);
            cx.gesture(&field.edit.events);
            cx.unparsed(field.edit.unparsed);
            if let Some(alert) = field.out_of_range.clone() {
                ui.ctx().data_mut(|d| d.insert_temp(alert_id(), Some((alert, Env::of(ui)))));
                // The Enter that left the field raises the alert and does not also confirm Emboss.
                cx.unparsed(true);
            }
            if let Some(v) = dial.value().copied().or(field.edit.value().copied().flatten()) {
                fields.set(KEY, v);
            }
        });
        row.output
    })
    .opens_with(default)
    .on_set(set)
}

/// `angle` as the dial shows it: the same direction within half a turn.
fn one_turn(angle: f64) -> f64 {
    if angle > 180.0 {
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

/// Where the Angle field leaves its range alert for [`show_alert`].
fn alert_id() -> egui::Id {
    egui::Id::unique("pc-emboss-angle-alert")
}

/// Opens the Angle field's range alert, titled as the dialog.
pub(crate) fn show_alert(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some((alert, env)) = ctx.data_mut(|d| d.remove_temp::<Option<(RangeAlert, Env)>>(alert_id())).flatten() else { return };
    let _ = crate::dialogs::alerts::show(app, Alert::range(tl!("Emboss"), &alert, &env));
}
