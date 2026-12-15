//! Keyboard shortcuts: the notation and lookup of a command's keys, the clipboard key fix, and the
//! per-pass entry that runs the commands the runtime's keys fired.

use craft::keymap::{Chord, Platform};
use egui::{Key, KeyboardShortcut, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

/// Parse `Cmd+Shift+N` style strings. `Cmd` maps to ⌘ on macOS and Ctrl elsewhere.
pub fn parse(s: &str) -> Option<KeyboardShortcut> {
    Chord::parse(s).ok().map(|c| c.to_egui_shortcut())
}

/// Human-readable form for menus, tooltips and inline hints (`Cmd+Shift+N` → `⌘⇧N` on
/// macOS, `Ctrl+Shift+N` elsewhere). Works for lone keys too: `pretty("Alt")` is `⌥`/`Alt`,
/// `pretty("Enter")` is `↩`/`Enter`.
pub fn pretty(s: &str) -> String {
    match Chord::parse(s) {
        Ok(chord) => chord.display(Platform::current()),
        Err(_) => lone_key(s),
    }
}

/// A key text that is no chord (`Alt`, `Enter` as the options bar writes them), in the platform's symbols.
fn lone_key(s: &str) -> String {
    let mac = cfg!(target_os = "macos");
    s.split('+')
        .map(|p| match (p, mac) {
            ("Cmd", true) => "⌘".to_string(),
            ("Cmd", false) => "Ctrl".to_string(),
            ("Shift", true) => "⇧".to_string(),
            ("Alt", true) => "⌥".to_string(),
            ("Enter", true) => "↩".to_string(),
            ("Delete", true) => "⌫".to_string(),
            (other, _) => other.to_string(),
        })
        .collect::<Vec<_>>()
        .join(if mac { "" } else { "+" })
}

/// The command's effective shortcut in the platform's notation (`Ctrl+N`), or `None` when
/// the command has no binding (the user removed it in Edit › Keyboard Shortcuts).
pub fn shortcut_label(app: &PhotocraftApp, command: &str) -> Option<String> {
    effective_shortcut(app, command, default_shortcut(command).as_deref()).map(|s| pretty(&s))
}

/// The command's effective shortcut as a chord, for framework components that show or bind it.
pub fn chord(app: &PhotocraftApp, command: &str) -> Option<craft::keymap::Chord> {
    effective_shortcut(app, command, default_shortcut(command).as_deref()).and_then(|s| craft::keymap::Chord::parse(&s).ok())
}

/// `label` (English, shown in the UI language) followed by the command's effective shortcut
/// (`New document…     Ctrl+N`); bare `label` when the binding was removed.
pub fn command_label(app: &PhotocraftApp, label: &str, command: &str) -> String {
    let label = tl!(label);
    shortcut_label(app, command).map_or_else(|| label.to_string(), |sc| format!("{label}     {sc}"))
}

/// `label` (English, shown in the UI language) with the command's effective shortcut in
/// parentheses (`Rulers  (Ctrl+R)`); bare `label` when the binding was removed.
pub fn tip_label(app: &PhotocraftApp, label: &str, command: &str) -> String {
    let label = tl!(label);
    shortcut_label(app, command).map_or_else(|| label.to_string(), |sc| format!("{label}  ({sc})"))
}

/// The shortcut in effect for a command: the user's override, else `default`.
pub fn effective_shortcut(app: &PhotocraftApp, id: &str, default: Option<&str>) -> Option<String> {
    app.session.prefs().shortcut(id, default).map(str::to_string)
}

/// A command's further keys in effect besides its main one (#3665): the user's, else
/// Photoshop's (F3 for Copy, Shift+F7 for Inverse…). Menus show only the main key.
pub fn effective_alternates(app: &PhotocraftApp, id: &str) -> Vec<String> {
    let main = effective_shortcut(app, id, default_shortcut(id).as_deref());
    app.session.prefs().alternates(id, main.as_deref())
}

/// Default (unmodified) shortcut of a command id.
pub fn default_shortcut(id: &str) -> Option<String> {
    crate::menus::UI_COMMANDS
        .iter()
        .find(|c| c.0 == id)
        .and_then(|c| c.3)
        .or_else(|| photocraft_engine::commands::find(id).and_then(|c| c.shortcut))
        .or_else(|| crate::menu_catalog::CATALOG.iter().find(|c| c.3 == id).and_then(|c| c.2))
        .or_else(|| photocraft_engine::prefs::TEMPORARY_TOOLS.iter().find(|t| t.0 == id).map(|t| t.2))
        .map(str::to_string)
        .or_else(|| crate::tool_shortcuts::tool(id).and_then(crate::tool_shortcuts::default))
}

/// View navigation that Photoshop keeps live while a dialog is open (so the image can be judged
/// at any zoom): Zoom In / Out, Fit on Screen, 100%.
pub const NAV_COMMANDS: [&str; 4] = ["view.zoomIn", "view.zoomOut", "view.fitOnScreen", "view.actualPixels"];

/// The key press a clipboard event stands for outside text fields, with `mods` held: Copy, Cut
/// and Paste are ⌘C, ⌘X and ⌘V (with ⇧/⌥ as held). On Windows egui-winit also sends Cut for
/// Shift+Delete, which is Edit › Fill here (#530): a Cut with ⇧ and without Ctrl is that key.
fn clipboard_press(e: &egui::Event, mods: Modifiers, is_windows: bool) -> Option<(Key, Modifiers)> {
    let held = if mods.command { mods } else { Modifiers::COMMAND };
    match e {
        egui::Event::Copy => Some((Key::C, held)),
        egui::Event::Cut if is_windows && mods.shift && !mods.command => Some((Key::Delete, mods)),
        egui::Event::Cut => Some((Key::X, held)),
        egui::Event::Paste(_) => Some((Key::V, held)),
        // egui 0.37 emits this when the clipboard holds an image and no text. Treat it as the
        // paste shortcut; the command reads the OS clipboard once through the existing import
        // path, never a second time from this event.
        egui::Event::PasteImage(_) => Some((Key::V, held)),
        _ => None,
    }
}

/// Text is selected in a label (an error notice's message, say): dragged across, double- or
/// triple-clicked or shift-clicked, as egui selects it. ⌘C then copies that text, as in a text
/// field, rather than running Edit › Copy on the layer (#7807). A plain click on a label leaves an
/// empty selection behind, which must not take ⌘C from the document. Read once a frame, from the
/// frame before.
fn label_text_selected(ctx: &egui::Context) -> bool {
    let id = egui::Id::unique("pc-label-text-selected");
    let any = ctx.plugin_opt::<egui::text_selection::LabelSelectionState>().is_some_and(|p| p.lock().has_selection());
    let (selects, pressed) = ctx.input(|i| {
        let p = &i.pointer;
        let selects = (p.primary_down() && p.is_decidedly_dragging())
            || p.button_double_clicked(egui::PointerButton::Primary)
            || p.button_triple_clicked(egui::PointerButton::Primary)
            || (p.primary_pressed() && i.modifiers.shift);
        (selects, p.primary_pressed())
    });
    let selected = any && (selects || (!pressed && ctx.data(|d| d.get_temp::<bool>(id)).unwrap_or(false)));
    ctx.data_mut(|d| d.insert_temp(id, selected));
    selected
}

/// Clipboard events of one key closer together than this, in seconds, are a held key's auto-repeat
/// (systems repeat every 30–40 ms by default); taps by hand are further apart.
const CLIPBOARD_REPEAT_GAP: f64 = 0.1;

/// A system set to repeat slower than [`CLIPBOARD_REPEAT_GAP`] repeats at a steady pace all the
/// same: two gaps this close, in seconds, after the hold's first repeat are a hold's, not a hand's.
const CLIPBOARD_RHYTHM_TOLERANCE: f64 = 0.05;

/// A hold's initial delay is longer than its repeat period by at least this factor; taps at a steady
/// pace by hand have a first gap as long as the others and are never read as a slow hold.
const CLIPBOARD_DELAY_RATIO: f64 = 1.25;

/// The clipboard key of the last clipboard event, until a key event ends its hold (#21320).
#[derive(Clone, Copy)]
struct ClipboardHold {
    key: Key,
    /// When its last event came.
    at: f64,
    /// The modifiers of an event that still has to run, unless a repeat follows it.
    waiting: Option<Modifiers>,
    /// How many events of this key since the first came late, one after the other.
    lates: u8,
    /// The gap before the last late event.
    gap: f64,
    /// The gap before the first late event: a hold's initial delay.
    delay: f64,
    /// The pace of a slow hold, once two late gaps in a row matched.
    period: Option<f64>,
}

impl ClipboardHold {
    /// The hold after an event of `key` at `now`, and whether that event is late: too long after
    /// the last of its key to be sure it is a repeat, so it waits. `before_call` is the time of the
    /// call before this frame's.
    fn follow(same: Option<Self>, key: Key, held: Modifiers, now: f64, before_call: Option<f64>) -> (Self, bool) {
        let fresh = Self { key, at: now, waiting: None, lates: 0, gap: 0.0, delay: 0.0, period: None };
        let Some(h) = same else { return (fresh, false) };
        let gap = now - h.at;
        // Quick enough to be a repeat, or in the frame right after an event that was waiting
        // (a repaint was due at once), which a long frame time cannot tell from a quick one.
        if (0.0..CLIPBOARD_REPEAT_GAP).contains(&gap) || (h.waiting.is_some() && before_call == Some(h.at)) {
            return (fresh, false);
        }
        // A slow hold's pace: the gap matches the one before it (the hold's first gap is its
        // initial delay, no pace) and is clearly shorter than that delay, or follows within one and
        // a half of the pace found. Taps at one steady pace, the first gap as long as the rest, are
        // a hand's, not a hold's.
        let slow = match h.period {
            Some(p) => gap < p * 1.5,
            None => h.lates >= 2 && (gap - h.gap).abs() <= CLIPBOARD_RHYTHM_TOLERANCE && h.delay > gap * CLIPBOARD_DELAY_RATIO,
        };
        if slow {
            return (Self { gap, period: Some(gap), ..fresh }, false);
        }
        let delay = if h.lates == 0 { gap } else { h.delay };
        (Self { waiting: Some(held), lates: h.lates.saturating_add(1), gap, delay, ..fresh }, true)
    }
}

/// ⌘C, as egui-winit's `Event::Copy` or as a key press (the web, the Mac menu's key equivalent),
/// without ⇧ (Copy Merged) or ⌥.
fn plain_copy(e: &egui::Event, mods: Modifiers) -> bool {
    match e {
        egui::Event::Copy => !mods.shift && !mods.alt,
        egui::Event::Key { key: Key::C, pressed: true, modifiers: m, .. } => m.command && !m.shift && !m.alt,
        _ => false,
    }
}

/// egui-winit turns ⌘C / ⌘X / ⌘V into `Event::Copy` / `Cut` / `Paste` and drops the key press, and
/// drops ⌘V entirely when the clipboard holds no text (an image). Outside text fields, give the
/// pixel commands their key presses back: Copy/Cut/Paste become ⌘C/⌘X/⌘V presses (with ⇧/⌥ as
/// held, so ⇧⌘C is Copy Merged), and a ⌘V release without a ⌘V press (a paste event, or the Mac
/// menu's key equivalent) becomes a ⌘V press.
///
/// The web build gets both: eframe forwards the ⌘V key-down, then the browser's `paste` event
/// (the key-down's default action) arrives as `Event::Paste` in the same frame. A clipboard event
/// right after its own ⌘ key press is that press, not a second one (#2638).
///
/// With an image on the clipboard the V release is all that reaches us, and ⌘ is often let go
/// first: a V release whose press never arrived, after ⌘ was held and before any other key, is
/// that swallowed ⌘V too (#6329). Releasing in either order then pastes.
///
/// Ctrl+Insert copies and Shift+Insert pastes: egui-winit maps them on Windows (a Shift+Insert
/// release without a paste event pastes the image, like ⌘V), and we map them here on Linux.
///
/// With text selected in a label ([`label_text_selected`]) ⌘C copies the text; ⌘X and ⌘V stay
/// the document's.
///
/// Every press made here comes with its release: egui-winit sends none for a key it turned into a
/// clipboard event, and a letter left down reads as held, so its next press would be a repeat that
/// runs no shortcut (C picked no Crop tool after a copy, V no Move tool after a paste).
///
/// Holding a clipboard shortcut runs its command once, not on every auto-repeat: egui-winit ignores
/// winit's repeat flag and sends a new Copy, Cut or Paste event for each repeat while the shortcut
/// is held, so the key of the last one is remembered, and more events of that key are not each a
/// press, until a real key event or a change of modifiers ends the hold (#21320).
///
/// On Windows and Linux the letter of a clipboard shortcut gives no key event: its press becomes the
/// clipboard event and its release nothing. A second tap with the modifier still held is told from
/// an auto-repeat by rhythm. A hold's first repeat comes after the system's initial delay, which a
/// tap can match, but the next one follows within [`CLIPBOARD_REPEAT_GAP`]. So a later event of the
/// same key waits that long: it runs if nothing follows it, and is a repeat if something does.
///
/// Two more cases are told apart. A frame that took longer than that gap holds the repeats that
/// came during it, so an event in the frame right after a waiting one is a repeat whatever the
/// frame time says. And a system that repeats slower than that gap still repeats steadily: after a hold's
/// first repeat, a gap that matches the one before it is a repeat, and so is each one after it that
/// follows within one and a half such gaps. The hold's first repeats still run, since a tap can look
/// the same; only a steady rhythm is dropped, and only when the hold's initial delay was clearly
/// longer than that pace, so taps at one steady pace all paste.
pub fn clipboard_keys(ctx: &egui::Context, typing: bool, raw: &mut egui::RawInput) {
    let text_selected = label_text_selected(ctx);
    let press = |key, modifiers| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
    let release = |key, modifiers| egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers };
    if cfg!(target_os = "linux") {
        let mut out = Vec::with_capacity(raw.events.len());
        for e in raw.events.drain(..) {
            let egui::Event::Key { key: Key::Insert, pressed: true, modifiers: m, .. } = e else {
                out.push(e);
                continue;
            };
            match (m.ctrl, m.shift) {
                (true, false) => out.push(egui::Event::Copy),
                // Text fields need the clipboard text: egui-winit reads it and sends a Paste event.
                (false, true) if typing => ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste),
                // The Insert release that follows is no V release.
                (false, true) => out.extend([press(Key::V, Modifiers::COMMAND), release(Key::V, Modifiers::COMMAND)]),
                _ => out.push(e),
            }
        }
        raw.events = out;
    }
    // A [`ClipboardHold`].
    let last_clipboard = egui::Id::unique("pc-last-clipboard-key");
    let now = raw.time.unwrap_or_else(|| ctx.input(|i| i.time));
    // The time of the call before this one: no call between it and an event means one frame.
    let last_call = egui::Id::unique("pc-clipboard-last-call");
    let before_call = ctx.data(|d| d.get_temp::<f64>(last_call));
    ctx.data_mut(|d| d.insert_temp(last_call, now));
    if typing {
        // A key or modifier event inside the text field ends the hold, as it does outside: the
        // field's own typing must not leave it stale (#21320). An event still waiting was for the
        // document, which no longer has the keyboard.
        let waiting = ctx.data(|d| d.get_temp::<ClipboardHold>(last_clipboard)).is_some_and(|h| h.waiting.is_some());
        if waiting || raw.events.iter().any(|e| matches!(e, egui::Event::ModifiersChanged(_) | egui::Event::Key { .. })) {
            ctx.data_mut(|d| d.remove::<ClipboardHold>(last_clipboard));
        }
        // A text field copies and pastes on egui's Copy / Cut / Paste events, which egui-winit
        // makes from the window's key and so never sends as key presses. A ⌘C / ⌘X / ⌘V press
        // here is the Mac menu's key equivalent (AppKit takes the key while Edit › Copy, Cut or
        // Paste is enabled), which a text field ignores: pasting text worked only while
        // PhotoCraft's own clipboard was empty. Give those presses back as the events; Paste asks
        // the window for the clipboard text, which arrives as a Paste event next frame.
        raw.events.retain_mut(|e| {
            let egui::Event::Key { key, pressed: true, modifiers: m, .. } = *e else { return true };
            if !m.command || m.alt || m.shift {
                return true;
            }
            match key {
                Key::C => *e = egui::Event::Copy,
                Key::X => *e = egui::Event::Cut,
                Key::V => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                    return false;
                }
                _ => {}
            }
            true
        });
        return;
    }
    let seen = egui::Id::unique("pc-paste-key-seen");
    // A V press without ⌘ that reached us (the Move tool's key): its release is not a paste.
    let plain_v = egui::Id::unique("pc-plain-v-down");
    // ⌘ was held since the last key press without it: a swallowed ⌘V can be under way.
    let command_lately = egui::Id::unique("pc-paste-command-lately");
    let saw_v_press = || {
        ctx.data_mut(|d| {
            d.insert_temp(seen, true);
            d.remove_temp::<bool>(plain_v);
        });
    };
    let run = |out: &mut Vec<egui::Event>, key, held| {
        if key == Key::V {
            saw_v_press();
        }
        out.extend([press(key, held), release(key, held)]);
    };
    // The modifiers held at each event: last frame's, updated as the events report changes.
    let mut mods = ctx.input(|i| i.modifiers);
    if mods.command {
        ctx.data_mut(|d| d.insert_temp(command_lately, true));
    }
    let mut out = Vec::with_capacity(raw.events.len());
    // The last ⌘C/⌘X/⌘V press this frame whose clipboard event hasn't arrived (yet).
    let mut unpaired: Option<Key> = None;
    for e in raw.events.drain(..) {
        if let egui::Event::ModifiersChanged(m) | egui::Event::Key { modifiers: m, .. } = &e {
            mods = *m;
            if mods.command {
                ctx.data_mut(|d| d.insert_temp(command_lately, true));
            }
            // A real key event or a change of modifiers ends the hold: an event still waiting
            // was a tap of its own.
            let ended = ctx.data_mut(|d| {
                let hold = d.get_temp::<ClipboardHold>(last_clipboard);
                d.remove::<ClipboardHold>(last_clipboard);
                hold
            });
            if let Some(ClipboardHold { key, waiting: Some(held), .. }) = ended {
                run(&mut out, key, held);
            }
        }
        if text_selected && plain_copy(&e, mods) {
            out.push(egui::Event::Copy);
            continue;
        }
        if let Some((key, held)) = clipboard_press(&e, mods, cfg!(target_os = "windows")) {
            // One run per hold (#21320); see the function's comment for the waiting.
            let last = ctx.data(|d| d.get_temp::<ClipboardHold>(last_clipboard));
            let same = last.filter(|h| h.key == key);
            let (next, late) = ClipboardHold::follow(same, key, held, now, before_call);
            // An event still waiting that no repeat followed: another key's, or this key's last.
            if let Some(ClipboardHold { key: before, waiting: Some(mods_then), .. }) = last
                && (before != key || late)
            {
                run(&mut out, before, mods_then);
            }
            ctx.data_mut(|d| d.insert_temp(last_clipboard, next));
            if same.is_none() {
                if key == Key::V {
                    saw_v_press();
                }
                if unpaired.take_if(|k| *k == key).is_none() {
                    out.extend([press(key, held), release(key, held)]);
                }
            }
            continue;
        }
        match &e {
            // A ⌘C/⌘X/⌘V press egui-winit didn't swallow (the web, the Mac menu's key equivalent,
            // Shift+Insert on Linux): its clipboard event and, for ⌘V, its release must not run
            // the command a second time (#2638, #1638).
            egui::Event::Key { key: key @ (Key::C | Key::X | Key::V), pressed: true, modifiers, .. } if modifiers.command => {
                unpaired = Some(*key);
                if *key == Key::V {
                    saw_v_press();
                }
            }
            egui::Event::Key { key, pressed: true, modifiers, .. } if !modifiers.command => {
                ctx.data_mut(|d| {
                    d.remove_temp::<bool>(command_lately);
                    if *key == Key::V {
                        d.insert_temp(plain_v, true);
                    }
                });
            }
            // A paste key's release ends that press, with or without ⌘ still held (else a stale
            // mark would swallow the next image paste); without a press it is the paste itself.
            egui::Event::Key { key: key @ (Key::V | Key::Insert), pressed: false, modifiers, .. } => {
                let had_press = ctx.data_mut(|d| d.remove_temp::<bool>(seen)).unwrap_or(false);
                let had_plain_press = *key == Key::V && ctx.data_mut(|d| d.remove_temp::<bool>(plain_v)).unwrap_or(false);
                // Taken: one swallowed ⌘V is one paste.
                let lately = *key == Key::V && ctx.data_mut(|d| d.remove_temp::<bool>(command_lately)).unwrap_or(false);
                let held = match key {
                    Key::V if modifiers.command => Some(*modifiers),
                    // ⌘ let go before V: the press egui-winit swallowed was ⌘V (#6329). The web
                    // always forwards the key-down, so there a lone release is no paste.
                    Key::V if lately && !had_plain_press && !cfg!(target_arch = "wasm32") => Some(Modifiers::COMMAND),
                    Key::Insert if cfg!(target_os = "windows") && modifiers.shift && !modifiers.ctrl => Some(Modifiers::COMMAND),
                    _ => None,
                };
                if let Some(held) = held
                    && !had_press
                {
                    out.push(press(Key::V, held));
                    // A V release follows as `e`; an Insert release is none.
                    if *key == Key::Insert {
                        out.push(release(Key::V, held));
                    }
                }
            }
            _ => {}
        }
        out.push(e);
    }
    if let Some(mut hold) = ctx.data(|d| d.get_temp::<ClipboardHold>(last_clipboard))
        && let Some(held) = hold.waiting
    {
        if (0.0..CLIPBOARD_REPEAT_GAP).contains(&(now - hold.at)) {
            // Nothing else may wake the app before the wait is over.
            ctx.request_repaint();
        } else {
            run(&mut out, hold.key, held);
            hold.waiting = None;
            ctx.data_mut(|d| d.insert_temp(last_clipboard, hold));
        }
    }
    raw.events = out;
}

/// The frame's key call, once per pass: runs the commands the runtime's keys fired in the pass before
/// ([`crate::shortcut_dispatch::run_fired`]), then the held-key work of the app; Escape is [`escape_keys`]'s. The fired list is taken,
/// so a second pass in one frame runs only what its own input fired. The main window runs no shortcuts while the
/// screen color picker is open.
pub fn handle(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let fired = std::mem::take(&mut app.framework.fired);
    if crate::screen_picker::busy(app) {
        return;
    }
    crate::shortcut_dispatch::run_fired(app, ctx, &fired);
    // A held tool letter released: a temporary tool gives the previous one back (#2672).
    crate::spring_tools::tick(app, ctx);
    // However the tool was picked (toolbar, flyout, shortcut, automation), its group's key and its
    // toolbar slot bring it back later (#2608). A temporary tool is no choice, so it isn't noted.
    app.ui.remember_group_tool(crate::tool_memory::selected(app));
}

/// Esc and the view keys. The UI pass runs it last (`ui_body`), so the canvas's
/// sessions and tools, the dialogs and every other UI that takes Esc have had it first, and only what they left
/// reaches the window's intents. The main window takes none while the screen color picker is open, and a foreground
/// save (Save in Background off, #6207) blocks the app until the file is written: only Esc reaches it, to cancel
/// while it still encodes (see `jobs_ui::tick`).
pub fn escape_keys(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if crate::screen_picker::busy(app) || crate::jobs_ui::foreground_save(app).is_some() {
        return;
    }
    handle_escape_and_view_keys(app, ctx);
}

/// Esc (reset a rotated view, else leave full screen, else deselect), the Add and Delete Anchor Point and Path
/// Selection Esc stages, and the `+` / `−` path operations.
/// Runs last, so every state that owns Esc has already had its chance.
fn handle_escape_and_view_keys(app: &mut PhotocraftApp, ctx: &egui::Context) {
    // A Properties Levels/Curves eyedropper: Esc disarms it.
    if !app.dialog_open() && crate::layer_picker::armed(app).is_some() && crate::window_keys::take_escape(ctx) {
        crate::layer_picker::cancel(app);
        return;
    }
    // Esc with no active operation leaves a full screen mode, else deselects (#2674), like ⌘D.
    // The key is never taken from a state that handles Esc itself: a gesture on the canvas (a
    // marquee being drawn, a Direct Selection drag on an anchor, whose release is still to come,
    // #13072), inline type, the palette, the canvas menu, the brush picker, Rotate View, any dialog
    // and any open popup (flyouts and menus included).
    let esc_taken = crate::canvas::tools::in_gesture(app)
        || crate::direct_select::editing(app)
        || app.ui.text_edit.is_some()
        || app.ui.palette.open
        || app.ui.canvas_tool_menu.is_some()
        || app.ui.brush_picker.is_some()
        || app.ui.tool == Tool::RotateView
        || app.dialog_open()
        || ctx.any_popup_open();
    // A rotated view takes the first idle Esc (#13607), before leaving full screen or deselecting.
    // Rotate View handles its own Escape (its canvas tool), where it also ends a rotation drag.
    if !esc_taken
        && let Some(view) = app.session.active_index().and_then(|i| app.ui.views.get_mut(i))
        && view.rotation != 0.0
        && crate::window_keys::take_escape(ctx)
    {
        view.rotation = 0.0;
        return;
    }
    // Both full screen modes (with and without the menu bar) return to Standard, as in Photoshop
    // (#4116). The shell brings the window to the mode it binds, and the Screen Mode check follows it.
    if !esc_taken && app.ui.view.screen_mode != craft::ui::shell::ScreenMode::Standard && crate::window_keys::take_escape(ctx) {
        app.ui.view.screen_mode = craft::ui::shell::ScreenMode::Standard;
        return;
    }
    // The Brush and the Selection Brush leave the selection alone on an idle Esc, as the reference
    // application does (#17609, #20341).
    if !esc_taken
        && !matches!(app.ui.tool, Tool::Brush | Tool::SelectionBrush)
        && app.session.active().is_some_and(|st| st.doc.selection.is_some())
        && crate::window_keys::take_escape(ctx)
    {
        if let Err(e) = app.run("select.deselect", json!({})) {
            app.ui.status = e;
            app.ui.status_error = true;
        }
        return;
    }
    // Add (#12728) and Delete Anchor Point (#12773): Esc first hides the anchors of the saved path
    // targeted in the Paths panel, then deselects that path, so clicks edit nothing. The first Esc
    // leaves the path targeted whether or not an anchor was selected (#13072), and clears only
    // anchors selected on that path, never another path's. The overlay keeps no Esc under these two
    // tools, so it reaches this step.
    if !esc_taken
        && matches!(app.ui.tool, Tool::AddAnchorPoint | Tool::DeleteAnchorPoint)
        && let Some((index, _)) = crate::vector_ui::selected_saved_path_index(app)
    {
        let ds = &app.ui.direct_selection;
        let on_this_path = ds.target == Some(crate::direct_select::PathRef::Saved(index));
        let selected = on_this_path && (!ds.anchors.is_empty() || ds.segment.is_some());
        if crate::window_keys::take_escape(ctx) {
            // The stage belongs to this path: choosing another one starts at the first Esc again.
            if selected || app.ui.direct_selection.escape_hidden != Some(index) {
                if selected {
                    app.ui.direct_selection.anchors.clear();
                    app.ui.direct_selection.segment = None;
                }
                app.ui.direct_selection.escape_hidden = Some(index);
            } else {
                app.ui.selected_path = None;
                app.ui.direct_selection.escape_hidden = None;
            }
            return;
        }
    }
    // Path Selection (#13287): with components of the saved path targeted in the Paths panel
    // selected, a bare Esc deselects the components and keeps the path targeted and drawn, with no
    // History step (the tool's bare Enter also untargets the path). A pixel selection takes the Esc
    // first, above; ⇧Esc and ⌥Esc pass on.
    if !esc_taken
        && app.ui.tool == Tool::PathSelection
        && ctx.input(|i| i.modifiers.is_none())
        && crate::vector_ui::saved_path_components_selected(app)
        && crate::window_keys::take_escape(ctx)
    {
        crate::path_components::deselect_components(app);
        return;
    }
    // + / − pick a Path Operation with the Pen tools and Path Selection (`path_components`).
    crate::path_components::handle_keys(app, ctx);
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "tool_key_default_tests.rs"]
mod tool_key_default_tests;

#[cfg(test)]
#[path = "brush_escape_keeps_selection_tests.rs"]
mod brush_escape_keeps_selection_tests;
