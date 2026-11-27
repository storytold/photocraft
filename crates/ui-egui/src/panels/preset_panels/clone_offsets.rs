//! Read-only clone geometry shared by the panel, overlay and source marker.

use photocraft_engine::presets::PresetsExt;
use photocraft_engine::presets::clone_source::{Mapping, resolve};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::state::Tool;

/// Remember a document-space preview position when the pointer is over the active canvas.
/// Retain it while the pointer enters the panel so editing X/Y uses the readout's reference.
pub(crate) fn remember_clone_cursor(app: &mut PhotocraftApp, at: [f64; 2]) -> bool {
    if !matches!(app.ui.tool, Tool::CloneStamp | Tool::Healing) || !at.into_iter().all(|v| v.is_finite() && v.abs() < 1_000_000.0) {
        return false;
    }
    if let Some(document) = app.session.active().map(|st| st.doc.id) {
        let next = Some((document, at));
        if app.ui.presets_ui.clone_cursor != next {
            app.ui.presets_ui.clone_cursor = next;
            return true;
        }
    }
    false
}

/// Resolve the exact sampling geometry without storing a painting anchor or changing a source.
pub fn clone_mapping_at(app: &PhotocraftApp, at: Option<[f64; 2]>) -> Option<Mapping> {
    let slot = app.session.presets().clone.active();
    let source = slot.source?;
    let start = crate::canvas::paint_tool::stroking(app).filter(|stroke| matches!(stroke.tool, Tool::CloneStamp | Tool::Healing)).map(|stroke| stroke.start);
    let first = start.or(at).or(slot.last_anchor).or(slot.anchor).unwrap_or(source);
    let params = json!({"aligned": app.ui.tool_options.clone_aligned});
    let (map, _) = resolve(&app.session, &params, (first[0], first[1]), "clone.preview").ok()?;
    [map.source.0, map.source.1, map.anchor.0, map.anchor.1].into_iter().chain(map.m).all(|v| v.is_finite() && v.abs() < 1_000_000.0).then_some(map)
}

/// Pairing currently previewed in this document, or the most recently committed pairing.
fn panel_mapping(app: &PhotocraftApp) -> Option<Mapping> {
    let cursor = app
        .ui
        .presets_ui
        .clone_cursor
        .filter(|(id, _)| app.session.active().is_some_and(|st| st.doc.id == *id))
        .filter(|_| matches!(app.ui.tool, Tool::CloneStamp | Tool::Healing))
        .map(|(_, at)| at);
    clone_mapping_at(app, cursor)
}

/// Source-minus-destination displacement in document pixels, independent of canvas zoom.
pub(crate) fn clone_offset_readout(app: &PhotocraftApp) -> Option<[f64; 2]> {
    let map = panel_mapping(app)?;
    Some([map.source.0 - map.anchor.0, map.source.1 - map.anchor.1])
}

/// Edit exactly the reference shown in X/Y, including before the first paint or with Aligned off.
pub(crate) fn clone_offset_edit(app: &PhotocraftApp, offset: [f64; 2]) -> Option<Value> {
    let map = panel_mapping(app)?;
    Some(json!({"offset": offset, "anchor": [map.anchor.0, map.anchor.1]}))
}

/// ⇧⌥ with Clone Stamp or the Healing Brush moves the source overlay: an arrow nudges it one document pixel
/// (`direction` is the arrow's unit screen vector; → moves the overlay right, which samples one pixel further
/// left), and Enter (`direction` `None`) lines the source up with the canvas, the source pixel under every
/// destination pixel being the same position (X and Y 0). Each goes through `cloneSource.set`. Returns true when
/// the key was used.
pub(crate) fn clone_overlay_key(app: &mut PhotocraftApp, direction: Option<[f64; 2]>, mods: craft::keymap::Mods) -> bool {
    if !matches!(app.ui.tool, Tool::CloneStamp | Tool::Healing) || !(mods.shift && mods.alt) || mods.cmd || mods.ctrl {
        return false;
    }
    let Some(now) = clone_offset_readout(app) else { return false };
    let offset = match direction {
        // From the whole-pixel offset a stroke uses, so each press moves what it paints by exactly one pixel.
        Some([dx, dy]) => [now[0].round() - step(dx), now[1].round() - step(dy)],
        None => [0.0, 0.0],
    };
    if offset == now {
        return true;
    }
    let Some(params) = clone_offset_edit(app, offset) else { return false };
    if let Err(e) = app.run("cloneSource.set", params) {
        app.ui.status = e;
        app.ui.status_error = true;
    }
    true
}

/// ⇧⌥-arrows and ⇧⌥-Enter reach [`clone_overlay_key`], and ⌃⇧⌥ < / > and [ / ] reach [`clone_transform_key`],
/// wherever keyboard focus is (a frame changed on the timeline leaves it there, where the arrows would step frames
/// and Enter press a control), unless text is being typed, a dialog is open or a stroke is under way. A key it uses,
/// and its release, leave the frame's input. Runs from `raw_input_hook`, before any widget sees the keys.
pub(crate) fn clone_overlay_raw_keys(app: &mut PhotocraftApp, ctx: &egui::Context, raw: &mut egui::RawInput) {
    if !matches!(app.ui.tool, Tool::CloneStamp | Tool::Healing)
        || ctx.text_edit_focused()
        || app.ui.text_edit.is_some()
        || app.dialog_open()
        || crate::canvas::tools::in_gesture(app)
    {
        return;
    }
    // Where Ctrl+Alt types a character (an AltGr layout), the platform sends it after a ⌃⇧⌥ < / > / [ / ] press: it
    // goes with the key, so it is dropped too, and no shortcut or control sees it typed.
    let mut typed_by_used_key = false;
    raw.events.retain(|event| {
        if let egui::Event::Text(text) = event {
            let drop = typed_by_used_key && text.chars().all(|c| "<>,.[]{}".contains(c));
            typed_by_used_key = false;
            return !drop;
        }
        let egui::Event::Key { key, pressed, modifiers: m, .. } = event else { return true };
        typed_by_used_key = false;
        let mut mods = craft::keymap::Mods { cmd: m.mac_cmd, ctrl: m.ctrl, alt: m.alt, shift: m.shift };
        if !(mods.shift && mods.alt) && shift_alt_down() {
            (mods.shift, mods.alt) = (true, true);
        }
        if let Some(change) = TransformKey::of(*key) {
            // Ctrl (⌘ on the Mac) with Shift and Alt: Shift+Alt alone keeps its own commands (Rotate View Left and Right
            // on < and >, Add Layer Below and Above to Selection on [ and ]).
            let held = ((m.ctrl || m.mac_cmd) && m.shift && m.alt) || ctrl_shift_alt_down();
            if !held || !*pressed {
                return true;
            }
            let used = clone_transform_key(app, change);
            typed_by_used_key = used;
            return !used;
        }
        let direction = match key {
            egui::Key::ArrowLeft => Some([-1.0, 0.0]),
            egui::Key::ArrowRight => Some([1.0, 0.0]),
            egui::Key::ArrowUp => Some([0.0, -1.0]),
            egui::Key::ArrowDown => Some([0.0, 1.0]),
            egui::Key::Enter => None,
            _ => return true,
        };
        if !*pressed {
            // The release of a key used here: no control acts on it either.
            return !(mods.shift && mods.alt && !mods.ctrl && !mods.cmd);
        }
        !clone_overlay_key(app, direction, mods)
    });
}

/// Whether Shift and Alt are both down as the platform's keyboard state has them. On Windows a ⇧⌥ < / > press (a
/// system key, Alt without Ctrl) can leave the window's modifiers reading neither, though both are still held: the
/// whole source image Shift+Alt shows went away after the key, and the next press no longer turned the source.
/// Elsewhere the window's modifiers are the only record: false. Tests read none: the harness has no Windows keyboard,
/// and the computer's own would leak in.
pub(crate) fn shift_alt_down() -> bool {
    #[cfg(all(target_os = "windows", not(test)))]
    {
        use winsafe::co::VK;
        winsafe::GetKeyState(VK::SHIFT).0 && winsafe::GetKeyState(VK::MENU).0
    }
    #[cfg(any(not(target_os = "windows"), test))]
    {
        false
    }
}

/// Whether Ctrl, Shift and Alt are all down as the platform's keyboard state has them (see [`shift_alt_down`]). Right
/// Alt on a layout with AltGr also presses the left Ctrl for the platform, so the left Ctrl counts only without the
/// right Alt: Shift+AltGr+< stays Rotate View Left.
fn ctrl_shift_alt_down() -> bool {
    #[cfg(all(target_os = "windows", not(test)))]
    {
        use winsafe::co::VK;
        let down = |vk| winsafe::GetKeyState(vk).0;
        let ctrl = down(VK::RCONTROL) || (down(VK::LCONTROL) && !down(VK::RMENU));
        ctrl && shift_alt_down()
    }
    #[cfg(any(not(target_os = "windows"), test))]
    {
        false
    }
}

/// What ⌃⇧⌥ with < / > and [ / ] does to the clone source.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum TransformKey {
    /// < : turn it counter-clockwise.
    RotateLeft,
    /// > : turn it clockwise.
    RotateRight,
    /// [ : smaller.
    Shrink,
    /// ] : larger.
    Grow,
}

impl TransformKey {
    /// The key egui reports: with ⇧ held, < and > come as the comma and period keys, and [ and ] as the brackets or,
    /// on some layouts, the curly brackets.
    fn of(key: egui::Key) -> Option<Self> {
        match key {
            egui::Key::Comma => Some(Self::RotateLeft),
            egui::Key::Period => Some(Self::RotateRight),
            egui::Key::OpenBracket | egui::Key::OpenCurlyBracket => Some(Self::Shrink),
            egui::Key::CloseBracket | egui::Key::CloseCurlyBracket => Some(Self::Grow),
            _ => None,
        }
    }
}

/// Turns the clone source 0.1° or scales its W and H by 0.1 %, through `cloneSource.set`: a fine step, to match a frame
/// that moved a little; holding the key repeats it. Returns true when the key was used: with a source set.
pub(crate) fn clone_transform_key(app: &mut PhotocraftApp, change: TransformKey) -> bool {
    let slot = app.session.presets().clone.active().clone();
    if slot.source.is_none() {
        return false;
    }
    let step = 0.1;
    // Tenths, so steps of 0.1 add up without drift.
    let tenths = |v: f64| (v * 10.0).round() / 10.0;
    let params = match change {
        TransformKey::RotateLeft => json!({"rotation": tenths(slot.rotation + step)}),
        TransformKey::RotateRight => json!({"rotation": tenths(slot.rotation - step)}),
        TransformKey::Shrink | TransformKey::Grow => {
            let d = if change == TransformKey::Grow { step } else { -step };
            // A flipped side keeps its sign: the step changes its size.
            let size = slot.scale.map(|v| tenths(v + if v < 0.0 { -d } else { d }));
            json!({"width": size[0], "height": size[1]})
        }
    };
    if let Err(e) = app.run("cloneSource.set", params) {
        app.ui.status = e;
        app.ui.status_error = true;
    }
    true
}

/// One pixel along an arrow's axis, none across it (`f64::signum` gives 1 for 0).
fn step(v: f64) -> f64 {
    if v.abs() < 0.5 { 0.0 } else { v.signum() }
}

/// Where the source marker samples at a canvas point, using the overlay's mapping.
pub fn clone_sample_point(app: &PhotocraftApp, at: Option<[f64; 2]>) -> Option<[f64; 2]> {
    let map = clone_mapping_at(app, at)?;
    let (x, y) = at.map_or(map.source, |at| map.map(at[0], at[1]));
    Some([x, y])
}

#[cfg(test)]
mod tests;
