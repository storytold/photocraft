//! Spring-loaded tool keys (#2672): hold a tool's letter for a temporary tool.
//!
//! A tool letter switches tools when its command fires (`shortcut_dispatch::run_fired`). If the key is
//! then held for the configured Timing Sensitivity or longer, or the canvas is used while it is down, the switch
//! was only temporary: releasing the key gives back the tool in effect before the press, with its
//! options. A quick tap with no canvas use stays a permanent switch.
//!
//! - ⇧+letter (cycling the group) and ⌥+letter never spring; nor do letters while typing in a
//!   field, editing type or under a modal dialog, which never reach the tool keys.
//! - Pressing the current group's own letter cycles the group, as a tap does, and doesn't spring.
//! - A canvas drag still in progress when the key comes up finishes with the temporary tool; the
//!   previous tool returns once the button is up (as `hold_keys` latches Space).
//! - Another letter pressed while one is held wins (newest first); releasing every held letter
//!   returns the original tool. Holding two letters at once counts as a hold.
//! - Key repeats are not presses: the runtime fires them as `FirePhase::Repeat`, which no tool letter acts on.
//! - The key-up is the command's `FirePhase::Release` ([`released`]); nothing polls key state.
//! - The hold is read from the key's own times (`Fired::time`: when its press and its release arrived), not from the
//!   frames that run them.
//!
//! Z is one case: hold Z to zoom, add ⌥ to zoom out, as with the Zoom tool itself (and as
//! `hold_keys` does for ⌥ with a held Zoom In).
//!
//! The state is [`crate::state::UiState::spring`], readable over the control channel.

use serde::{Deserialize, Serialize};

use crate::PhotocraftApp;
use crate::state::Tool;

/// A tool switch made by a letter that is still down (or whose drag is still finishing).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Spring {
    /// The tool to give back.
    pub previous: Tool,
    /// The tool the held letter picked. If the tool changes any other way while it's held (the
    /// toolbar, a menu, automation), that choice stands and nothing springs back.
    pub tool: Tool,
    /// The tool letters held, oldest first.
    pub keys: Vec<char>,
    /// Each held tool command with the letter its press stored, so its key-up releases that letter even when
    /// the binding changes while the key is down.
    #[serde(default)]
    pub commands: Vec<(String, char)>,
    /// Input time of the first press (`Fired::time`).
    pub since: f64,
    /// Input time the last held letter came up (`Fired::time` of its release); `None` while a letter is down.
    pub up: Option<f64>,
    /// The canvas was pressed (or a second letter pressed) while held: the switch is temporary
    /// however short the hold.
    pub used: bool,
    /// Every letter is up and the switch is temporary, but a drag is still in progress.
    pub released: bool,
    /// The first press gave up the Pencil on a target that refuses Behind and Clear: a tap commits Normal (#28572),
    /// whatever the target is by the time the letter comes up. So does any other end of the hold that keeps the new tool
    /// (a type edit, a tool picked another way, the pen's eraser end) unless the Pencil is the tool in hand again.
    #[serde(default)]
    pub commits_pencil_normal: bool,
}

/// The egui key of a tool letter (`None` for the tools without one), for the tests that press it.
#[cfg(test)]
pub fn key_of(letter: char) -> Option<egui::Key> {
    if letter == '\0' {
        return None;
    }
    egui::Key::from_name(&letter.to_string())
}

/// The key `letter` came up at the input time `at` (its tool command's `FirePhase::Release`): it no longer counts as held.
pub fn released(app: &mut PhotocraftApp, letter: char, at: f64) {
    if let Some(s) = app.ui.spring.as_mut() {
        s.keys.retain(|k| *k != letter);
        s.commands.retain(|(_, k)| *k != letter);
        if s.keys.is_empty() {
            s.up = Some(at);
        }
    }
}

/// The tool command `command` pressed the held `letter`: its key-up ([`command_released`]) releases that letter.
pub fn held_by(app: &mut PhotocraftApp, command: &str, letter: char) {
    if let Some(s) = app.ui.spring.as_mut().filter(|s| s.keys.contains(&letter)) {
        s.commands.retain(|(c, _)| c != command);
        s.commands.push((command.to_string(), letter));
    }
}

/// The key of the tool command `command` came up at `at`: releases the letter its press stored ([`held_by`]),
/// else `letter`, the one the command has now.
pub fn command_released(app: &mut PhotocraftApp, command: &str, letter: char, at: f64) {
    let stored = app.ui.spring.as_ref().and_then(|s| s.commands.iter().find(|(c, _)| c == command)).map(|(_, k)| *k);
    released(app, stored.unwrap_or(letter), at);
}

/// A tool letter switched the tool from `before` (the switch is already made). `plain` is false
/// when ⇧ or ⌥ was held: those switches are permanent. `at` is the press's input time (`Fired::time`).
/// `leaving` is the tool really given up (`tool_memory::given_up` before the switch): not `before` while the pen's
/// eraser end stands in for it.
pub fn pressed(app: &mut PhotocraftApp, letter: char, before: Tool, leaving: Tool, plain: bool, at: f64) {
    let active = app.ui.spring.as_ref().is_some_and(|s| !s.released);
    if !plain || !app.session.prefs().tools.spring_loaded_tool_shortcuts {
        app.ui.spring = None;
        return;
    }
    if active {
        if let Some(s) = app.ui.spring.as_mut() {
            s.keys.retain(|k| *k != letter);
            s.keys.push(letter);
            s.up = None;
            s.used = true;
            s.tool = app.ui.tool;
        }
        return;
    }
    // H also records a hold when Hand is selected: the canvas needs its press order for Bird's Eye View.
    let tool = app.ui.tool;
    let hand_overview = tool == Tool::Hand && letter == 'H';
    let commits_pencil_normal = leaving != tool && crate::brush_mode_menu::leaving_commits_normal(app, leaving);
    app.ui.spring = (!crate::tool_shortcuts::picks(app, before, letter) || hand_overview).then(|| Spring {
        previous: before,
        tool,
        keys: vec![letter],
        commands: Vec::new(),
        since: at,
        up: None,
        used: false,
        released: false,
        commits_pencil_normal,
    });
}

/// Is `tool` in effect only while its letter is held (or its drag finishes)? A tap that turns out
/// permanent has no spring left by then (`tick`).
pub fn holds(app: &PhotocraftApp, tool: Tool) -> bool {
    app.ui.tool == tool && app.ui.spring.as_ref().is_some_and(|s| s.tool == tool)
}

/// The canvas was pressed: a held letter's tool becomes temporary.
pub fn note_canvas_press(app: &mut PhotocraftApp) {
    if let Some(s) = app.ui.spring.as_mut().filter(|s| !s.released) {
        s.used = true;
    }
}

/// Once a pass, after the fired commands ran ([`released`] has taken the letters that came up): give the previous
/// tool back when the switch was temporary and no drag is in progress.
pub fn tick(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some(mut s) = app.ui.spring.take() else { return };
    // Type editing begun with the temporary Type tool keeps it: the edit owns the tool now. So
    // does a tool picked another way while the letter is down.
    let prefs = &app.session.prefs().tools;
    if !prefs.spring_loaded_tool_shortcuts || app.ui.text_edit.is_some() || app.ui.tool != s.tool {
        // The Pencil is given up for good unless it is the tool in hand again: settle it as a tapped letter does. The
        // pen's eraser end stands in for the tool it will give back, so that tool decides.
        let in_hand = if app.ui.tool == Tool::Eraser { app.stylus.tool_before_eraser.unwrap_or(app.ui.tool) } else { app.ui.tool };
        if s.commits_pencil_normal && in_hand != Tool::Pencil {
            crate::brush_mode_menu::set_pencil_normal(app);
        }
        crate::preset_panels::tool_presets::clear_other_tool_selection(app);
        return;
    }
    let button = ctx.input(|i| i.pointer.any_down());
    let in_gesture = crate::canvas::tools::in_gesture(app);
    let dragging = in_gesture || button;
    if !s.released {
        if in_gesture {
            s.used = true;
        }
        let Some(up) = s.up.filter(|_| s.keys.is_empty()) else {
            app.ui.spring = Some(s);
            return;
        };
        let hold_seconds = f64::from(prefs.spring_loaded_timing_ms) / 1000.0;
        if !s.used && up < s.since + hold_seconds {
            // A tap: the switch stands.
            if s.commits_pencil_normal {
                crate::brush_mode_menu::set_pencil_normal(app);
            }
            crate::tool_memory::switch_stands(app, s.tool);
            crate::preset_panels::tool_presets::clear_other_tool_selection(app);
            return;
        }
        s.released = true;
    }
    if dragging {
        app.ui.spring = Some(s);
        ctx.request_repaint();
        return;
    }
    // Waiting Remove strokes keep the held tool: springing back would drop them without a word. It goes back once they
    // are applied or reset (#33029).
    if crate::retouch_ui::bar::strokes_wait(app) {
        app.ui.spring = Some(s);
        return;
    }
    crate::panels::options_bar::fill::commit_bucket_mode(app);
    // Springing back is a tool switch: the held tool's stroke end is not the restored tool's Shift-click anchor (#17669).
    app.last_stroke_end = None;
    crate::tool_memory::set_tool_and_sync_stroke(app, s.previous);
}

#[cfg(test)]
mod tests;
