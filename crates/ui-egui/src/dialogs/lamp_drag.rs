//! Filter › Render › Place Lamps: while its dialog is the top dialog, a press or a drag on the image puts the lamp
//! there, also on the pasteboard around it, and the dialog's preview lights the photo from the new place. A press also stands the lamp just
//! in front of what is seen there; a drag, or a press on the lamp itself, keeps its distance, so it can go behind things.
//!
//! It is one of the picks a dialog arms on the canvas (`canvas_input::DialogPick::Lamp`, run by the dialog tool, which
//! also marks the lamp). It only writes the command's `x` and `y` (fractions of the canvas) and `height` fields, so the sliders,
//! the preview and OK all read one place, and the sliders place the lamp from the keyboard.

use craft::ui::dialog::StackDialog as _;
use craft::ui::patterns::form_dialogs::{FieldValue, HostedParamDialog};
use photocraft_engine::lamp_cmds::PLACE_LAMPS;

use crate::PhotocraftApp;
use crate::dialogs::params::captured;
use crate::filter_dialog::{command_params, validate_depth_channel_document};

/// How far outside the canvas a lamp stands at most, as the command's `x` and `y` take it.
const REACH: std::ops::RangeInclusive<f64> = -0.5..=1.5;

/// The Place Lamps dialog, when it is the top dialog and its depth map is of the active document: the lamp stays where
/// it is over a document that preview and OK refuse.
fn top_dialog(app: &PhotocraftApp) -> Option<&HostedParamDialog> {
    let top = app.framework.dialogs.stack().top()?;
    let dialog = app.framework.dialogs.get_by_id::<HostedParamDialog>(top).filter(|d| d.key() == Some(PLACE_LAMPS))?;
    let params = command_params(PLACE_LAMPS, dialog.fields());
    let depth_map = params.get("depthMap").and_then(serde_json::Value::as_str);
    validate_depth_channel_document(app, PLACE_LAMPS, &captured(app, PLACE_LAMPS), depth_map).ok()?;
    Some(dialog)
}

/// Whether a press on the image places the lamp: the Place Lamps dialog is the top dialog, on the document its depth map is of.
pub(crate) fn armed(app: &PhotocraftApp) -> bool {
    top_dialog(app).is_some()
}

/// The canvas's width and height in document pixels.
fn canvas(app: &PhotocraftApp) -> Option<[f64; 2]> {
    let size = app.session.active()?.doc.size;
    Some([f64::from(size.width.max(1)), f64::from(size.height.max(1))])
}

/// A press at `at`, in document pixels: puts the lamp there, just in front of what is seen there unless the press is
/// `on_lamp`. `false` when no such dialog takes it ([`armed`]).
pub(crate) fn press(app: &mut PhotocraftApp, at: [f64; 2], on_lamp: bool) -> bool {
    let seen = top_dialog(app).filter(|_| !on_lamp).zip(canvas(app));
    let height = seen.and_then(|(dialog, size)| {
        let params = command_params(PLACE_LAMPS, dialog.fields());
        photocraft_engine::lamp_cmds::height_at(&app.session, &params, (at[0] / size[0]) as f32, (at[1] / size[1]) as f32)
    });
    put(app, at, height)
}

/// Puts the lamp at `at`, in document pixels, as far from the camera as it was. `false` when no such dialog takes it ([`armed`]).
pub(crate) fn place(app: &mut PhotocraftApp, at: [f64; 2]) -> bool {
    put(app, at, None)
}

/// Puts the lamp at `at`, and at `height` when given.
fn put(app: &mut PhotocraftApp, at: [f64; 2], height: Option<f64>) -> bool {
    let (Some(size), Some(id)) = (canvas(app), top_dialog(app).map(|d| d.id())) else { return false };
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id) else { return false };
    let [x, y] = [0, 1].map(|c| (at[c] / size[c]).clamp(*REACH.start(), *REACH.end()));
    for (key, to) in [("x", Some(x)), ("y", Some(y)), ("height", height)] {
        let Some(to) = to else { continue };
        if dialog.fields().number(key) != Some(to) {
            dialog.set_field(key, FieldValue::Number(to));
        }
    }
    true
}

/// Where the dialog's lamp stands, in document pixels, and its colour.
pub(crate) fn lamp(app: &PhotocraftApp) -> Option<([f64; 2], [f32; 3])> {
    let (fields, size) = (top_dialog(app)?.fields(), canvas(app)?);
    Some(([fields.number("x")? * size[0], fields.number("y")? * size[1]], fields.color("color").unwrap_or([1.0; 3])))
}
