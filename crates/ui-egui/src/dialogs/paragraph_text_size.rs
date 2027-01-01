//! Paragraph Text Size: Alt+drag with the Type tool sizes the new paragraph box in a hosted
//! parameter dialog instead of committing the drag (#12044). Width and Height open in document
//! pixels with the size that was dragged, decimals kept (a ~100 px drag prefills 99.5), and the box
//! keeps its top-left where the drag started. OK runs the same `type.create` a plain drag does, so
//! the placeholder text lands selected exactly as it does there; Cancel closes the dialog and
//! creates nothing.
//!
//! Only what the ticket measured is here. No field rule was measured — no unit menu, no minimum,
//! no maximum — so the number goes to `type.create` as typed and the engine refuses a box it
//! cannot make. The one measured exception (#29454): with the Horizontal Type tool, a 0 in Width
//! or Height (the other side not negative) makes point text at the drag's release point instead of
//! a box, when the drag went down and to the right; every other size, including a negative one,
//! still goes to `type.create` as a box. A drag upwards or to the left of its start keeps today's
//! rule whatever the size (the box is the rectangle between the two points, a 0 is refused), and
//! Cancel beyond closing the dialog is not specified.
//!
//! The Vertical Type Mask tool's rule (#12090) reuses this dialog: a drag with no selection is
//! drawn from the centre, as with the marquee, so it opens through [`open_centred`] prefilled
//! with twice the dragged size, and OK centres the box on the drag start.
//!
//! The dialog is a hosted parameter dialog with a key of its own, so `ui.inspect`, `ui.dialog.set`
//! and `ui.dialog.confirm` drive it like the other parameter dialogs. The drag's anchor — the
//! top-left, or the centre for [`open_centred`] —, the drag's release point (where point text is
//! placed), the document it was made in and the tool, type
//! options and placeholder preference the new layer is built from are not fields: they are the
//! family's captured value, read by [`run`]. The last of those is taken when the dialog opens rather
//! than at OK, because the reference application's dialog is modal — the layer keeps what was active
//! at the drag (#12044).

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamDialog, ParamResult};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::params;

/// The dialog family's key. The dialog sizes the box for a `type.create`, but it is not that
/// command's own form, so it carries a key of its own and never routes the plain parameter form.
const KEY: &str = "type.paragraphTextSize";
const WIDTH: &str = "width";
const HEIGHT: &str = "height";

/// Whether `key` is the Paragraph Text Size dialog's.
pub fn owns(key: &str) -> bool {
    key == KEY
}

/// The two rows, Width and Height in document pixels, opening at the size that was dragged. One
/// decimal shows a dragged half pixel (99.5) as such; no range is measured, so the field keeps the
/// number typed. With the Horizontal Type tool a 0 after a drag down and to the right makes point
/// text at the drag's release point (#29454); any other size goes to `type.create` as a box, which refuses one it cannot make.
fn build(w: f64, h: f64) -> impl for<'b> Fn(&'b mut DialogFields) -> ParamDialog<'b> + Send + 'static {
    move |_fields: &mut DialogFields| {
        let rows = vec![Param::number(WIDTH, tl!("Width"), w, 1.0, 1), Param::number(HEIGHT, tl!("Height"), h, 1.0, 1)];
        ParamDialog::new(KEY, tl!("Paragraph Text Size"), rows)
    }
}

/// Open the dialog on the box an Alt+drag drew: top-left `(x, y)`, size `w` × `h`, in document
/// pixels and exactly as dragged (the fields keep the decimals). The top-left, the drag's release
/// point `release` (where a size of 0 makes point text, #29454), the document the drag was made in
/// and the settings the new layer is built from are captured for [`run`]: OK creates the text only
/// while that document is still the active one, and with the tool and options that were active at
/// the drag.
///
/// The settings are snapshotted at the drag's release and carried here rather than read at OK,
/// because the reference application's dialog is modal: nothing can change the tool (horizontal or
/// vertical) or its options between the Alt+drag and OK, so the box always uses what was active at
/// the drag. A control that changes them while the dialog happens to be open therefore cannot leak
/// into the new layer (#12044).
pub(crate) fn open(app: &mut PhotocraftApp, at: [f64; 2], w: f64, h: f64, release: [f64; 2], s: &crate::type_tool::TypeSnapshot) -> DialogId {
    open_with(app, at, w, h, release, false, s)
}

/// Open the dialog centred on `(x, y)` — the Vertical Type Mask tool's Alt+drag start (#12090):
/// the fields prefill the size to place, `(w, h)` is twice the dragged size there, and OK centres
/// the box on `(x, y)`, so fields edited in the dialog keep the box centred on the drag start.
pub(crate) fn open_centred(app: &mut PhotocraftApp, at: [f64; 2], w: f64, h: f64, release: [f64; 2], s: &crate::type_tool::TypeSnapshot) -> DialogId {
    open_with(app, at, w, h, release, true, s)
}

/// The shared open: `centred` goes into the captured state next to the anchor point and `release`
/// next to it. `s` is the drag's own snapshot, read at its release: the gesture that opens the
/// dialog is the one whose settings and mask mode its OK creates with (#12044, #12508).
fn open_with(app: &mut PhotocraftApp, at: [f64; 2], w: f64, h: f64, release: [f64; 2], centred: bool, s: &crate::type_tool::TypeSnapshot) -> DialogId {
    // A drag down and to the right ends past its top-left on both axes (a box drag is at least a few
    // pixels each way), so the release point is strictly beyond `at`; an upward or leftward drag ends
    // on the top-left's own row or column. Point text is only measured for the former (#29454).
    let forward = release[0] > at[0] && release[1] > at[1];
    let captured = json!({
        "at": [at[0], at[1]],
        "release": [release[0], release[1]],
        "forward": forward,
        "centred": centred,
        "document": app.session.active().map(|st| json!(st.doc.id)).unwrap_or(Value::Null),
        "settings": s,
    });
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
    // `open_with` always captures the anchor rule; the default keeps the plain top-left rule.
    let centred = captured.get("centred").and_then(Value::as_bool).unwrap_or(false);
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
        // #12090: a centred drag places the box by its centre on the captured point, so fields
        // edited in the dialog keep it centred there; the plain rule puts the top-left at it.
        let (x, y) = if centred { (x - w / 2.0, y - h / 2.0) } else { (x, y) };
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
#[path = "paragraph_text_size/zero_size_tests.rs"]
mod zero_size_tests;
