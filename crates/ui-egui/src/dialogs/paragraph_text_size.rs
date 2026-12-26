//! Paragraph Text Size: Alt+drag with the Type tool sizes the new paragraph box in a hosted
//! parameter dialog instead of committing the drag (#12044). Width and Height open with the size that
//! was dragged, and the box keeps its top-left where the drag started. OK runs the same
//! `type.create` a plain drag does, so the placeholder text lands selected exactly as it does there;
//! Cancel closes the dialog and creates nothing.
//!
//! The fields show the ruler unit (inches when the rulers show percent) with up to two decimals and
//! take any typed length unit, which then stays in the field; there is no unit menu (#29451). The
//! values behind them, which automation sets and reads, are always document pixels.
//!
//! No minimum and no maximum is applied, so the number goes to `type.create` as typed and the engine
//! refuses a box it cannot make. A drag upwards or to the left of its start keeps today's rule (the box is the
//! rectangle between the two points), and Cancel beyond closing the dialog is not specified.
//!
//! The Vertical Type Mask tool's rule (#12090) reuses this dialog: a drag with no selection is
//! drawn from the centre, as with the marquee, so it opens through [`open_centred`] prefilled
//! with twice the dragged size, and OK centres the box on the drag start.
//!
//! The dialog is a hosted parameter dialog with a key of its own, so `ui.inspect`, `ui.dialog.set`
//! and `ui.dialog.confirm` drive it like the other parameter dialogs. The drag's anchor — the
//! top-left, or the centre for [`open_centred`] —, the document it was made in and the tool, type
//! options and placeholder preference the new layer is built from are not fields: they are the
//! family's captured value, read by [`run`]. The last of those is taken when the dialog opens rather
//! than at OK, because the reference application's dialog is modal — the layer keeps what was active
//! at the drag (#12044).

use craft::ui::contract::Bind;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, GuideLength, GuideUnits, Param, ParamDialog, ParamResult};
use craft::ui::runtime::env::{LengthUnits, UnitKind};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::params;

/// The dialog family's key. The dialog sizes the box for a `type.create`, but it is not that
/// command's own form, so it carries a key of its own and never routes the plain parameter form.
const KEY: &str = "type.paragraphTextSize";
const WIDTH: &str = "width";
const HEIGHT: &str = "height";
/// The most decimals a field shows, in any unit.
const DECIMALS: usize = 2;

/// Whether `key` is the Paragraph Text Size dialog's.
pub fn owns(key: &str) -> bool {
    key == KEY
}

/// The unit the fields open in: the ruler unit, inches when the rulers show percent (#29451).
fn field_unit(units: &GuideUnits) -> UnitKind {
    if units.ruler == UnitKind::Percent { UnitKind::Inches } else { units.ruler }
}

/// `px` document pixels rounded to what a field shows in its opening unit, back in pixels: OK without an
/// edit makes a box of the size shown (1.4 in is 100.8 px), not of the drag's exact one. A side too small to show, which
/// would round to 0, keeps its dragged size, so OK can still make the box.
fn as_shown(px: f64, units: &GuideUnits) -> f64 {
    let unit = field_unit(units);
    let scale = 10f64.powi(DECIMALS as i32);
    // The extent sizes percent only, which no field shows.
    units
        .from_pixels(px, unit, units.width_px)
        .and_then(|shown| units.to_pixels(GuideLength::new((shown * scale).round() / scale, unit), units.width_px))
        .filter(|rounded| *rounded > 0.0)
        .unwrap_or(px)
}

/// The two rows, Width and Height, kept in document pixels and shown in the ruler unit or the unit last
/// typed. The arrows step by that unit's own step. No range is measured, so `type.create` refuses a box it cannot make.
fn build(w: f64, h: f64, lengths: LengthUnits) -> impl for<'b> Fn(&'b mut DialogFields) -> ParamDialog<'b> + Send + 'static {
    move |fields: &mut DialogFields| {
        let row =
            |key, label, px| Param::number(key, label, px, lengths.shown.step(), DECIMALS as u32).length(lengths).length_decimals(DECIMALS).keep_typed_unit();
        ParamDialog::new(KEY, tl!("Paragraph Text Size"), vec![row(WIDTH, tl!("Width"), w), row(HEIGHT, tl!("Height"), h)]).values(Bind::bound(fields))
    }
}

/// Open the dialog on the box an Alt+drag drew: top-left `(x, y)`, size `w` × `h`, in document
/// pixels (the fields round the size to what they show). The top-left, the document the drag
/// was made in and the settings the new layer is built from are captured for [`run`]: OK creates the
/// text only while that document is still the active one, and with the tool and options that were
/// active at the drag.
///
/// The settings are snapshotted at the drag's release and carried here rather than read at OK,
/// because the reference application's dialog is modal: nothing can change the tool (horizontal or
/// vertical) or its options between the Alt+drag and OK, so the box always uses what was active at
/// the drag. A control that changes them while the dialog happens to be open therefore cannot leak
/// into the new layer (#12044).
pub(crate) fn open(app: &mut PhotocraftApp, at: [f64; 2], w: f64, h: f64, s: &crate::type_tool::TypeSnapshot) -> DialogId {
    open_with(app, at, w, h, false, s)
}

/// Open the dialog centred on `(x, y)` — the Vertical Type Mask tool's Alt+drag start (#12090):
/// the fields prefill the size to place, `(w, h)` is twice the dragged size there, and OK centres
/// the box on `(x, y)`, so fields edited in the dialog keep the box centred on the drag start.
pub(crate) fn open_centred(app: &mut PhotocraftApp, at: [f64; 2], w: f64, h: f64, s: &crate::type_tool::TypeSnapshot) -> DialogId {
    open_with(app, at, w, h, true, s)
}

/// The shared open: `centred` goes into the captured state next to the anchor point. `s` is the
/// drag's own snapshot, read at its release: the gesture that opens the dialog is the one whose
/// settings and mask mode its OK creates with (#12044, #12508).
fn open_with(app: &mut PhotocraftApp, at: [f64; 2], w: f64, h: f64, centred: bool, s: &crate::type_tool::TypeSnapshot) -> DialogId {
    let captured = json!({
        "at": [at[0], at[1]],
        "centred": centred,
        "document": app.session.active().map(|st| json!(st.doc.id)).unwrap_or(Value::Null),
        "settings": s,
    });
    let units = crate::dialogs::guide_layout_ui::guide_units(app);
    let (w, h) = (as_shown(w, &units), as_shown(h, &units));
    let lengths = LengthUnits::new(UnitKind::Pixels, field_unit(&units), units.pixels_per_inch);
    let fields = DialogFields::from_pairs([(WIDTH, FieldValue::Number(w)), (HEIGHT, FieldValue::Number(h))]);
    params::open_param_unsaved(app, KEY, fields, captured, build(w, h, lengths))
}

/// OK: create the paragraph text the dialog sized, the same layer a plain drag of the same box
/// would have made, and hand the keyboard to its editor as the drag's release does.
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
    // `open_with` always captures the anchor rule; the default keeps the plain top-left rule.
    let centred = captured.get("centred").and_then(Value::as_bool).unwrap_or(false);
    // #12090: a centred drag places the box by its centre on the captured point, so fields
    // edited in the dialog keep it centred there; the plain rule puts the top-left at it.
    let (x, y) = if centred { (x - w / 2.0, y - h / 2.0) } else { (x, y) };
    // The settings are the ones the drag had, not the ones the app has now: the reference dialog is
    // modal, so a control that switched the tool or edited the options while it was open has no say
    // in this layer (#12044).
    let Ok(settings) = serde_json::from_value(captured.get("settings").cloned().unwrap_or(Value::Null)) else {
        crate::dialogs::alerts::report_error(app, "the Paragraph Text Size dialog has no settings snapshot");
        return;
    };
    let mut p = crate::type_tool::create_params(app, true, &settings);
    p["box"] = json!([x, y, w, h]);
    // A refused create already said why in the status bar, as the gesture's own create does.
    if crate::type_tool::create_layer(app, p, None, &settings).is_ok() {
        crate::type_tool::focus_editor(ctx);
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod units_tests;
