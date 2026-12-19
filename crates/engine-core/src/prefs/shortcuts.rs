use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{BTreeMap, Preferences, Value};

/// Most further keys one command may hold; Photoshop's own defaults use one.
pub const MAX_ALTERNATES: usize = 8;

/// Validate and normalise a command's alternate keys: a list of shortcut strings (a single
/// string is a one-key list, `""` none).
pub fn alternate_keys(v: &Value) -> std::result::Result<Vec<String>, String> {
    let items: Vec<&Value> = match v {
        Value::String(s) if s.is_empty() => Vec::new(),
        Value::String(_) => vec![v],
        Value::Array(a) => a.iter().collect(),
        _ => return Err("alternate shortcuts are a list of shortcuts (e.g. [\"F3\"])".into()),
    };
    if items.len() > MAX_ALTERNATES {
        return Err(format!("at most {MAX_ALTERNATES} alternate shortcuts (got {})", items.len()));
    }
    let mut out: Vec<String> = Vec::with_capacity(items.len());
    for item in items {
        let s = item.as_str().ok_or_else(|| format!("alternate shortcut `{item}` must be a string"))?;
        let n = normalize_shortcut(s).ok_or_else(|| format!("`{s}` is not a valid shortcut (e.g. Cmd+Shift+N, F7)"))?;
        if !out.contains(&n) {
            out.push(n);
        }
    }
    Ok(out)
}

// ------------------------------------------------------------------ shortcuts

/// Canonical spelling of a shortcut: modifiers in `Cmd+Ctrl+Alt+Shift` order, key last
/// (single characters upper-cased). `None` if it has no key or an unknown modifier.
pub fn normalize_shortcut(s: &str) -> Option<String> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let (mut cmd, mut ctrl, mut alt, mut shift) = (false, false, false, false);
    let mut key: Option<String> = None;
    // A trailing "+" or "-" key is spelled "Cmd++" or "Cmd-".
    let (body, plus_key, minus_key) = if s.ends_with("++") || s == "+" || s.ends_with('+') {
        (s.trim_end_matches('+'), true, false)
    } else if s.ends_with('-') {
        (s.trim_end_matches('-'), false, true)
    } else {
        (s, false, false)
    };
    for part in body.split('+').filter(|p| !p.is_empty()) {
        match part.to_ascii_lowercase().as_str() {
            "cmd" | "command" | "⌘" | "meta" | "super" => cmd = true,
            "ctrl" | "control" | "⌃" => ctrl = true,
            "alt" | "option" | "opt" | "⌥" => alt = true,
            "shift" | "⇧" => shift = true,
            _ => {
                if key.is_some() {
                    return None;
                }
                let k = if part.chars().count() == 1 { part.to_uppercase() } else { capitalize(part) };
                key = Some(k);
            }
        }
    }
    if plus_key {
        if key.is_some() {
            return None;
        }
        key = Some("+".into());
    }
    if minus_key {
        if key.is_some() {
            return None;
        }
        key = Some("-".into());
    }
    let key = key?;
    let mut out = Vec::new();
    if cmd {
        out.push("Cmd");
    }
    if ctrl {
        out.push("Ctrl");
    }
    if alt {
        out.push("Alt");
    }
    if shift {
        out.push("Shift");
    }
    let mut s = out.join("+");
    if !s.is_empty() {
        s.push('+');
    }
    s.push_str(&key);
    Some(s)
}

/// Key names spelled with more than one capital (egui's `Key::name`): Title case would turn
/// `PageUp` into `Pageup`, which no key matches, so a binding saved that way never fired (#6827).
const MULTI_WORD_KEYS: [&str; 8] =
    ["PageUp", "PageDown", "OpenBracket", "CloseBracket", "OpenCurlyBracket", "CloseCurlyBracket", "BrowserBack", "IntlBackslash"];

fn capitalize(s: &str) -> String {
    if let Some(k) = MULTI_WORD_KEYS.iter().find(|k| k.eq_ignore_ascii_case(s)) {
        return (*k).to_string();
    }
    let mut c = s.chars();
    match c.next() {
        Some(f) if f.is_ascii_alphabetic() => {
            let rest: String = c.collect();
            // Function keys stay upper-case (F1…F24); named keys are Title case.
            if f.eq_ignore_ascii_case(&'f') && rest.chars().all(|c| c.is_ascii_digit()) && !rest.is_empty() {
                format!("F{rest}")
            } else {
                format!("{}{}", f.to_ascii_uppercase(), rest.to_ascii_lowercase())
            }
        }
        _ => s.to_string(),
    }
}

/// The Mixer Brush's commands Keyboard Shortcuts lists together in its Tools section, as the
/// reference does (#11959): Load and Clean, then the Auto-Load, Auto-Clean and Sample All Layers
/// switches. None has a default key.
pub const MIXER_BRUSH_COMMANDS: [&str; 5] =
    ["brush.mixer.load", "brush.mixer.clean", "brush.mixer.autoLoad", "brush.mixer.autoClean", "brush.mixer.sampleAllLayers"];

/// Hold-and-release gestures (#249): temporary tools that last while their key is held and give
/// the previous tool back on release. They are bound like shortcuts (Edit › Keyboard Shortcuts ›
/// Tools › Temporary, `edit.keyboardShortcuts`) but held rather than pressed, so they are not
/// commands; the UI reads their keys through [`Preferences::shortcut`]. While a selection or
/// shape is being dragged, the Hand key repositions it instead of panning (Photoshop's Space).
/// The erase key keeps the Brush or Pencil and makes its strokes erase (Photoshop's `~`).
pub const TEMPORARY_TOOLS: &[(&str, &str, &str)] = &[
    ("tools.temporary.hand", "Hand Tool (hold)", "Space"),
    ("tools.temporary.zoomIn", "Zoom In (hold, drag to scrub)", "Cmd+Space"),
    ("tools.temporary.zoomOut", "Zoom Out (hold)", "Alt+Space"),
    ("tools.temporary.erase", "Erase with Brush or Pencil (hold)", "`"),
];

/// Photoshop's second default keys (#3665): (command, key). Each command keeps its main key
/// (the one its menu shows) and answers these as well, as in Photoshop's default set: the
/// legacy function keys F2 Cut, F3 Copy, F4 Paste and Shift+F7 Inverse; Shift+Backspace
/// (Shift+Delete on a Mac) for Fill; ⌘+ beside ⌘= for Zoom In; and off the Mac, Ctrl+F4 beside
/// Ctrl+W for Close (Windows' close-document key; macOS keeps Ctrl+F4 for window focus).
/// Also Alt+Ctrl+0 beside Ctrl+1 for 100% and F9 beside Alt+F9 for Window > Actions (#11396;
/// measured on Windows, so the Mac gets the usual Cmd mapping of the first). Cmd+Alt+Space beside Alt+Space for the
/// held Zoom Out, so the two modifiers may go down before Space.
pub const ALTERNATE_SHORTCUTS: &[(&str, &str)] = &[
    ("edit.cut", "F2"),
    ("edit.copy", "F3"),
    ("edit.paste", "F4"),
    ("edit.fill", "Shift+Backspace"),
    ("select.inverse", "Shift+F7"),
    ("view.zoomIn", "Cmd++"),
    ("view.actualPixels", "Cmd+Alt+0"),
    ("window.panel.actions", "F9"),
    // Cmd+Alt held together with Space: Zoom Out, as the Alt that turns a held Cmd+Space Zoom In around.
    ("tools.temporary.zoomOut", "Cmd+Alt+Space"),
    #[cfg(not(target_os = "macos"))]
    ("file.close", "Cmd+F4"),
];

/// Use Legacy Undo Shortcuts (#14319): the undo keys of a run started with it on, as the
/// reference application documents them. ⌘Z toggles Undo/Redo (Toggle Last State), ⌥⌘Z is Step
/// Backward and ⇧⌘Z Step Forward; Undo and Redo themselves have no key then. `Cmd` is Ctrl off
/// the Mac, as everywhere.
pub const LEGACY_UNDO_SHORTCUTS: &[(&str, Option<&str>)] = &[
    ("edit.undo", None),
    ("edit.redo", None),
    ("edit.toggleLastState", Some("Cmd+Z")),
    ("history.stepBackward", Some("Cmd+Alt+Z")),
    ("history.stepForward", Some("Cmd+Shift+Z")),
];

/// The default key of `id` in this run: [`LEGACY_UNDO_SHORTCUTS`] when the run started with Use
/// Legacy Undo Shortcuts on and `id` is one of them, else `default`.
pub fn undo_key<'a>(id: &str, default: Option<&'a str>, legacy: bool) -> Option<&'a str> {
    match LEGACY_UNDO_SHORTCUTS.iter().find(|(c, _)| legacy && *c == id) {
        Some((_, key)) => *key,
        None => default,
    }
}

/// The channel slots the ⌘-digit keys reach, slot 2 being the composite: `channel.target.slot3`…`slot11` target the
/// colour channels and then the alpha channels, `channel.load.slot3`…`slot11` load the same channels as a selection.
/// Slots 10 and 11 have no default key; only the legacy keys reach them.
pub const TARGET_SLOTS: [&str; 9] = [
    "channel.target.slot3",
    "channel.target.slot4",
    "channel.target.slot5",
    "channel.target.slot6",
    "channel.target.slot7",
    "channel.target.slot8",
    "channel.target.slot9",
    "channel.target.slot10",
    "channel.target.slot11",
];

/// [`TARGET_SLOTS`]' Load Selection twins.
pub const LOAD_SLOTS: [&str; 9] = [
    "channel.load.slot3",
    "channel.load.slot4",
    "channel.load.slot5",
    "channel.load.slot6",
    "channel.load.slot7",
    "channel.load.slot8",
    "channel.load.slot9",
    "channel.load.slot10",
    "channel.load.slot11",
];

/// How Use Legacy Channel Shortcuts lays out a document's channel keys (#14325, #18436).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LegacyChannelLayout {
    /// RGB, CMYK and Lab: ⌘` the composite, ⌘1 the first colour channel, then the next channels, colour then alpha.
    Color,
    /// Grayscale: ⌘` and ⌘1 the Gray channel (the composite), ⌘2 the first alpha channel.
    Gray,
}

/// The layout the legacy channel keys take in a `mode` document; `None` for the modes the reference application
/// wasn't measured in (Bitmap, Indexed, Multichannel, Duotone), which keep the default keys.
pub fn legacy_channel_layout(mode: photocraft_color::ColorMode) -> Option<LegacyChannelLayout> {
    use photocraft_color::ColorMode;
    match mode {
        ColorMode::Rgb | ColorMode::Cmyk | ColorMode::Lab => Some(LegacyChannelLayout::Color),
        ColorMode::Grayscale => Some(LegacyChannelLayout::Gray),
        _ => None,
    }
}

/// The slot (2 the composite, 3… the channels) the legacy key ⌘`digit` reaches in `layout`; `digit` 0 stands for ⌘`.
/// ⌘1 is the composite in Grayscale, where the composite is the one colour channel. `None` past ⌘9.
pub fn legacy_channel_slot(layout: LegacyChannelLayout, digit: usize) -> Option<usize> {
    let slot = match (layout, digit) {
        (_, 0) | (LegacyChannelLayout::Gray, 1) => 2,
        (LegacyChannelLayout::Color, n) => n + 2,
        (LegacyChannelLayout::Gray, n) => n + 1,
    };
    (digit <= 9).then_some(slot)
}

/// The legacy key of `slot` in `layout`, as an error or the Channels panel names it: the digit, or `` ` `` for a
/// composite no digit reaches; `None` for a slot no legacy key reaches.
pub fn legacy_channel_key(layout: LegacyChannelLayout, slot: usize) -> Option<String> {
    let digit = (1..=9).chain([0]).find(|&digit| legacy_channel_slot(layout, digit) == Some(slot))?;
    Some(if digit == 0 { "`".to_string() } else { digit.to_string() })
}

/// The keys Use Legacy Channel Shortcuts binds in `layout` (#14325, #18436), in our notation: ⌘` and ⌘1…⌘9 target the
/// channels ([`legacy_channel_slot`]), and the same keys with ⌥ load them as a selection (⌥⌘` the composite's
/// luminosity). They take the default ⌘-digit and ⌥⌘-digit keys of 100%, the composite, Load Luminosity and the
/// channel slots: ⌘1 no longer zooms to 100%, though the View menu and Edit › Keyboard Shortcuts still show ⌘1
/// beside 100% (measured). Dispatch only: the commands keep their keys everywhere they are shown.
pub fn legacy_channel_shortcuts(layout: LegacyChannelLayout) -> Vec<(String, &'static str)> {
    let mut keys = Vec::new();
    for digit in 0..=9 {
        let Some(slot) = legacy_channel_slot(layout, digit) else { continue };
        let key = if digit == 0 { "`".to_string() } else { digit.to_string() };
        let (target, load) = match slot {
            2 => ("channel.target.composite", "select.loadLuminosity"),
            n => (TARGET_SLOTS[n - 3], LOAD_SLOTS[n - 3]),
        };
        keys.push((format!("Cmd+{key}"), target));
        keys.push((format!("Cmd+Alt+{key}"), load));
    }
    keys
}

/// Commands whose default ⌘-digit and ⌥⌘-digit keys the legacy channel keys take over: View › 100% (⌘1), the
/// composite (⌘2), Load Luminosity (⌥⌘2) and the channel slots (⌘3…⌘9) with their loads.
pub fn replaced_by_legacy_channel_keys(id: &str) -> bool {
    matches!(id, "view.actualPixels" | "channel.target.composite" | "select.loadLuminosity")
        || id.starts_with("channel.target.slot")
        || id.starts_with("channel.load.slot")
}

/// A command's default alternate keys ([`ALTERNATE_SHORTCUTS`], and a workspace key's further defaults).
pub fn default_alternates(id: &str) -> impl Iterator<Item = &'static str> + '_ {
    let taskspace = super::taskspaces::taskspace_key(id).map(|k| k.defaults.get(1..).unwrap_or_default()).unwrap_or_default();
    ALTERNATE_SHORTCUTS.iter().filter(move |(c, _)| *c == id).map(|(_, sc)| *sc).chain(taskspace.iter().copied())
}

/// Keys the system takes before the app sees them (switching apps, closing the window, force
/// quit): `edit.keyboardShortcuts` won't bind them, as Photoshop won't. `sc` is in our notation,
/// where `Cmd` is Ctrl off the Mac.
pub fn reserved_shortcut(sc: &str) -> bool {
    let Some(n) = normalize_shortcut(sc) else { return false };
    let reserved: &[&str] = if cfg!(target_os = "macos") {
        &["Cmd+Tab", "Cmd+Shift+Tab", "Cmd+Alt+Escape", "Cmd+`"]
    } else if cfg!(target_os = "windows") {
        &["Alt+Tab", "Alt+Shift+Tab", "Alt+F4", "Cmd+Alt+Delete", "Cmd+Escape", "Cmd+Shift+Escape"]
    } else {
        // Linux and the BSDs: window switching and closing, and the virtual consoles.
        &[
            "Alt+Tab",
            "Alt+Shift+Tab",
            "Alt+F4",
            "Cmd+Alt+Delete",
            "Cmd+Alt+F1",
            "Cmd+Alt+F2",
            "Cmd+Alt+F3",
            "Cmd+Alt+F4",
            "Cmd+Alt+F5",
            "Cmd+Alt+F6",
            "Cmd+Alt+F7",
            "Cmd+Alt+F8",
            "Cmd+Alt+F9",
            "Cmd+Alt+F10",
            "Cmd+Alt+F11",
            "Cmd+Alt+F12",
        ]
    };
    reserved.iter().filter_map(|r| normalize_shortcut(r)).any(|r| r == n)
}

/// The reference application's refusal of a menu command's key with neither Ctrl nor an F-key (#14307), `{key}` the
/// key pressed. Two spaces after the first sentence, as measured.
pub const INVALID_MENU_KEY: &str = "{key} is an invalid shortcut.  Menu commands must include Ctrl and/or an F-key in their shortcuts.";

/// The reference application's refusal of a tool's key that is not a letter A-Z (#14308), `{key}` the key pressed.
/// Two spaces after the first sentence, as measured.
pub const INVALID_TOOL_KEY: &str = "{key} is an invalid shortcut.  You can only use A-Z for tool shortcuts.";

/// Whether `sc` (our notation) may be a tool's key: a letter A-Z, alone or with Shift (#14308). Ctrl, Cmd and Alt,
/// F-keys, digits and punctuation are refused. Text that is no key at all is left to the other checks.
pub fn tool_key_allowed(sc: &str) -> bool {
    if let Ok(c) = craft::keymap::Chord::parse(sc) {
        return c.key.is_letter() && !c.mods.cmd && !c.mods.ctrl && !c.mods.alt;
    }
    let Some(n) = normalize_shortcut(sc) else { return true };
    let key = n.strip_prefix("Shift+").unwrap_or(&n);
    key.len() == 1 && key.bytes().all(|b| b.is_ascii_uppercase())
}

/// The key a tool stores for `sc` (our notation) when that differs from `sc`: Shift with a letter is the letter alone,
/// as the reference application stores it (#14308). `None` keeps `sc` as given.
pub fn tool_key_stored(sc: &str) -> Option<String> {
    let n = normalize_shortcut(sc)?;
    let key = n.strip_prefix("Shift+")?;
    (key.len() == 1 && key.bytes().all(|b| b.is_ascii_uppercase())).then(|| key.to_owned())
}

/// Whether a binding may be a tool's key, as [`tool_key_allowed`] reads our notation: a single press of a letter
/// A-Z, alone or with Shift.
pub fn tool_binding_allowed(binding: &craft::keymap::Binding) -> bool {
    let t = &binding.trigger;
    t.chord().is_some_and(|c| c.key.is_letter() && !c.mods.cmd && !c.mods.ctrl && !c.mods.alt) && !t.is_hold()
}

/// Takes out of an imported set (a `.kys` file) every key it gives a tool that is not a letter A-Z (#14308), and
/// returns them as `<item>: <key>` for the message that says so. Which entries are tools is read from the commands
/// `keymap` matches them to, so the other rows of the source's Tools list (the colour keys, the brush size keys) keep
/// their keys. A tool whose keys all go keeps the key it has.
pub fn drop_invalid_tool_keys(set: &mut craft::keymap::ForeignSet, keymap: &craft::keymap::Keymap, options: &craft::keymap::ImportOptions) -> Vec<String> {
    let plan = craft::keymap::plan(set, keymap, options);
    let mut refused: Vec<(String, craft::keymap::Trigger)> = Vec::new();
    for planned in &plan.commands {
        if !keymap.bindable(&planned.command).is_some_and(|def| matches!(def.kind, craft::keymap::CommandKind::Tool { .. })) {
            continue;
        }
        refused.extend(planned.bindings.iter().filter(|b| !tool_binding_allowed(&b.binding)).map(|b| (b.item.clone(), b.binding.trigger)));
    }
    let mut dropped = Vec::new();
    for entry in &mut set.entries {
        let item = entry.item();
        entry.keys.retain(|key| {
            let gone = key.trigger.as_ref().is_ok_and(|t| refused.iter().any(|(i, r)| *i == item && r == t));
            if gone {
                dropped.push(format!("{item}: {}", key.text));
            }
            !gone
        });
    }
    dropped
}

/// Whether `sc` (our notation) may be a menu command's key: it holds Ctrl (`Cmd`, or the Mac's own `Ctrl`) or its key
/// is an F-key, with or without modifiers (#14307). Text that is no key at all is left to the other checks.
pub fn menu_key_allowed(sc: &str) -> bool {
    // The shared chord parser also reads modifiers glued to the key as glyphs (`⌘A`, `⇧F5`), which
    // `normalize_shortcut` keeps as one key name.
    if craft::keymap::Chord::parse(sc).is_ok_and(|c| c.mods.cmd || c.mods.ctrl || c.is_function_key()) {
        return true;
    }
    let Some(n) = normalize_shortcut(sc) else { return true };
    let mut key = n.as_str();
    let mut ctrl = false;
    // `normalize_shortcut` writes the modifiers first, in this order; a "+" key is spelled "Cmd++".
    for (prefix, is_ctrl) in [("Cmd+", true), ("Ctrl+", true), ("Alt+", false), ("Shift+", false)] {
        if let Some(rest) = key.strip_prefix(prefix)
            && !rest.is_empty()
        {
            key = rest;
            ctrl |= is_ctrl;
        }
    }
    ctrl || is_function_key(key)
}

/// `F1` to `F35`.
fn is_function_key(key: &str) -> bool {
    key.strip_prefix('F').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=35).contains(&n)) && !key.starts_with("F0")
}

/// Whether `id` is a command in PhotoCraft's menus, whose keys must hold Ctrl or an F-key (#14307). Tools, held tools
/// and commands outside the menus (Tab, D, X, the bracket keys) keep any key.
pub fn is_menu_command(id: &str) -> bool {
    MENU_ONLY_COMMANDS.contains(&id)
        || bindable_items().any(|(b, _, menu, _, kind)| b == id && kind == BindKind::Command && menu.first().is_some_and(|top| *top != "Tools"))
}

/// Commands the menu bar lists (Layer › Vector Mask, Layer › Rasterize › Vector Mask and Shape, Layer › Combine Shapes,
/// Select › Convert to Shape, Window › Workspace) whose engine definition has no menu path, or that are not bindable
/// items at all, so the path alone doesn't show them as menu commands. `type.togglePointParagraph` has no menu item
/// either, but the dialog files its row under Type beside the two convert commands, so it takes the same key rule.
const MENU_ONLY_COMMANDS: [&str; 17] = [
    "layer.vectorMask.revealAll",
    "layer.vectorMask.hideAll",
    "layer.vectorMask.currentPath",
    "layer.vectorMask.enabled",
    "layer.vectorMask.linked",
    "layer.rasterize.vectorMask",
    "layer.rasterize.shape",
    "layer.combineShapes.unite",
    "layer.combineShapes.subtractFrontShape",
    "layer.combineShapes.intersectShapeAreas",
    "layer.combineShapes.excludeOverlappingShapes",
    "select.convertToShape",
    "workspace.reset",
    "workspace.new",
    "workspace.delete",
    "workspace.lock",
    "type.togglePointParagraph",
];

/// Whether `sc` is one of `id`'s own default keys (main or further). A menu command keeps the keys it ships with
/// (Quick Mask's Q, Fill's Shift+Backspace) even where the rule would refuse them.
pub fn is_default_key(id: &str, sc: &str) -> bool {
    let Some(n) = normalize_shortcut(sc) else { return false };
    // The chord parser also matches spellings with glued glyphs (`⇧Backspace` for `Shift+Backspace`).
    let chord = craft::keymap::Chord::parse(sc).ok();
    let main = bindable_items().find(|item| item.0 == id).and_then(|item| item.3);
    main.into_iter()
        .chain(default_alternates(id))
        .any(|k| normalize_shortcut(k).is_some_and(|k| k == n) || chord.is_some_and(|c| craft::keymap::Chord::parse(k).ok() == Some(c)))
}

/// What a bindable id is: a command (the engine's or the shell's), a tool, or a held tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindKind {
    Command,
    Tool,
    Hold,
}

/// Every bindable id: (id, label, menu path, default key, kind). The engine's commands, the
/// shell's ([`crate::shell_commands::SHELL_COMMANDS`]), the tools and the held temporary tools,
/// so Edit › Keyboard Shortcuts works the same with or without the app's UI.
pub fn bindable_items() -> impl Iterator<Item = (&'static str, &'static str, &'static [&'static str], Option<&'static str>, BindKind)> {
    let engine = crate::command_specs().iter().map(|c| (c.id, c.label, c.menu, c.shortcut, BindKind::Command));
    let shell = crate::shell_commands::SHELL_COMMANDS.iter().map(|c| (c.0, c.1, c.2, c.3, BindKind::Command));
    let tools = crate::shell_commands::TOOLS.iter().map(|t| (t.0, t.1, &["Tools"][..], t.2, BindKind::Tool));
    let hold = TEMPORARY_TOOLS.iter().map(|t| (t.0, t.1, &["Tools", "Temporary"][..], Some(t.2), BindKind::Hold));
    engine.chain(shell).chain(tools).chain(hold)
}

/// Every bindable id with its default.
pub(super) fn bindable() -> impl Iterator<Item = (&'static str, Option<&'static str>)> {
    bindable_items().map(|i| (i.0, i.3))
}

pub(super) fn is_tool(id: &str) -> bool {
    crate::shell_commands::tool_default(id).is_some()
}

/// Whether `id` picks a tool: a toolbar tool, or a tool of a workspace (#25170). Their keys are letters.
pub(super) fn is_tool_key(id: &str) -> bool {
    is_tool(id) || super::taskspaces::taskspace_key(id).is_some_and(|k| k.is_tool())
}

/// Shortcuts bound to more than one command: (shortcut, ids). `bindings` are (id, shortcut).
pub fn conflicts<'a>(bindings: impl IntoIterator<Item = (&'a str, &'a str)>) -> Vec<(String, Vec<String>)> {
    let mut by: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (id, sc) in bindings {
        if let Some(n) = normalize_shortcut(sc) {
            by.entry(n).or_default().push(id.to_string());
        }
    }
    by.into_iter().filter(|(_, ids)| ids.len() > 1).collect()
}

/// Prefix of the persisted shortcut override that plays a named action (`actions.play:<name>`).
pub const PLAY_SHORTCUT_PREFIX: &str = "actions.play:";

/// Whether a shortcut key plays an action: it belongs to the Actions library, not to a set.
pub fn is_action_key(key: &str) -> bool {
    key.starts_with(PLAY_SHORTCUT_PREFIX)
}

/// A saved set: the overrides of the default bindings, in the shape the preferences keep them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ShortcutSet {
    /// Command id → main key; "" removes the default key.
    #[serde(deserialize_with = "super::theme_ids::command_keys")]
    pub shortcuts: BTreeMap<String, String>,
    /// Command id → further keys, replacing the defaults.
    #[serde(deserialize_with = "super::theme_ids::command_keys")]
    pub alternate_shortcuts: BTreeMap<String, Vec<String>>,
}

impl ShortcutSet {
    /// A set of these bindings, without the actions' function keys (they belong to the
    /// actions, as in an `.atn` file, not to a set).
    pub fn from_bindings(shortcuts: &BTreeMap<String, String>, alternates: &BTreeMap<String, Vec<String>>) -> Self {
        let shortcuts = shortcuts.iter()
            .filter(|(id, _)| !is_action_key(id))
            .filter_map(|(id, k)| normalize_shortcut(k).map(|n| (id.clone(), n)))
            .collect();
        let alternate_shortcuts = alternates.iter()
            .filter(|(id, _)| !is_action_key(id))
            .map(|(id, k)| (id.clone(), k.clone()))
            .collect();
        Self { shortcuts, alternate_shortcuts }
    }

    /// The bindings `p` uses now, without the actions' function keys.
    pub fn of(p: &Preferences) -> Self {
        Self::from_bindings(&p.shortcuts, &p.alternate_shortcuts)
    }

    /// Put this set's bindings in place of `shortcuts` / `alternates`, keeping the actions'
    /// function keys: switching sets with `useSet` and in the Keyboard Shortcuts dialog.
    pub fn apply(&self, shortcuts: &mut BTreeMap<String, String>, alternates: &mut BTreeMap<String, Vec<String>>) {
        shortcuts.retain(|id, _| is_action_key(id));
        shortcuts.extend(self.shortcuts.iter().filter(|(id, _)| !is_action_key(id)).map(|(id, k)| (id.clone(), k.clone())));
        alternates.retain(|id, _| is_action_key(id));
        alternates.extend(self.alternate_shortcuts.iter().filter(|(id, _)| !is_action_key(id)).map(|(id, k)| (id.clone(), k.clone())));
    }

    /// Use this set's bindings in `p`, keeping the actions' function keys.
    pub fn load_into(&self, p: &mut Preferences) {
        self.apply(&mut p.shortcuts, &mut p.alternate_shortcuts);
    }

    /// Check every key (a set from a call or a hand-edited file must not hold garbage).
    pub(crate) fn validate(&self) -> Result<(), String> {
        for (id, k) in &self.shortcuts {
            if !k.is_empty() && normalize_shortcut(k).is_none() {
                return Err(format!("`{k}` for `{id}` is not a valid shortcut (e.g. Cmd+Shift+N, F7)"));
            }
        }
        for (id, keys) in &self.alternate_shortcuts {
            alternate_keys(&json!(keys)).map_err(|e| format!("`{id}`: {e}"))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loading_preferences_discards_recent_file_shortcuts() {
        use crate::prefs::SavedPrefsExt;

        let bindings = json!({
            "shortcuts": {"file.openRecent.0": "Cmd+1", "file.open": "Cmd+Shift+O"},
            "alternateShortcuts": {"file.openRecent.12": ["Cmd+2"], "file.clearRecent": ["F7"]}
        });
        let mut saved = bindings.clone();
        saved["shortcutSets"] = json!({"Custom": bindings});
        let mut session = crate::Session::new();
        assert!(session.load_prefs_json(&saved.to_string()).unwrap().is_empty());
        let prefs = session.prefs();
        for set in [&ShortcutSet::of(prefs), &prefs.shortcut_sets["Custom"]] {
            assert!(!set.shortcuts.contains_key("file.openRecent.0"));
            assert!(!set.alternate_shortcuts.contains_key("file.openRecent.12"));
            assert_eq!(set.shortcuts["file.open"], "Cmd+Shift+O");
            assert_eq!(set.alternate_shortcuts["file.clearRecent"], ["F7"]);
        }
    }

    #[test]
    fn normalize_shortcut_cmd_plus() {
        // Cmd+ (single plus) and Cmd++ (double plus) both normalize to the + key.
        assert_eq!(normalize_shortcut("Cmd++"), Some("Cmd++".to_string()));
        assert_eq!(normalize_shortcut("Cmd+"), Some("Cmd++".to_string()));
    }

    #[test]
    fn normalize_shortcut_cmd_minus() {
        // Cmd- (single minus) normalizes to the - key.
        assert_eq!(normalize_shortcut("Cmd-"), Some("Cmd+-".to_string()));
    }

    #[test]
    fn normalize_shortcut_other_modifiers_plus_minus() {
        // Other modifier combos also support + and - keys.
        assert_eq!(normalize_shortcut("Shift+-"), Some("Shift+-".to_string()));
        assert_eq!(normalize_shortcut("Cmd+Shift+-"), Some("Cmd+Shift+-".to_string()));
    }

    #[test]
    fn normalize_shortcut_plus_only() {
        // A bare "+" key alone.
        assert_eq!(normalize_shortcut("+"), Some("+".to_string()));
    }

    #[test]
    fn normalize_shortcut_minus_only() {
        // A bare "-" key alone.
        assert_eq!(normalize_shortcut("-"), Some("-".to_string()));
    }

    #[test]
    fn normalize_shortcut_existing_still_works() {
        // Ensure we didn't break existing shortcuts.
        assert_eq!(normalize_shortcut("Cmd+Shift+N"), Some("Cmd+Shift+N".to_string()));
        assert_eq!(normalize_shortcut("F7"), Some("F7".to_string()));
        assert_eq!(normalize_shortcut("Cmd+Alt+Space"), Some("Cmd+Alt+Space".to_string()));
        assert_eq!(normalize_shortcut("Cmd+="), Some("Cmd+=".to_string()));
    }

    #[test]
    fn normalize_shortcut_invalid_still_fails() {
        // Invalid shortcuts should still return None.
        assert_eq!(normalize_shortcut(""), None);
        assert_eq!(normalize_shortcut("Cmd+X+Y"), None); // duplicate key
    }
}
