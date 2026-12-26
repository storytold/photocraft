//! Pick Screen Color (`tools.pickScreenColor`): a screen colour pick as a command of its own, so it can have a key
//! (Edit › Keyboard Shortcuts lists it under Tools; it has no default). The picked pixel goes straight into the
//! foreground colour, with no dialog, or into the background colour when Alt is held as the button goes down, as the
//! Eyedropper picks. Like the Eyedropper it only sets the colour: selected type or shapes keep theirs.
//!
//! Screen picks are sRGB (the capture converts the display's profile to sRGB; the browser's EyeDropper and the
//! desktop portal report sRGB), while a colour painted into an RGB document is written with the foreground's numbers
//! as they are (`color_cmds::swatch_in_doc`, as `SwatchConv::rgb` gives a swatch's). So a pick is converted to the RGB
//! working space first: with Adobe RGB as the working space, a pure sRGB red is stored as about #DB0000.

use egui::{Context, Id};
use photocraft_engine::color_cmds::ColorExt;
use serde_json::{Value, json};

use crate::PhotocraftApp;

/// The command id (a shell command: `photocraft_engine::shell_commands::SHELL_COMMANDS`).
pub const ID: &str = "tools.pickScreenColor";

/// Why the command is greyed out: the app has no way to sample the screen here (a browser without the EyeDropper
/// API, a desktop that refused the capture as unsupported).
pub const UNAVAILABLE: &str = "this system or browser can't sample screen colors";

/// Where the pending pick goes: `Some(true)` the background, `Some(false)` the foreground, `None` as the click says
/// (Alt: the background).
fn target_id() -> Id {
    Id::unique("pick-screen-color-target")
}

/// Can this app sample the screen?
pub fn available(app: &PhotocraftApp) -> bool {
    app.screen_pick.available(craft::ui::runtime::windows::shell_of(app.ctx(), egui::ViewportId::ROOT).caps)
}

/// Start a pick: the screen picker opens on the next frame. `{"target":"foreground"|"background"}` fixes where the
/// colour goes; without it, the foreground, or the background for an Alt-click.
pub fn invoke(app: &mut PhotocraftApp, ctx: &Context, params: &Value) -> Result<Value, String> {
    let target = match params.get("target") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_str() {
            Some("foreground") => Some(false),
            Some("background") => Some(true),
            _ => return Err(format!("{ID}: `target` must be \"foreground\" or \"background\"")),
        },
    };
    if !available(app) {
        return Err(format!("{ID}: {UNAVAILABLE}"));
    }
    if !crate::screen_picker::request(app, ctx, ID) {
        return Err(format!("{ID}: the screen color picker is already open"));
    }
    ctx.data_mut(|d| d.insert_temp(target_id(), target));
    Ok(json!({"picking": true}))
}

/// Put a finished pick into the colour it was for. Runs every pass, after `screen_picker::show`.
pub fn tick(app: &mut PhotocraftApp, ctx: &Context) {
    let Some((color, alt)) = crate::screen_picker::take_picked(app, ID) else { return };
    let target = ctx.data(|d| d.get_temp::<Option<bool>>(target_id())).flatten();
    if let Err(e) = set(app, [color.r, color.g, color.b], target.unwrap_or(alt)) {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

/// Set the foreground (or the `background`) colour to the sRGB colour `srgb`.
pub fn set(app: &mut PhotocraftApp, srgb: [f32; 3], background: bool) -> Result<Value, String> {
    let [r, g, b] = srgb_to_working(&app.session, srgb)?;
    let key = if background { "background" } else { "foreground" };
    app.run("tools.setColors", json!({ key: [r, g, b, 1.0] }))
}

/// sRGB `srgb` (0..1) as numbers in the session's RGB working space (Edit › Color Settings), relative colorimetric
/// with black point compensation, as swatches are converted.
pub fn srgb_to_working(session: &photocraft_engine::Session, srgb: [f32; 3]) -> Result<[f32; 3], String> {
    let working = session.color().working(photocraft_doc::ColorMode::Rgb);
    let opts = craft::cms::TransformOptions { intent: craft::cms::Intent::RelativeColorimetric, bpc: true, ..Default::default() };
    let t = craft::cms::cached(craft::cms::Builtin::Srgb.profile(), &working, opts).map_err(|e| format!("{ID}: {e}"))?;
    let unit = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
    let mut out = [0.0f32; 16];
    t.eval(&srgb.map(unit), &mut out).map_err(|e| format!("{ID}: {e}"))?;
    Ok([out[0], out[1], out[2]].map(unit))
}

#[cfg(test)]
mod tests;
