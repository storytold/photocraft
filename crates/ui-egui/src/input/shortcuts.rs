//! Keyboard shortcuts: the notation and lookup of a command's keys, the clipboard key fix, and the
//! per-pass entry that runs the commands the runtime's keys fired.

use craft::keymap::{Chord, Platform};
use craft::ui::runtime::commands::ClipboardHandle;
use egui::{Key, KeyboardShortcut, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

#[cfg(test)]
#[path = "file_new_last_settings_tests.rs"]
mod file_new_last_settings_tests;
#[cfg(test)]
#[path = "shortcut_modifier_order_tests.rs"]
mod shortcut_modifier_order_tests;

/// Clipboard text for a type-edit paste: the installed craft clipboard, else what the host's reader finds (#18254).
/// Call it only when a paste key or command asks for the text: it reads the clipboard each time.
pub(crate) fn type_edit_clipboard_text(ctx: &egui::Context, read: &mut dyn FnMut() -> Option<String>) -> Option<String> {
    if let Ok(Some(text)) = ClipboardHandle::of(ctx).read_text()
        && !text.is_empty()
    {
        return Some(text);
    }
    read().filter(|text| !text.is_empty())
}

/// The host's clipboard text reader as `type_edit_clipboard_text` takes it: a read that fails is no text.
pub(crate) fn services_text_reader(services: &mut crate::Services) -> impl FnMut() -> Option<String> + '_ {
    move || services.clipboard_get_text.as_mut().and_then(|get| get().ok().flatten())
}

/// Ask the window for clipboard text; a real key press gets `Event::Paste` next frame.
fn request_type_edit_paste(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
}

/// Parse `Cmd+Shift+N` style strings. `Cmd` maps to ⌘ on macOS and Ctrl elsewhere.
pub fn parse(s: &str) -> Option<KeyboardShortcut> {
    Chord::parse(s).ok().map(|c| c.to_egui_shortcut())
}

/// Human-readable form for menus, tooltips and inline hints (`Cmd+Shift+N` → `⌘⇧N` on
/// macOS, `Shift+Ctrl+N` elsewhere). Works for lone keys too: `pretty("Alt")` is `⌥`/`Alt`,
/// `pretty("Enter")` is `↩`/`Enter`.
pub fn pretty(s: &str) -> String {
    match Chord::parse(s) {
        Ok(chord) => {
            let display = chord.display(Platform::current());
            if cfg!(target_os = "macos") {
                return display;
            }
            let mut parts = display.split('+').collect::<Vec<_>>();
            sort_modifiers(&mut parts);
            parts.join("+")
        }
        Err(_) => lone_key(s),
    }
}

/// The rank of a modifier in the displayed order outside macOS (Alt, Shift, Ctrl), `None` for a key.
fn modifier_rank(part: &str) -> Option<u8> {
    match part {
        "Alt" => Some(0),
        "Shift" => Some(1),
        "Cmd" | "Ctrl" => Some(2),
        _ => None,
    }
}

/// Puts the modifiers of `parts` in the displayed order: all but the last part, which is the key,
/// or every part when the last is a modifier too (a modifier-only hint like `Shift+Alt`).
fn sort_modifiers(parts: &mut [&str]) {
    let Some(last) = parts.last() else { return };
    let modifier_count = if modifier_rank(last).is_some() { parts.len() } else { parts.len() - 1 };
    parts[..modifier_count].sort_by_key(|part| modifier_rank(part).unwrap_or(u8::MAX));
}

/// A key text that is no chord (`Alt`, `Enter` as the options bar writes them), in the platform's symbols.
fn lone_key(s: &str) -> String {
    let mac = cfg!(target_os = "macos");
    let mut parts = s.split('+').collect::<Vec<_>>();
    if !mac {
        sort_modifiers(&mut parts);
    }
    parts
        .into_iter()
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

/// The command for Edit > Search.
pub const SEARCH_COMMAND: &str = "edit.search";

/// Whether the command gate lets the app receive Search now.
pub fn search_allowed(app: &PhotocraftApp) -> bool {
    crate::menus::search_allowed(app)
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
    let main = effective_shortcut(app, id, default_in_effect(app, id, default_shortcut(id)).as_deref());
    app.session.prefs().alternates(id, main.as_deref())
}

/// `default` as the preferences have it: ⌘H Hides PhotoCraft moves View › Extras to ⌃⌘H.
pub fn default_in_effect(app: &PhotocraftApp, id: &str, default: Option<String>) -> Option<String> {
    app.session.prefs().interface.default_shortcut(id, default.as_deref()).map(str::to_string)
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
        .or_else(|| (id == crate::tool_shortcuts::PREVIEW_MODE).then_some("N"))
        .map(str::to_string)
        .or_else(|| crate::tool_shortcuts::tool(id).and_then(crate::tool_shortcuts::default))
}

/// The filter whose default key, ⌥⌘V, is Paste Text Attributes while type is being edited (#28244).
pub(crate) const TEXT_ATTRIBUTES_KEY_OWNER: &str = "filter.vanishingPoint";

/// Whether ⌥⌘V is Paste Text Attributes now: type is being edited and ⌥⌘V is the filter's only key, as by
/// default. Keys the user set for the filter, a type mask and type on a path keep the filter's command: they are not
/// measured.
pub(crate) fn text_attributes_key(app: &PhotocraftApp) -> bool {
    let own_key = default_shortcut(TEXT_ATTRIBUTES_KEY_OWNER).and_then(|key| Chord::parse(&key).ok());
    if own_key.is_none() || chord(app, TEXT_ATTRIBUTES_KEY_OWNER) != own_key || !effective_alternates(app, TEXT_ATTRIBUTES_KEY_OWNER).is_empty() {
        return false;
    }
    let Some(ed) = crate::type_tool::active_edit(app).filter(|ed| !ed.mask) else { return false };
    let layer = app.session.active().and_then(|st| st.doc.layer(photocraft_doc::LayerId(ed.layer)));
    layer.is_some_and(
        |layer| matches!(&layer.content, photocraft_doc::LayerContent::Text(t) if !matches!(t.shape, photocraft_doc::text::TextShape::Path { .. })),
    )
}

/// View commands that stay live while a dialog is open, so the image can be judged at any zoom and
/// through the proof: Zoom In / Out, Fit on Screen, 100%, Proof Colors and Gamut Warning. They only
/// change how the image is shown, never the document (#14022).
pub const NAV_COMMANDS: [&str; 6] = ["view.zoomIn", "view.zoomOut", "view.fitOnScreen", "view.actualPixels", "view.proofColors", "view.gamutWarning"];

/// The key press a clipboard event stands for outside text fields, with `mods` held: Copy, Cut
/// and Paste are ⌘C, ⌘X and ⌘V (with ⇧/⌥ as held). On Windows egui-winit also sends Cut for
/// Shift+Delete, with or without Ctrl, which are fill shortcuts here (#530, #32807), and none for
/// Ctrl+Shift+X: a Cut with ⇧ is the Delete key.
fn clipboard_press(e: &egui::Event, mods: Modifiers, is_windows: bool) -> Option<(Key, Modifiers)> {
    let held = if mods.command { mods } else { Modifiers::COMMAND };
    match e {
        egui::Event::Copy => Some((Key::C, held)),
        egui::Event::Cut if is_windows && mods.shift => Some((Key::Delete, mods)),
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
/// pixel commands their key presses back: Copy/Cut/Paste become ⌘C/⌘X/⌘V taps, a press and its release (with ⇧/⌥ as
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
/// `read` gives the clipboard text a type-edit paste inserts when the window has no reply to give (#18254).
pub fn clipboard_keys(ctx: &egui::Context, typing: bool, raw: &mut egui::RawInput, read: &mut dyn FnMut() -> Option<String>) {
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
                // Text fields need the clipboard text: read it now when a host can (#18254), else ask the window.
                (false, true) if typing => match type_edit_clipboard_text(ctx, read) {
                    Some(text) => out.push(egui::Event::Paste(text)),
                    None => request_type_edit_paste(ctx),
                },
                // The Insert release that follows is no V release.
                (false, true) => out.extend([press(Key::V, Modifiers::COMMAND), release(Key::V, Modifiers::COMMAND)]),
                _ => out.push(e),
            }
        }
        raw.events = out;
    }
    if typing {
        // A text field copies and pastes on egui's Copy / Cut / Paste events, which egui-winit
        // makes from the window's key and so never sends as key presses. A ⌘C / ⌘X / ⌘V press
        // here is the Mac menu's key equivalent (AppKit takes the key while Edit › Copy, Cut or
        // Paste is enabled), which a text field ignores: pasting text worked only while
        // PhotoCraft's own clipboard was empty. Give those presses back as the events. Paste reads
        // the clipboard text now when a host can (#18254, automation has no window paste reply);
        // otherwise it asks the window, which arrives as a Paste event next frame.
        raw.events.retain_mut(|e| {
            let egui::Event::Key { key, pressed: true, modifiers: m, .. } = *e else { return true };
            if !m.command || m.alt || m.shift {
                return true;
            }
            match key {
                Key::C => *e = egui::Event::Copy,
                Key::X => *e = egui::Event::Cut,
                Key::V => {
                    if let Some(text) = type_edit_clipboard_text(ctx, read) {
                        *e = egui::Event::Paste(text);
                        return true;
                    }
                    request_type_edit_paste(ctx);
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
        }
        if text_selected && plain_copy(&e, mods) {
            out.push(egui::Event::Copy);
            continue;
        }
        if let Some((key, held)) = clipboard_press(&e, mods, cfg!(target_os = "windows")) {
            if key == Key::V {
                ctx.data_mut(|d| {
                    d.insert_temp(seen, true);
                    d.remove_temp::<bool>(plain_v);
                });
            }
            if unpaired.take_if(|k| *k == key).is_none() {
                out.extend([press(key, held), release(key, held)]);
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
                    ctx.data_mut(|d| {
                        d.insert_temp(seen, true);
                        d.remove_temp::<bool>(plain_v);
                    });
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
    raw.events = out;
}

/// The frame's key call, once per pass: runs the commands the runtime's keys fired in the pass before
/// ([`crate::shortcut_dispatch::run_fired`]), then the held-key work of the app; Escape is [`escape_keys`]'s. The fired list is taken,
/// so a second pass in one frame runs only what its own input fired. The main window runs no shortcuts while the
/// screen color picker is open.
pub fn handle(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let fired = std::mem::take(&mut app.framework.fired);
    let declined = std::mem::take(&mut app.framework.declined);
    if crate::screen_picker::busy(app) {
        return;
    }
    crate::shortcut_dispatch::run_fired(app, ctx, &fired);
    crate::shortcut_dispatch::report_declined(app, ctx, &declined);
    // An edit that ended by a command (a Commit chord pressed in a document window) leaves no editor with the keyboard.
    if app.ui.text_edit.is_none() {
        crate::type_tool::clear_editor_keyboard(ctx);
    }
    // A held tool letter released: a temporary tool gives the previous one back (#2672).
    crate::spring_tools::tick(app, ctx);
    // However the tool was picked (toolbar, flyout, shortcut, automation), its group's key and its
    // toolbar slot bring it back later (#2608). A temporary tool is no choice, so it isn't noted.
    app.ui.remember_group_tool(crate::tool_memory::selected(app));
    // Gradient tool: bare Enter opens or closes the preset picker at the pointer (#17545).
    super::gradient_enter::handle(app, ctx);
    crate::canvas::compare_split::enter_key(app, ctx);
    // Show all objects belongs to the Object Selection tool: another tool turns it off (#18430).
    crate::object_finder::show_all_ends_with_tool(app);
}

/// Esc closes the Match Font or the Find and Replace window, which stay open beside the document.
pub(crate) fn palette_escape(app: &mut PhotocraftApp, ctx: &egui::Context) -> bool {
    crate::dialogs::match_font_ui::escape(app, ctx) || crate::dialogs::find_replace_ui::escape(app, ctx)
}

/// Asks for a main window frame after the keys of another window: the commands they fire, a letter's release included
/// (`spring_tools`), run in that frame, which nothing else asks for (#16897).
pub(crate) struct WakeMainWindow;

impl egui::Plugin for WakeMainWindow {
    fn debug_name(&self) -> &'static str {
        "photocraft.wake_main_window"
    }

    fn input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        if input.viewport_id != egui::ViewportId::ROOT && input.events.iter().any(|event| matches!(event, egui::Event::Key { .. })) {
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
    }
}

/// The app's own keys in a document's OS window, whose input never reaches the main window's passes (#16897): what the
/// frame does around the main window's UI, in its order, around `canvas`, that window's, which shows the view `key`. A
/// window drawn in the main viewport shares the main window's input, which the frame reads itself.
pub(crate) fn around_document_window<R>(
    app: &mut PhotocraftApp,
    ctx: &egui::Context,
    key: crate::state::ViewKey,
    canvas: impl FnOnce(&mut PhotocraftApp) -> R,
) -> R {
    crate::type_tool::note_editor_keyboard(ctx, false);
    if ctx.viewport_id() == egui::ViewportId::ROOT || crate::screen_picker::busy(app) {
        return canvas(app);
    }
    // The job of the document in this window, never another document's, which only the main window shows.
    let job = app.session.job_on(key.doc);
    crate::jobs_ui::escape(app, ctx, job);
    if crate::actions::playback::escape(app, ctx) {
        crate::actions::playback::stop(app);
    }
    // The picker shows on the front view's canvas only. A window that comes to the front in this pass (its focus gain and
    // the key arrive together) reads the key once its canvas has made its view the front one.
    let front = crate::canvas::document_windows::active_key(app) == Some(key);
    if front {
        super::gradient_enter::handle(app, ctx);
    }
    let out = canvas(app);
    let now_front = crate::canvas::document_windows::active_key(app) == Some(key);
    if !front && now_front {
        super::gradient_enter::handle(app, ctx);
    }
    if now_front {
        crate::canvas::compare_split::enter_key(app, ctx);
    }
    if !palette_escape(app, ctx) {
        escape_keys_on(app, ctx, Some(key));
    }
    out
}

/// Esc and the view keys. The UI pass runs it last (`ui_body`), so the canvas's
/// sessions and tools, the dialogs and every other UI that takes Esc have had it first, and only what they left
/// reaches the window's intents. The main window takes none while the screen color picker is open, and a foreground
/// save (Save in Background off, #6207) blocks the app until the file is written: only Esc reaches it, to cancel
/// while it still encodes (see `jobs_ui::tick`).
pub fn escape_keys(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let view = crate::canvas::document_windows::active_key(app);
    escape_keys_on(app, ctx, view);
}

/// Whether the performance report runs: Esc stops it (`perf_report::tick`) and does nothing else,
/// and the tools and brushes it takes up are not remembered as the user's.
pub(crate) fn measuring(app: &PhotocraftApp) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    return crate::perf_report::busy(app);
    #[cfg(target_arch = "wasm32")]
    {
        let _ = app;
        false
    }
}

/// [`escape_keys`] of a window that shows the view `view`, the one an idle Esc straightens.
fn escape_keys_on(app: &mut PhotocraftApp, ctx: &egui::Context, view: Option<crate::state::ViewKey>) {
    if crate::screen_picker::busy(app) || crate::jobs_ui::foreground_save(app).is_some() || measuring(app) {
        return;
    }
    handle_escape_and_view_keys(app, ctx, view);
}

/// Esc (reset a rotated view, else leave Full Screen Mode, else deselect unless the tool keeps the selection), the
/// Freeform Pen, Add, Delete and Convert Point and Path Selection Esc stages, and the `+` / `−` path operations.
/// Runs last, so every state that owns Esc has already had its chance.
fn handle_escape_and_view_keys(app: &mut PhotocraftApp, ctx: &egui::Context, view: Option<crate::state::ViewKey>) {
    // A Properties Levels/Curves eyedropper: Esc disarms it.
    if !app.dialog_open() && crate::layer_picker::armed(app).is_some() && crate::window_keys::take_escape(ctx) {
        crate::layer_picker::cancel(app);
        return;
    }
    if crate::canvas::compare_split::escape_key(app, ctx) {
        return;
    }
    // Esc with no active operation resets a rotated view, else leaves Full Screen Mode, else deselects (#2674), like
    // ⌘D, except with the tools that keep the selection (`keeps_selection` below).
    // The key is never taken from a state that handles Esc itself: a gesture on the canvas (a
    // marquee being drawn, a Direct Selection drag on an anchor, whose release is still to come,
    // #13072), inline type, the Search panel's field (drawn in the main window, so its focus holds Esc there only,
    // not in a document's own OS window), the canvas menu, the brush picker, Rotate View, any dialog
    // and any open popup (flyouts and menus included).
    let esc_taken = crate::canvas::tools::in_gesture(app)
        || crate::direct_select::editing(app)
        || app.ui.text_edit.is_some()
        || (app.ui.palette.focused && ctx.viewport_id() == egui::ViewportId::ROOT)
        || app.ui.canvas_tool_menu.is_some()
        || app.ui.brush_picker.is_some()
        || app.ui.tool == Tool::RotateView
        || app.dialog_open()
        || ctx.any_popup_open();
    // A rotated view takes the first idle Esc (#13607), before leaving full screen or deselecting.
    // Rotate View handles its own Escape (its canvas tool), where it also ends a rotation drag.
    if !esc_taken
        && let Some(view) = view.and_then(|key| crate::canvas::document_windows::view_mut(app, key))
        && view.rotation != 0.0
        && crate::window_keys::take_escape(ctx)
    {
        view.rotation = 0.0;
        return;
    }
    // Only Full Screen Mode returns to Standard (#4116). Full Screen Mode With Menu Bar keeps the mode, as in the
    // reference application (#31531), and Esc goes on as in Standard. The shell brings the window to the mode it
    // binds, and the Screen Mode check follows it.
    if !esc_taken && app.ui.view.screen_mode == craft::ui::shell::ScreenMode::FullScreen && crate::window_keys::take_escape(ctx) {
        app.ui.view.screen_mode = craft::ui::shell::ScreenMode::Standard;
        return;
    }
    // An action paused at its Crop step cancels on an Esc the overlay did not take, as in the first pass after the
    // pause, before the Crop tool has a frame to take it.
    if !esc_taken && crate::crop_ui::paused_at_crop(app) && crate::window_keys::take_escape(ctx) {
        crate::crop_ui::discard(app);
        return;
    }
    // The Brush, the Pencil, the Selection Brush, the Move, the Content-Aware Move, the Dodge and the Blur tool, the
    // marquees and the Lasso leave the selection alone on an idle Esc, as the reference application does (#17609,
    // #33022, #20341, #28387, #33338, #33060, #34073, #33502, #33404).
    let keeps_selection = matches!(
        app.ui.tool,
        Tool::Brush
            | Tool::Pencil
            | Tool::SelectionBrush
            | Tool::Move
            | Tool::ContentAwareMove
            | Tool::Dodge
            | Tool::Blur
            | Tool::RectMarquee
            | Tool::EllipseMarquee
            | Tool::SingleRowMarquee
            | Tool::SingleColumnMarquee
            | Tool::Lasso
    );
    if !esc_taken && !keeps_selection && app.session.active().is_some_and(|st| st.doc.selection.is_some()) && crate::window_keys::take_escape(ctx) {
        if let Err(e) = app.run("select.deselect", json!({})) {
            app.ui.status = e;
            app.ui.status_error = true;
        }
        return;
    }
    // Freeform Pen on the Work Path (#33955): Esc hides its anchors, then deselects it. Only a bare Esc was measured.
    if !esc_taken && ctx.input(|i| i.modifiers.is_none()) && crate::vector_ui::freeform_escapes_work_path(app) && crate::window_keys::take_escape(ctx) {
        crate::vector_ui::freeform_escape(app);
        return;
    }
    // Add (#12728), Delete (#12773) and Convert Point (#12745): Esc first hides the targeted saved
    // path's anchors while keeping it selected, then deselects the path. The first Esc clears
    // the selection only on that path (#13072).
    if !esc_taken
        && matches!(app.ui.tool, Tool::AddAnchorPoint | Tool::DeleteAnchorPoint | Tool::ConvertPoint)
        && let Some((index, _)) = crate::vector_ui::selected_saved_path_index(app)
    {
        // A first Esc of another tool does not count: this tool starts at its own first Esc.
        crate::direct_select::clear_stale_escape(app);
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
                app.ui.direct_selection.escape_tool = Some(app.ui.tool);
            } else {
                app.ui.selected_path = None;
                app.ui.direct_selection.escape_hidden = None;
                app.ui.direct_selection.escape_tool = None;
            }
            return;
        }
    }
    // Add Anchor Point (#33102) and Convert Point (#12745) on the active shape layer's own path, and Convert Point on the
    // Work Path: Esc deselects the anchors, then puts the path away. Only a bare Esc was measured.
    if !esc_taken
        && ctx.input(|i| i.modifiers.is_none())
        && let Some(target) = crate::direct_select::escape_put_away_target(app)
        && crate::window_keys::take_escape(ctx)
    {
        crate::direct_select::escape_put_away(app, target);
        return;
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
#[path = "tool_key_hidden_tests.rs"]
mod tool_key_hidden_tests;

#[cfg(test)]
#[path = "shared_tool_letter_tests.rs"]
mod shared_tool_letter_tests;

#[cfg(test)]
#[path = "brush_escape_keeps_selection_tests.rs"]
mod brush_escape_keeps_selection_tests;

#[cfg(test)]
#[path = "move_escape_keeps_selection_tests.rs"]
mod move_escape_keeps_selection_tests;

#[cfg(test)]
#[path = "repeat_clipboard_keys_tests.rs"]
mod repeat_clipboard_keys_tests;
