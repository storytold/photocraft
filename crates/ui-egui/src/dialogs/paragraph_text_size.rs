//! Paragraph Text Size: Alt+drag with the Type tool sizes the new paragraph box in a hosted
//! parameter dialog instead of committing the drag (#12044). Width and Height open in document
//! pixels with the size of the rectangle the drag drew, rounded to one decimal (99.5), from the press point as
//! its centre or its corner, as the tool's `box_drag` decides (#29444). The box keeps that
//! rectangle's top-left, also when the size is changed here. OK runs the same `type.create` a plain
//! drag does, so the placeholder text lands selected exactly as it does there; Cancel closes the
//! dialog and creates nothing.
//!
//! The arrow keys step a field by 100 from the value as it is, by 1000 with Shift, and stop at 0
//! (#29457). Both fields take 0 to 300000 px and say so in an alert when a typed value is past that range or
//! is not a number (#29450); [`size_row`] has the rule for each case. While a field still holds
//! an entry that is not a number, `ui.dialog.confirm` is refused by [`check`] and names the field.
//! There is no unit menu. The engine still refuses a box it cannot make (a size of 0), with one
//! measured exception (#29454): with the Horizontal Type tool, a 0 in Width or Height (the other
//! side not negative) makes point text at the drag's release point instead of a box, when the drag
//! went down and to the right; every other size still goes to `type.create` as a box. A drag
//! upwards or to the left of its start keeps today's rule whatever the size (the box is the
//! rectangle between the two points, a 0 is refused), and Cancel beyond closing the dialog is not
//! specified.
//!
//! The Vertical Type Mask tool reuses this dialog (#12090).
//!
//! The Vertical Type and Horizontal Type Mask tools (#29448) open it as the Type tool does, but only
//! for a drag right and down: up or to the left is not measured for them and makes the plain box.
//!
//! The dialog is a hosted parameter dialog with a key of its own, so `ui.inspect`, `ui.dialog.set`
//! and `ui.dialog.confirm` drive it like the other parameter dialogs. The rectangle's
//! top-left, the drag's release point (where point text is placed), the document it was made in
//! and the tool, type
//! options and placeholder preference the new layer is built from are not fields: they are the
//! family's captured value, read by [`run`]. The last of those is taken when the dialog opens rather
//! than at OK, because the reference application's dialog is modal — the layer keeps what was active
//! at the drag (#12044).

use std::ops::RangeInclusive;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use craft::behavior::{EditEvent, NumberCodec};
use craft::ui::contract::{Bind, Props as _, Show as _};
use craft::ui::dialog::{Alert, DialogId};
use craft::ui::patterns::form_dialogs::{CustomContext, DialogFields, FieldValue, Param, ParamDialog, ParamResult};
use craft::ui::runtime::env::{Env, Label, UnitKind};
use craft::ui::text::{NumberField, RangeAlert};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::params;

/// The dialog family's key. The dialog sizes the box for a `type.create`, but it is not that
/// command's own form, so it carries a key of its own and never routes the plain parameter form.
const KEY: &str = "type.paragraphTextSize";
const WIDTH: &str = "width";
const HEIGHT: &str = "height";
/// What Width and Height take, in document pixels (#29450).
const SIZE_PX: RangeInclusive<f64> = 0.0..=300_000.0;
/// What a size field reads text that is no number as. It is past [`SIZE_PX`], so leaving the field reports it. The form
/// holds OK only for text that has no reading at all, so a field that is still being edited over such text records
/// that in the dialog's fields ([`unreadable_key`]) and [`check`] refuses OK while it is set.
const NOT_A_NUMBER: f64 = f64::MIN;

/// Whether `key` is the Paragraph Text Size dialog's.
pub fn owns(key: &str) -> bool {
    key == KEY
}

/// The two rows, Width and Height in document pixels, opening at the size of the rectangle the drag drew.
fn build(w: f64, h: f64) -> impl for<'b> Fn(&'b mut DialogFields) -> ParamDialog<'b> + Send + 'static {
    move |fields: &mut DialogFields| {
        let rows = vec![size_row(WIDTH, tl!("Width"), w), size_row(HEIGHT, tl!("Height"), h)];
        // Bound, so automation reads and confirms the sizes typed, and the rows show the ones it sets.
        ParamDialog::new(KEY, tl!("Paragraph Text Size"), rows).values(Bind::bound(fields))
    }
}

/// A Width or Height row opening at `opening`. One decimal shows a dragged half pixel (99.5) as such.
fn size_row(key: &'static str, label: impl Into<Label>, opening: f64) -> Param {
    let label = label.into();
    let name = label.clone();
    Param::custom(key, label, move |ui, fields, cx| size_field(ui, fields, cx, key, &name, opening)).opens_with(FieldValue::Number(opening)).on_set(set_size)
}

/// The number field of a size row, with the reference application's checks (#29450). They run when the field is left
/// or Enter commits it, and each one that fails leaves an alert for [`take_alert`] and keeps the dialog open:
/// a number past [`SIZE_PX`] takes the closest end; text that is no number puts the value from before the edit back;
/// so does the wrong decimal mark under a decimal comma; `50%` keeps the 50; an emptied field shows the range alert
/// and keeps its value. An arrow key adds or takes away 100 from the value as it is, 1000 with Shift (#29457), and stops
/// at the range's ends.
fn size_field(ui: &mut egui::Ui, fields: &mut DialogFields, cx: &mut CustomContext, key: &str, name: &Label, opening: f64) -> egui::Response {
    let env = Env::of(ui);
    let stored = fields.number(key).filter(|v| v.is_finite()).unwrap_or(opening);
    let reader = env.units().reader(None);
    let comma = reader.decimal_separator() == ',';
    // The codec reports any text it only reads the start of as one kind of invalid entry, so the pass that commits it
    // notes here whether that text was a plain percentage, the one kind that keeps its number.
    let percent = Arc::new(AtomicBool::new(false));
    // Whether a pass read the entry as [`NOT_A_NUMBER`], to record that the entry is still open.
    let unread = Arc::new(AtomicBool::new(false));
    let (noted, plain, flagged) = (Arc::clone(&percent), reader.clone(), Arc::clone(&unread));
    let codec = NumberCodec::new(reader, 1).at_least(0).keeps_leading_number().or_parse(move |text| {
        let number = text.strip_suffix('%').filter(|number| !(comma && number.contains('.')));
        let number = number.and_then(|number| plain.read(number.trim_end(), None).ok());
        noted.store(number.is_some(), Ordering::Relaxed);
        // `None` leaves the percentage to `keeps_leading_number`.
        let read = number.is_none().then_some(NOT_A_NUMBER);
        flagged.store(read.is_some(), Ordering::Relaxed);
        read
    });
    // Under a decimal point the comma was not measured and keeps its reading as a group mark.
    let codec = if comma { codec.strict_decimal() } else { codec };
    let mut field = NumberField::new(name.clone(), Bind::given(Some(stored)).reset(Some(opening)))
        .codec(codec)
        .range(SIZE_PX)
        .step(100.0)
        .step_keeps_decimals()
        .invalid_entries();
    if let Some(key) = cx.part_key(key) {
        field = field.automation_key(key);
    }
    let shown = field.show(ui);
    // The value from before the edit: typing applies as it goes, so `stored` may already hold a part of the refused text.
    let before = shown.edit.events.iter().find_map(|event| match event {
        EditEvent::Commit { before, .. } | EditEvent::Set { before, .. } => before.same().copied().flatten(),
        _ => None,
    });
    let mut next = shown.edit.events.landed().copied().flatten();
    let unreadable = shown.out_of_range.clone().filter(|range| range.typed == NOT_A_NUMBER);
    let alert = if let Some(entry) = shown.invalid_entry.clone().or(unreadable) {
        if !percent.load(Ordering::Relaxed) {
            next = before.or(next);
        }
        Some((entry, true))
    } else if let Some(emptied) = shown.emptied.clone() {
        next = Some(emptied.kept);
        Some((emptied, false))
    } else {
        shown.out_of_range.clone().map(|range| (range, false))
    };
    if let Some(next) = next.filter(|v| v.is_finite()) {
        fields.set(key, FieldValue::Number(next));
    }
    // An entry that is no number stays open until the field commits, cancels, corrects or has its value set: any event
    // of a pass that did not read it so ends the record, and so does the end of the edit. Under a decimal comma a point
    // is the wrong mark, and the field leaves such an entry unapplied until it commits, so it never reaches the codec's
    // fallback above: the pass that types or pastes the point opens the record instead.
    let wrong_mark = comma && holds_focus(ui, &shown.edit.response) && typed_point(ui);
    let ended = shown.edit.events.iter().any(|event| matches!(event, EditEvent::Commit { .. } | EditEvent::Cancel { .. }));
    if (unread.load(Ordering::Relaxed) || wrong_mark) && !ended {
        fields.set(unreadable_key(key), FieldValue::Bool(true));
    } else if ended || shown.edit.events.iter().next().is_some() {
        fields.remove(&unreadable_key(key));
    }
    cx.gesture(&shown.edit.events);
    // The Enter that committed the entry shows its alert and does not also press OK.
    cx.unparsed(shown.edit.unparsed || alert.is_some());
    if let Some((mut range, invalid)) = alert {
        // The field shows bare pixels; the alert names them.
        (range.unit, range.unit_kind, range.decimals) = (None, Some(UnitKind::Pixels), 0..=0);
        ui.data_mut(|data| data.insert_temp(alert_id(), Some(EntryAlert { range, invalid, env })));
    }
    shown.edit.response
}

/// Whether the widget with the keyboard focus sits inside the field `response` stands for (its text part has an id of
/// its own, and may stick out of the field's rectangle by half a pixel).
fn holds_focus(ui: &egui::Ui, response: &egui::Response) -> bool {
    let ctx = ui.ctx();
    ctx.memory(|memory| memory.focused()).and_then(|id| ctx.read_response(id)).is_some_and(|focused| response.rect.contains(focused.rect.center()))
}

/// Whether text with a point in it was typed, pasted or composed into the focused field in this pass.
fn typed_point(ui: &egui::Ui) -> bool {
    ui.input(|input| {
        input.events.iter().any(|event| match event {
            egui::Event::Text(text) | egui::Event::Paste(text) | egui::Event::Ime(egui::ImeEvent::Commit(text)) => text.contains('.'),
            _ => false,
        })
    })
}

/// An entry a size field did not take as typed, until [`take_alert`] words it.
#[derive(Clone)]
struct EntryAlert {
    range: RangeAlert,
    /// The entry was no number, rather than one past the range.
    invalid: bool,
    env: Env,
}

fn alert_id() -> egui::Id {
    egui::Id::unique("pc-paragraph-text-size-alert")
}

/// The alert a size field left in this pass, once, under the dialog's title.
pub(crate) fn take_alert(ctx: &egui::Context) -> Option<Alert<'static>> {
    let EntryAlert { range, invalid, env } = ctx.data_mut(|data| data.remove_temp::<Option<EntryAlert>>(alert_id())).flatten()?;
    let title = tl!("Paragraph Text Size");
    Some(if invalid { Alert::restored(title, &range, &env) } else { Alert::range(title, &range, &env) })
}

/// The dialog field that says the size field `key` holds an open entry that is no number.
fn unreadable_key(key: &str) -> String {
    format!("{key}NotANumber")
}

/// The held OK's check: OK waits while a size field holds an entry that is no number (text with no reading, or a point
/// under a decimal comma), as it does for text the form cannot read at all. Enter and a click on OK commit the entry first, so they show the alert instead.
pub(crate) fn check(_app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    if result.fields.bool(&unreadable_key(WIDTH)) == Some(true) {
        return Err(Label::from(tl!("Width is not a number. Enter a number from 0 to 300000 px.")));
    }
    if result.fields.bool(&unreadable_key(HEIGHT)) == Some(true) {
        return Err(Label::from(tl!("Height is not a number. Enter a number from 0 to 300000 px.")));
    }
    Ok(())
}

/// A size set from outside the row (`ui.dialog.set`): no alert can ask about it, so one the field cannot hold is refused.
/// A size it accepts replaces an open entry that was no number, unless it is the size the field already holds: the field
/// keeps its open text then, so the entry stays open and OK keeps waiting for it.
fn set_size(fields: &mut DialogFields, key: &str, value: Value) -> Result<(), String> {
    let size = value.as_f64().filter(|v| SIZE_PX.contains(v));
    let size = size.ok_or_else(|| format!("{key} must be a number from {} to {}, got {value}", SIZE_PX.start(), SIZE_PX.end()))?;
    if fields.number(key) != Some(size) {
        fields.remove(&unreadable_key(key));
    }
    fields.set(key, FieldValue::Number(size));
    Ok(())
}

/// Open the dialog on the rectangle an Alt+drag drew: top-left `(x, y)`, size `w` × `h`, in document
/// pixels, rounded to the one decimal the fields show and held to their range of 0 to 300000.
/// The top-left, the drag's release point `release` (where a size of 0 makes point text, #29454),
/// the document the drag was made in and the settings the new layer is built from are captured for
/// [`run`]: OK creates the text only while that document is still the active one, and with the tool
/// and options that were active at the drag.
///
/// The settings are snapshotted at the drag's release and carried here rather than read at OK,
/// because the reference application's dialog is modal: nothing can change the tool (horizontal or
/// vertical) or its options between the Alt+drag and OK, so the box always uses what was active at
/// the drag. A control that changes them while the dialog happens to be open therefore cannot leak
/// into the new layer (#12044, and #12508 for its mask mode).
pub(crate) fn open(app: &mut PhotocraftApp, at: [f64; 2], w: f64, h: f64, release: [f64; 2], s: &crate::type_tool::TypeSnapshot) -> DialogId {
    // A drag down and to the right ends past its top-left on both axes (a box drag is at least a few
    // pixels each way), so the release point is strictly beyond `at`; an upward or leftward drag ends
    // on the top-left's own row or column. Point text is only measured for the former (#29454).
    let forward = release[0] > at[0] && release[1] > at[1];
    let captured = json!({
        "at": [at[0], at[1]],
        "release": [release[0], release[1]],
        "forward": forward,
        "document": app.session.active().map(|st| json!(st.doc.id)).unwrap_or(Value::Null),
        "settings": s,
    });
    // The fields show one decimal, and OK makes the box with the numbers shown. They also hold
    // 0 to 300000 px, and a stored value outside that range would show and be used as it is.
    let [w, h] = [w, h].map(|px| ((px * 10.0).round() / 10.0).clamp(SIZE_PX.start().max(0.0), *SIZE_PX.end()));
    // An alert the last dialog closed on is not this one's.
    let _ = take_alert(app.ctx());
    let fields = DialogFields::from_pairs([(WIDTH, FieldValue::Number(w)), (HEIGHT, FieldValue::Number(h))]);
    params::open_param_unsaved(app, KEY, fields, captured, build(w, h))
}

/// OK: create the paragraph text the dialog sized, the same layer a plain drag of the same box
/// would have made, and hand the keyboard to its editor as the drag's release does. The exception
/// is the Horizontal Type tool's drag down and to the right with a 0 in Width or Height (the other
/// side not negative): that makes point text at the captured release point instead (#29454).
pub fn run(app: &mut PhotocraftApp, ctx: &egui::Context, result: ParamResult) {
    let captured = params::captured(app, &result.key);
    // The box was dragged in one document: never put the text into another one that became active since.
    if captured.get("document") != app.session.active().map(|st| json!(st.doc.id)).as_ref() {
        crate::dialogs::alerts::report_error(app, "the document the box was dragged in is no longer the active one");
        return;
    }
    let at = captured.get("at").and_then(Value::as_array);
    let (Some(x), Some(y)) = (at.as_ref().and_then(|a| a.first()).and_then(Value::as_f64), at.as_ref().and_then(|a| a.get(1)).and_then(Value::as_f64)) else {
        crate::dialogs::alerts::report_error(app, "the Paragraph Text Size dialog has no position");
        return;
    };
    let (Some(w), Some(h)) = (result.fields.number(WIDTH), result.fields.number(HEIGHT)) else {
        crate::dialogs::alerts::report_error(app, "the Paragraph Text Size dialog has no size");
        return;
    };
    // The settings are the ones the drag had, not the ones the app has now: the reference dialog is
    // modal, so a control that switched the tool or edited the options while it was open has no say
    // in this layer (#12044).
    let Ok(settings) = serde_json::from_value::<crate::type_tool::TypeSnapshot>(captured.get("settings").cloned().unwrap_or(Value::Null)) else {
        crate::dialogs::alerts::report_error(app, "the Paragraph Text Size dialog has no settings snapshot");
        return;
    };
    // #29454: with a width or height of 0, the reference application's Horizontal Type tool dialog
    // makes point text, placed where the mouse was released instead of a box. The vertical type and
    // mask tools' behavior with 0 was not measured and keeps today's rule (`type.create` refuses a
    // box of size 0). A negative size was not measured either and keeps today's refusal, and so
    // does a drag up or to the left of its start.
    let forward = captured.get("forward").and_then(Value::as_bool).unwrap_or(false);
    let point = forward && settings.tool == crate::state::Tool::Type && ((w == 0.0 && h >= 0.0) || (h == 0.0 && w >= 0.0));
    let p = if point {
        let release = captured.get("release").and_then(Value::as_array);
        let (Some(rx), Some(ry)) =
            (release.as_ref().and_then(|a| a.first()).and_then(Value::as_f64), release.as_ref().and_then(|a| a.get(1)).and_then(Value::as_f64))
        else {
            crate::dialogs::alerts::report_error(app, "the Paragraph Text Size dialog has no release point");
            return;
        };
        let mut p = crate::type_tool::create_params(app, false, &settings);
        p["x"] = json!(rx);
        p["y"] = json!(ry);
        p
    } else {
        let mut p = crate::type_tool::create_params(app, true, &settings);
        p["box"] = json!([x, y, w, h]);
        p
    };
    // A refused create already said why in the status bar, as the gesture's own create does.
    if crate::type_tool::create_layer(app, p, None, &settings).is_ok() {
        crate::type_tool::focus_editor(ctx);
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod entry_alerts_tests;

#[cfg(test)]
mod arrow_step_tests;

#[cfg(test)]
#[path = "paragraph_text_size/zero_size_tests.rs"]
mod zero_size_tests;
