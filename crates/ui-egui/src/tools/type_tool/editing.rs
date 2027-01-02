use craft::text::ui::editor::CharToggle;
use craft::ui::runtime::focus::{self, FocusTarget};

use super::layout::{hit_layer, is_vertical, offset_at, shows_own_layout};
use super::{LayerId, MaskSelectionMode, PhotocraftApp, TextEdit, TextLayer, active_doc_id, byte_range, current_text, json, session_key, text_layer};

/// Marks the session's editor to take the keyboard in the pass that first shows it: the framework knows an editor's
/// doc key only once it has been shown, so a request made before that finds nothing.
pub(crate) fn focus_editor(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(FOCUS_WANTED), true));
}

const FOCUS_WANTED: &str = "photocraft.type-editor-focus-wanted";

/// Moves the keyboard to the editor just shown when something asked for it ([`focus_editor`]). The Commit and Cancel
/// chords reach the editor only once it has been drawn with the keyboard, so another frame is asked for: with a still
/// pointer none would come before the next key, and that key would be lost (#33032).
pub(super) fn take_editor_focus(ctx: &egui::Context) {
    if ctx.data_mut(|d| d.remove_temp::<bool>(egui::Id::unique(FOCUS_WANTED))).is_some() {
        let _ = focus::request(ctx, FocusTarget::Doc(super::controls::TYPE_EDITOR));
        ctx.request_repaint();
    }
}

/// The numeric keypad's Enter commits the type edit, while the main Enter key types a line break, as in the reference
/// application (#15084). egui reports both as `Key::Enter`; the keypad's press carries `Key::NumpadEnter` as its
/// physical key, on the desktop and the web. Before the frame takes its input, that press gets Cmd held while the type
/// editor has the keyboard (or the options bar has just handed it back to the editor), so it is the editor's Commit Text chord (Ctrl+Enter, ⌘Return): it ends the session as that
/// chord does, and waits as it does while an input method composes. Any Shift or Alt held with it is dropped, as the
/// Commit chord is exactly Cmd+Enter and the others would reach the path shortcuts. With the keyboard in a panel
/// field the keypad Enter stays that field's Enter.
pub(crate) fn keypad_enter_commits(app: &PhotocraftApp, ctx: &egui::Context, raw: &mut egui::RawInput) {
    let keypad_enter = |event: &egui::Event| matches!(event, egui::Event::Key { key: egui::Key::Enter, physical_key: Some(egui::Key::NumpadEnter), .. });
    if app.ui.text_edit.is_none() || !raw.events.iter().any(keypad_enter) {
        return;
    }
    // The options bar's hand-back to the editor (#31209) has it only from the next pass, before which this press is its.
    let handed_back = crate::panels::options_bar::popup_focus_editor_asked(ctx);
    if !handed_back && !app.canvas_tools.type_tool.editor.is_some_and(|editor| focus::is_focused(ctx, editor)) {
        return;
    }
    keypad_enter_as_commit(ctx, raw);
}

/// Gives the keypad Enter presses of `raw` Cmd alone ([`keypad_enter_commits`]).
fn keypad_enter_as_commit(ctx: &egui::Context, raw: &mut egui::RawInput) {
    let platform = craft::keymap::egui::platform(ctx);
    for event in &mut raw.events {
        if let egui::Event::Key { key: egui::Key::Enter, physical_key: Some(egui::Key::NumpadEnter), modifiers, .. } = event {
            *modifiers = craft::keymap::Mods { cmd: true, ..Default::default() }.to_egui(platform);
        }
    }
}

/// Takes the presses of Ctrl+Shift+Backspace and Ctrl+Shift+Delete out of `raw`, off the Mac: while text is edited they
/// change nothing in the reference application (#28596). Left in, one press both deletes in the editor and runs the
/// fill shortcut on the whole layer. On Windows egui-winit reports the Delete chord as a Cut, which it sends with Shift
/// held for no other key.
pub(crate) fn drop_ctrl_shift_deletes(ctx: &egui::Context, raw: &mut egui::RawInput) {
    if craft::keymap::egui::platform(ctx).is_mac() {
        return;
    }
    let ctrl_shift = |m: egui::Modifiers| m.command && m.shift && !m.alt;
    // The modifiers held at each event: last frame's, updated as the events report changes.
    let mut held = ctx.input_for(raw.viewport_id, |i| i.modifiers);
    raw.events.retain(|event| {
        if let egui::Event::ModifiersChanged(m) | egui::Event::Key { modifiers: m, .. } = event {
            held = *m;
        }
        !match event {
            egui::Event::Key { key: egui::Key::Backspace | egui::Key::Delete, pressed: true, .. } => ctrl_shift(held),
            egui::Event::Cut => cfg!(target_os = "windows") && ctrl_shift(held),
            _ => false,
        }
    });
}

fn editor_keyboard_key() -> egui::Id {
    egui::Id::unique("photocraft.type-editor-keyboard")
}

/// Notes whether the type editor has the keyboard in the running window's pass, for [`WindowKeypadEnter`]. One window
/// holds the record: the editor moving to another window replaces it, a document window's pass starts with `false`
/// (`shortcuts::around_document_window`) and the end of the edit clears it ([`clear_editor_keyboard`]), so a window the
/// editor left keeps none.
pub(crate) fn note_editor_keyboard(ctx: &egui::Context, has: bool) {
    let key = editor_keyboard_key();
    let viewport = ctx.viewport_id();
    ctx.data_mut(|d| {
        if has {
            d.insert_temp(key, viewport);
        } else if d.get_temp::<egui::ViewportId>(key) == Some(viewport) {
            d.remove_temp::<egui::ViewportId>(key);
        }
    });
}

fn text_edit_open_key() -> egui::Id {
    egui::Id::unique("photocraft.type-edit-open")
}

/// Notes whether a type edit is open with no dialog in front, for [`WindowKeypadEnter`]'s [`drop_ctrl_shift_deletes`]:
/// the main window's hook reads the app's state, the plugin of the other windows has only the context. The edit and the
/// dialogs are the app's, not a window's, so one record serves every window, the editor's and the others alike. A
/// document window or a floating panel's window is an immediate viewport: its input hook runs as its pass begins, inside
/// the main window's pass, after whatever that pass has done to the edit or the dialogs so far. So the state is noted as
/// the pass goes: `PhotocraftApp::ui_frame` as it starts (after the logic tick), `panel_docking::show` before the dock and
/// `panel_docking::body` after each panel, and `canvas::extra_windows` right before it shows each document window.
pub(crate) fn note_text_edit_open(app: &PhotocraftApp, ctx: &egui::Context) {
    record_text_edit_open(ctx, app.ui.text_edit.is_some() && !app.dialog_open());
}

pub(crate) fn record_text_edit_open(ctx: &egui::Context, open: bool) {
    ctx.data_mut(|d| d.insert_temp(text_edit_open_key(), open));
}

/// What [`note_text_edit_open`] last noted.
pub(crate) fn text_edit_open(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(text_edit_open_key())) == Some(true)
}

/// Drops the record of [`note_editor_keyboard`]: the edit has ended, in whatever window it had the keyboard.
pub(crate) fn clear_editor_keyboard(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove_temp::<egui::ViewportId>(editor_keyboard_key()));
}

/// [`keypad_enter_commits`] (while the editor has the keyboard) and [`drop_ctrl_shift_deletes`] (while a type edit is
/// open and no dialog is in front, [`note_text_edit_open`]) for the document windows and the floating panels' windows: the
/// app's `raw_input_hook` runs for the main window only (#16897). It must be added ahead of the runtime's plugin
/// (`app::framework::install`), whose input hook routes the keys.
pub(crate) struct WindowKeypadEnter;

impl egui::Plugin for WindowKeypadEnter {
    fn debug_name(&self) -> &'static str {
        "photocraft.window_keypad_enter"
    }

    fn input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        let viewport = input.viewport_id;
        if viewport == egui::ViewportId::ROOT {
            return;
        }
        if ctx.data(|d| d.get_temp::<egui::ViewportId>(editor_keyboard_key())) == Some(viewport) {
            keypad_enter_as_commit(ctx, input);
        }
        if text_edit_open(ctx) {
            drop_ctrl_shift_deletes(ctx, input);
        }
    }
}

/// Start editing an existing type layer. Like Photoshop, editing shows the text as the type
/// engine lays it out, so a PSD layer is re-rendered first (inside the edit session's history
/// step, so Cancel brings Photoshop's pixels back).
pub(super) fn begin_edit(app: &mut PhotocraftApp, ctx: &egui::Context, id: LayerId, key: &str) -> Result<(), String> {
    // The user turned to this layer's own text (#31404).
    app.ui.chosen_type_preset = None;
    let st = app.session.active().ok_or("no document open")?;
    let doc = st.doc.clone();
    if let Some(t) = text_layer(&doc, id)
        && !shows_own_layout(&doc, t)
    {
        app.run("type.edit", json!({"layer": id.0, "coalesce": key}))?;
        // The editor is installed after this command re-renders the imported text.
        if latest_step_matches(app, key) {
            app.recorded_type_edit = current_row_id(app).map(|row| (key.to_owned(), vec![row]));
        }
    }
    focus_editor(ctx);
    Ok(())
}

/// Edit the active type layer from its thumbnail, selecting all text like Photoshop. Reuse the
/// current session when already editing it, so Cancel, undo and tool restoration cover the whole edit.
pub fn edit_active(app: &mut PhotocraftApp, ctx: &egui::Context) -> Result<(), String> {
    app.ui.type_insertion_style = None;
    let st = app.session.active().ok_or("no document open")?;
    let id = st.active_layer.ok_or("no active layer")?;
    let n = text_layer(&st.doc, id).ok_or("active layer is not a type layer")?.text.chars().count();
    let tool = if is_vertical(app, id) { crate::state::Tool::VerticalType } else { crate::state::Tool::Type };
    if app.ui.text_edit.as_ref().is_none_or(|ed| ed.layer != id.0) {
        commit(app);
        let previous_tool = app.ui.tool;
        let key = session_key(app);
        begin_edit(app, ctx, id, &key)?;
        app.ui.text_edit =
            Some(TextEdit { layer: id.0, document: active_doc_id(app), caret: n, anchor: 0, session: key, created: false, mask: false, mask_start_mode: None });
        app.ui.text_edit_return_tool = (previous_tool != tool).then_some(previous_tool);
    } else {
        // The editor drops a composition when the selection moves from outside.
        if let Some(ed) = app.ui.text_edit.as_mut() {
            ed.anchor = 0;
            ed.caret = n;
        }
        focus_editor(ctx);
    }
    app.ui.tool = tool;
    app.ui.mask_target = false;
    app.ui.vector_mask_target = false;
    Ok(())
}

/// Double-click with the Move tool (Photoshop CC 2019+): edit the type layer under document
/// point (`x`, `y`) with the caret on the glyph there, switching to the Type tool. False when no
/// type is there.
pub fn edit_at(app: &mut PhotocraftApp, ctx: &egui::Context, x: f64, y: f64) -> bool {
    let Some(id) = hit_layer(app, x, y) else { return false };
    let previous_tool = app.ui.tool;
    commit(app);
    if app.session.select_layer(id).is_err() {
        return false;
    }
    let key = session_key(app);
    if begin_edit(app, ctx, id, &key).is_err() {
        return false;
    }
    let off = offset_at(app, id, x, y);
    app.ui.text_edit =
        Some(TextEdit { layer: id.0, document: active_doc_id(app), caret: off, anchor: off, session: key, created: false, mask: false, mask_start_mode: None });
    let vertical = is_vertical(app, id);
    if !previous_tool.is_type() {
        app.ui.text_edit_return_tool = Some(previous_tool);
    }
    app.ui.tool = if vertical { crate::state::Tool::VerticalType } else { crate::state::Tool::Type };
    app.ui.mask_target = false;
    app.ui.vector_mask_target = false;
    true
}

/// Alt+←/→: kern the pair before the caret by `by` (1/1000 em). No pair (caret at a text or line
/// edge): nothing happens, like Photoshop. The press joins the typing session's history state with
/// the typing and the size and metric keys, as in the reference application (#17904).
pub(super) fn kern_pair(app: &mut PhotocraftApp, id: LayerId, caret: usize, by: f32) {
    let Some(text) = current_text(app, id) else { return };
    let before = caret.checked_sub(1).and_then(|i| text.chars().nth(i));
    let after = text.chars().nth(caret);
    if before.is_none_or(|c| c == '\n') || after.is_none_or(|c| c == '\n') {
        return;
    }
    crate::type_transform::finish(app);
    let mut p = json!({"layer": id.0, "kernPair": {"at": caret, "by": by}});
    if let Some(session) = app.ui.text_edit.as_ref().map(|ed| ed.session.clone()) {
        p["coalesce"] = json!(session);
    }
    let _ = app.run("type.edit", p);
}

/// Whether the toggle is on for a character style.
fn char_on(which: CharToggle, st: &photocraft_doc::text::CharStyle) -> bool {
    match which {
        CharToggle::AllCaps => st.caps == photocraft_doc::text::Caps::AllCaps,
        CharToggle::SmallCaps => st.caps == photocraft_doc::text::Caps::SmallCaps,
        CharToggle::Superscript => st.baseline == photocraft_doc::text::FontBaseline::Superscript,
        CharToggle::Subscript => st.baseline == photocraft_doc::text::FontBaseline::Subscript,
        CharToggle::Underline => st.underline,
        CharToggle::FauxBold => st.faux_bold,
        CharToggle::FauxItalic => st.faux_italic,
        CharToggle::Strikethrough => st.strikethrough,
        _ => false,
    }
}

/// The `type.setStyle` parameter that sets the toggle on or off; `None` for a toggle the engine has no parameter for.
pub(super) fn char_param(which: CharToggle, on: bool) -> Option<(&'static str, serde_json::Value)> {
    Some(match which {
        CharToggle::AllCaps => ("caps", json!(if on { "all" } else { "normal" })),
        CharToggle::SmallCaps => ("caps", json!(if on { "small" } else { "normal" })),
        CharToggle::Superscript => ("baseline", json!(if on { "superscript" } else { "normal" })),
        CharToggle::Subscript => ("baseline", json!(if on { "subscript" } else { "normal" })),
        CharToggle::Underline => ("underline", json!(on)),
        CharToggle::FauxBold => ("fauxBold", json!(on)),
        CharToggle::FauxItalic => ("fauxItalic", json!(on)),
        CharToggle::Strikethrough => ("strikethrough", json!(on)),
        _ => return None,
    })
}

/// The character styles of the selection, or of the typing style when the text is empty. Empty
/// when nothing is selected in non-empty text.
pub(super) fn selected_styles(t: &TextLayer, a: usize, b: usize) -> Vec<photocraft_doc::text::CharStyle> {
    let runs = t.char_runs();
    if t.text.is_empty() {
        return runs.into_iter().take(1).map(|r| r.style).collect();
    }
    let (ba, bb) = byte_range(&t.text, a, b);
    let mut at = 0usize;
    let mut out = Vec::new();
    for r in runs {
        let (rs, re) = (at, at.saturating_add(r.len));
        at = re;
        if rs < bb && re > ba {
            out.push(r.style);
        }
    }
    out
}

/// The character range the type editor's formatting keys act on: the selection, or the empty
/// text's typing style. `None` for a collapsed caret in non-empty text, where a key may only set the
/// style of the characters typed next (`insertion_style`), never restyle a word the user didn't select.
fn format_range(app: &PhotocraftApp, ed: &TextEdit) -> Option<(usize, usize)> {
    let t = text_layer(&app.session.active()?.doc, LayerId(ed.layer))?;
    let n = t.text.chars().count();
    let (a, b) = (ed.caret.min(ed.anchor).min(n), ed.caret.max(ed.anchor).min(n));
    (a < b || n == 0).then_some((a, b))
}

/// One `type.setStyle` change on the edited layer's `range`. It shares the typing session's one
/// history state with the typing and the size keys, as in the reference application (#17904,
/// #28582). `toggle`: a character or Hyphenate toggle, which names that state "Edit Type Layer" also
/// when it opens it. In a Type Mask the toggles are not measured and stay a state per press
/// ([`session_step_key`]).
fn set_style(app: &mut PhotocraftApp, ed: &TextEdit, range: (usize, usize), mut p: serde_json::Value, toggle: bool) {
    crate::type_transform::finish(app);
    p["layer"] = json!(ed.layer);
    p["range"] = json!([range.0, range.1]);
    p["coalesce"] = json!(if toggle && ed.mask { session_step_key(app, &ed.session) } else { ed.session.clone() });
    if let Err(e) = app.run("type.setStyle", p) {
        app.ui.status = e;
        app.ui.status_error = true;
    } else if toggle {
        name_edit_history(app);
    }
}

/// The style name ⇧⌘B or ⇧⌘I switches a face named `style` to, as measured in the reference application (#28584): Italic
/// comes and goes at the same weight; Regular and the light weights become Bold, Bold becomes Regular. `None` for the
/// weights whose font stays, such as Medium, Semibold and Black under ⇧⌘B.
fn toggled_style_name(which: CharToggle, style: &str) -> Option<String> {
    let lower = style.trim().to_lowercase();
    let (weight, italic) = match lower.strip_suffix("italic") {
        Some("") => ("regular", true),
        Some(rest) => (rest.strip_suffix(' ')?, true),
        None => (lower.as_str(), false),
    };
    let (weight, italic) = match which {
        CharToggle::FauxItalic => (weight, !italic),
        CharToggle::FauxBold => (
            match weight {
                "bold" => "regular",
                "regular" | "light" | "semilight" => "bold",
                _ => return None,
            },
            italic,
        ),
        _ => return None,
    };
    Some(match (weight, italic) {
        ("regular", true) => "italic".to_owned(),
        (weight, true) => format!("{weight} italic"),
        (weight, false) => weight.to_owned(),
    })
}

/// The family's own style that ⇧⌘B or ⇧⌘I gives `styles` (#28584). `None` leaves the key to the faux style: the
/// selection mixes fonts, the family has no such style, or a variable face is involved.
fn real_style(which: CharToggle, styles: &[photocraft_doc::text::CharStyle]) -> Option<String> {
    if !matches!(which, CharToggle::FauxBold | CharToggle::FauxItalic) {
        return None;
    }
    let mut text = photocraft_text::shared().lock().unwrap_or_else(super::PoisonError::into_inner);
    let mut current: Option<photocraft_text::FaceInfo> = None;
    for st in styles {
        let face = match &st.postscript_name {
            Some(ps) => text.fonts.faces(&st.font_family).into_iter().find(|f| f.postscript_name.as_ref() == Some(ps)),
            None => text.fonts.face_at_weight(&st.font_family, st.weight, st.italic, Some(&st.font_style)),
        }?;
        if current.as_ref().is_some_and(|c| c.family != face.family || c.style != face.style) {
            return None;
        }
        current = Some(face);
    }
    let current = current.filter(|f| f.axes.is_empty())?;
    let wanted = toggled_style_name(which, &current.style)?;
    text.fonts.named_face(&current.family, &wanted).filter(|f| f.axes.is_empty()).map(|f| f.style)
}

/// ⇧⌘K/H/U/B/I/, ⇧⌘+ and ⌥⇧⌘+: flips a character style over the selection: off when every selected
/// character already has it, else on. All Caps and Small Caps replace each other, and so do Superscript
/// and Subscript. ⇧⌘B and ⇧⌘I switch to the family's real style where it has one and
/// then leave the faux flags alone ([`real_style`]).
pub(crate) fn toggle_char_style(app: &mut PhotocraftApp, which: CharToggle) {
    let Some(ed) = app.ui.text_edit.clone() else { return };
    let Some(range) = format_range(app, &ed) else {
        super::insertion_style::toggle(app, |style| char_param(which, !char_on(which, style)));
        return;
    };
    let Some(styles) = app.session.active().and_then(|s| text_layer(&s.doc, LayerId(ed.layer))).map(|t| selected_styles(t, range.0, range.1)) else {
        return;
    };
    if let Some(style) = real_style(which, &styles) {
        set_style(app, &ed, range, json!({ "fontStyle": style }), true);
        return;
    }
    let on = !styles.iter().all(|st| char_on(which, st));
    let Some((key, value)) = char_param(which, on) else { return };
    set_style(app, &ed, range, json!({ key: value }), true);
}

/// ⌥↑/↓ leading, ⇧⌥↑/↓ baseline shift and ⌥←/→ tracking: steps every selected character from its
/// own value (`key` is `leadingBy`, `baselineShiftBy` or `trackingBy`). With a bare caret in
/// non-empty text, baseline shift sets the caret's pending typing style (#17903); leading keeps
/// doing nothing.
pub(crate) fn step_char_metric(app: &mut PhotocraftApp, key: &str, by: f32) {
    let Some(ed) = app.ui.text_edit.clone() else { return };
    let Some(range) = format_range(app, &ed) else {
        if key == "baselineShiftBy" {
            super::insertion_style::step_baseline_shift(app, bare_caret_baseline_step(by));
        }
        return;
    };
    // Leading steps in the points the Character panel shows for a scaled layer.
    set_style(app, &ed, range, json!({ key: by, "metricsAsShown": key == "leadingBy" }), false);
}

/// ⇧⌘Q tracking 0, ⇧⌘X horizontal scale 100 %, ⌥⇧⌘X vertical scale 100 % and ⌥⇧⌘A auto leading (#28588): puts one setting
/// of the selected characters back to its default; with a bare caret in non-empty text, of the characters typed next.
/// It shares the typing session's history state.
pub(super) fn reset_char_setting(app: &mut PhotocraftApp, which: craft::text::ui::editor::CharReset) {
    use craft::text::ui::editor::CharReset;
    let (key, value) = match which {
        CharReset::Tracking => ("tracking", json!(0)),
        CharReset::HorizontalScale => ("horizontalScale", json!(100)),
        CharReset::VerticalScale => ("verticalScale", json!(100)),
        CharReset::Leading => ("leading", json!("auto")),
        _ => return,
    };
    let Some(ed) = app.ui.text_edit.clone() else { return };
    let Some(range) = format_range(app, &ed) else {
        super::insertion_style::toggle(app, |_| Some((key, value)));
        return;
    };
    set_style(app, &ed, range, json!({ key: value }), false);
    name_edit_history(app);
}

/// The plain ⇧⌥↑/↓ step the editor sends for a selection, in points.
const SELECTION_BASELINE_STEP: f32 = 2.0;

/// ⇧⌥↑/↓ at a bare caret steps the pending baseline shift by 1 pt, as measured in the reference
/// application (#17903); the ⌘ variant was not measured and keeps the editor's step.
fn bare_caret_baseline_step(by: f32) -> f32 {
    if by.abs() <= SELECTION_BASELINE_STEP { by.signum() } else { by }
}

/// ⇧⌘> / ⇧⌘< (with or without ⌥) while editing non-empty text with a bare caret (#17903): steps
/// only the caret's pending typing size so existing characters stay unchanged. Returns `false` when
/// the command should run on the selection, empty layer or whole layer as usual.
pub(crate) fn step_bare_caret_size(app: &mut PhotocraftApp, id: &str) -> bool {
    let by = match id {
        // The plain key steps a bare caret's size by 1 pt, as measured (#17903); the ⌥ variant was
        // not measured and keeps its 10 pt step.
        "type.increaseSize" => 1.0,
        "type.decreaseSize" => -1.0,
        "type.increaseSizeMore" => 10.0,
        "type.decreaseSizeMore" => -10.0,
        _ => return false,
    };
    super::insertion_style::step_size(app, by)
}

/// Runs a command that changes no character setting during a text edit, and keeps the font, size and toggles chosen
/// at a bare caret and not yet typed: the command bumps the document revision, which alone would drop them. A
/// command that fails leaves the pending choice as it was.
pub(crate) fn run_keeping_caret_style(app: &mut PhotocraftApp, id: &str, params: serde_json::Value) -> Result<serde_json::Value, String> {
    let kept = super::insertion_style::pending(app).cloned();
    let before = app.ui.type_insertion_style.take();
    let result = app.run(id, params);
    match (&result, kept) {
        (Ok(_), Some(kept)) => super::insertion_style::rebase(app, kept, &json!({})),
        (Err(_), _) => app.ui.type_insertion_style = before,
        _ => {}
    }
    result
}

/// ⌥⇧⌘H: flips Hyphenate for the paragraphs the selection (or the caret) is in: off when all of
/// them hyphenate, else on.
pub(crate) fn toggle_hyphenate(app: &mut PhotocraftApp) {
    let Some(ed) = app.ui.text_edit.clone() else { return };
    let Some(t) = app.session.active().and_then(|s| text_layer(&s.doc, LayerId(ed.layer))) else { return };
    let n = t.text.chars().count();
    let (a, b) = (ed.caret.min(ed.anchor).min(n), ed.caret.max(ed.anchor).min(n));
    let (ba, bb) = byte_range(&t.text, a, b);
    let len = t.text.len();
    let mut at = 0usize;
    let mut all = true;
    let mut any = false;
    for r in t.paragraph_runs() {
        let (ps, pe) = (at, at.saturating_add(r.len));
        at = pe;
        let touches = if ba == bb { ps <= ba && (ba < pe || pe >= len) } else { ps < bb && pe > ba };
        if touches {
            any = true;
            all &= r.style.hyphenate;
        }
    }
    let on = !(any && all);
    set_style(app, &ed, (a, b), json!({ "hyphenate": on }), true);
}

/// ⇧⌘L/C/R/J/F: aligns every paragraph of the edited layer, wherever the caret or the selection is, as measured in the
/// reference application (#28586); the alignment buttons change only the caret's paragraph. It shares the typing
/// session's history state, and a pending typing style at the caret outlives it.
pub(super) fn align_paragraphs(app: &mut PhotocraftApp, align: craft::text::ui::character::TextAlign) {
    let Some(align) = super::values::align_name(align) else { return };
    let Some(ed) = app.ui.text_edit.clone() else { return };
    let Some(chars) = app.session.active().and_then(|s| text_layer(&s.doc, LayerId(ed.layer))).map(|t| t.text.chars().count()) else { return };
    let kept = super::insertion_style::pending(app).cloned();
    let props = json!({ "align": align });
    set_style(app, &ed, (0, chars), props.clone(), false);
    name_edit_history(app);
    if let Some(kept) = kept {
        super::insertion_style::rebase(app, kept, &props);
    }
}

/// Preferences ▸ Type ▸ Automatic detection of Bulleted and Numbered lists while typing (#17396). When the space just
/// typed before char `caret` completes "1. ", "a) ", "* " or "- " at the start of a paragraph that is no list item yet,
/// those characters go and the paragraph becomes a numbered, lettered or bulleted list item (a bullet is the typed
/// character), in the typing session's history step. Returns the caret, now at the paragraph start; `None` keeps the
/// text as typed. Other triggers were not measured in the reference application and stay text.
pub(super) fn start_list(app: &mut PhotocraftApp, caret: usize) -> Option<usize> {
    if !app.session.prefs().type_.auto_list_detection {
        return None;
    }
    let ed = app.ui.text_edit.clone()?;
    let t = text_layer(&app.session.active()?.doc, LayerId(ed.layer))?;
    let end = super::byte_of(&t.text, caret);
    let start = t.text.get(..end)?.rfind(['\n', '\r']).map_or(0, |i| i + 1);
    let typed = t.text.get(start..end)?;
    // The marker as the list model stores it: a bullet is the typed character.
    let list = match typed {
        "1. " => json!({"numbering": "decimal", "suffix": "."}),
        "a) " => json!({"numbering": "lowerAlpha", "suffix": ")"}),
        "* " | "- " => json!({"bullet": typed.get(..1)?}),
        _ => return None,
    };
    // In a paragraph that already is a list item the characters stay.
    if paragraph_list_at(t, start).is_some() {
        return None;
    }
    // A style chosen at the caret is for the item's text, which starts where the removed characters did.
    let pending = super::insertion_style::pending(app).cloned();
    let first = caret.checked_sub(typed.chars().count())?;
    // One command, so the session gets one undo step: none shows the paragraph without both the characters and the list.
    let params = json!({
        "layer": ed.layer,
        "replace": {"start": first, "end": caret, "text": ""},
        "paragraph": {"list": list},
        "coalesce": ed.session,
    });
    crate::type_transform::finish(app);
    if let Err(e) = app.run("type.edit", params) {
        app.ui.status = e;
        app.ui.status_error = true;
        return None;
    }
    if let Some(ed) = app.ui.text_edit.as_mut() {
        ed.caret = first;
        ed.anchor = first;
    }
    app.ui.type_insertion_style = pending.and_then(|mut p| {
        p.caret = first;
        p.revision = app.session.active()?.revision;
        Some(p)
    });
    Some(first)
}

/// The list style of the paragraph that starts at byte `start` of `t`.
fn paragraph_list_at(t: &TextLayer, start: usize) -> Option<photocraft_doc::text::ListStyle> {
    let mut at = 0usize;
    let mut list = None;
    for r in t.paragraph_runs() {
        if at > start {
            break;
        }
        list = r.style.list;
        at = at.saturating_add(r.len);
    }
    list
}

/// End the editing session. A new layer left empty is deleted; a new layer is named after its text.
pub fn commit(app: &mut PhotocraftApp) {
    commit_with(app, egui::Modifiers::NONE);
}

/// [`commit`] from a click, button or key that has modifiers held. They no longer change the
/// result, since a Type Mask's combining follows the modifiers held when the mask started rather
/// than the ones held at its commit (#12073, #12508); the parameter stays so its
/// callers don't change.
pub fn commit_with(app: &mut PhotocraftApp, _mods: egui::Modifiers) {
    commit_ending(app, true);
}

/// A plain Layers row click commits the edit (#19595). A toggle is a selection change, and a
/// multi-row selection that leaves the edited layer out is a layer switch (#6483).
pub(crate) fn commit_before_selecting(app: &mut PhotocraftApp, selected: &[u64], toggle: bool) {
    let switches = toggle || (selected.len() > 1 && app.ui.text_edit.as_ref().is_some_and(|ed| !selected.contains(&ed.layer)));
    commit_ending(app, !switches);
    // The row click is the user's choice, also of the layer that new text which left none made active again: the tool
    // takes its method (#28616).
    app.ui.type_aa_followed = None;
}

/// End a matching nonempty ordinary Type creation before Lock All makes its target uneditable.
/// Empty and conversion commits leave their layer in place until the panel lock has applied.
pub(crate) fn commit_before_locking(app: &mut PhotocraftApp, targets: &[u64]) {
    let Some(ed) = app.ui.text_edit.as_ref().filter(|ed| ed.created && !ed.mask) else { return };
    let layer = LayerId(ed.layer);
    if edit_home(app, ed) != app.session.active_index() || !targets.contains(&ed.layer) || current_text(app, layer).is_none_or(|text| text.trim().is_empty()) {
        return;
    }
    // These commits delete the working layer or turn it into a selection/ink fill. Keep the
    // panel's lock target alive by applying Lock All without ending those sessions first.
    let Some(state) = app.session.active() else { return };
    let Some(text) = text_layer(&state.doc, layer) else { return };
    if photocraft_engine::type_cmds::commits_as_selection(state.doc.mode, text) || photocraft_engine::type_cmds::commits_as_ink_fill(state, layer) {
        return;
    }
    commit_ending(app, true);
}

/// Whether committing the open edit turns its text into a selection or ink and deletes its layer: a Type Mask, and new
/// text in the modes that keep no type layer (#12041, #17919).
pub(crate) fn commit_removes_layer(app: &PhotocraftApp) -> bool {
    let (Some(ed), Some(st)) = (app.ui.text_edit.as_ref(), app.session.active()) else { return false };
    let layer = LayerId(ed.layer);
    let Some(text) = text_layer(&st.doc, layer).filter(|text| !text.text.trim().is_empty()) else { return ed.mask };
    ed.mask
        || ed.created && (photocraft_engine::type_cmds::commits_as_selection(st.doc.mode, text) || photocraft_engine::type_cmds::commits_as_ink_fill(st, layer))
}

/// End the match selection Find and Replace Text showed on the canvas. Showing a match is a view of it, not an
/// edit the user ends, so an unchanged selection records no state; the window's replacements are its own
/// "Find Replace" state (#14667).
pub(crate) fn end_find_match(app: &mut PhotocraftApp) {
    commit_ending(app, false);
}

/// [`commit_with`]'s body. `by_user`: the user ended the edit (a commit gesture), rather than a
/// layer or document change that takes the work over implicitly and records nothing for an
/// unchanged session (#12050).
fn commit_ending(app: &mut PhotocraftApp, by_user: bool) {
    if by_user
        && super::insertion_style::pending(app).is_some_and(|style| style.show_run_font)
        && let Some((style, _)) = super::options_bar::styles_at(app)
    {
        let face = super::selected_style(&style);
        super::defaults::apply_defaults(app, &json!({"font": style.font_family, "fontStyle": face}));
    }
    // A box drag in progress keeps the box it reached, as when every move was applied.
    crate::type_box_preview::flush(app);
    crate::type_font_preview::clear(app);
    let current = app.session.active_index();
    let Some(home) = app.ui.text_edit.as_ref().map(|ed| edit_home(app, ed)) else {
        commit_here(app, by_user);
        if app.ui.text_edit.is_none() {
            app.ui.type_insertion_style = None;
        }
        return;
    };
    match home {
        Some(home) if Some(home) != current => {
            // An edit left in a background document commits there, in its own history (#6483).
            // Another document is active, so a document switch ended the edit: an unchanged
            // session records nothing there, even though its own document is active now.
            let used = app.session.use_order();
            app.session.set_active(home);
            commit_here(app, false);
            if let Some(i) = current {
                app.session.set_active(i);
            }
            app.session.restore_use_order(used);
        }
        Some(_) => commit_here(app, by_user),
        // Its document closed: there is nothing to commit into, and the layer id may name a
        // layer of another document.
        None => {
            crate::type_transform::reset(app);
            app.ui.text_edit = None;
            app.ui.text_edit_return_tool = None;
            app.ui.type_mask_layer_changes = None;
            app.ui.type_mask_start = None;
        }
    }
    // Most commit paths end the edit and discard its caret-only style. A refused in-place glyph
    // projection deliberately keeps the editor open for retry, so keep the requested insertion
    // style with that live edit (including a requested font behind a displayed fallback run).
    if app.ui.text_edit.is_none() {
        app.ui.type_insertion_style = None;
    }
}

/// Ends the open edit of the active document before a command that reads or copies its layer
/// (Save, Save As, Duplicate Layer) runs, so the layer has the name its text gives it (#12047) and
/// the command sees the committed text. An edit in another document stays open.
pub(crate) fn commit_before_reading(app: &mut PhotocraftApp) {
    let Some(ed) = app.ui.text_edit.as_ref() else { return };
    if edit_home(app, ed).is_some_and(|home| Some(home) == app.session.active_index()) {
        commit_ending(app, false);
    }
}

/// Index of the document an edit belongs to; `None` once it is closed.
pub(super) fn edit_home(app: &PhotocraftApp, ed: &TextEdit) -> Option<usize> {
    match ed.document {
        Some(d) => app.session.documents().iter().position(|st| st.doc.id.0 == d),
        None => app.session.active_index(),
    }
}

/// Whether the open text edit is in another document than the active one, where its layer id may name another layer.
pub(crate) fn edit_is_elsewhere(app: &PhotocraftApp) -> bool {
    app.ui.text_edit.as_ref().is_some_and(|ed| edit_home(app, ed).is_none_or(|home| Some(home) != app.session.active_index()))
}

/// The live Type edit in this document, on the layer still being worked on.
pub(crate) fn active_edit(app: &PhotocraftApp) -> Option<&TextEdit> {
    let ed = app.ui.text_edit.as_ref()?;
    let active = app.session.active_index()?;
    (edit_home(app, ed) == Some(active) && user_ends_the_edit(app) && worked_on_layer(app, ed)).then_some(ed)
}

/// A menu edit can open the history step before any typing does. Name the current step
/// only when it belongs to this edit of an existing layer.
pub(crate) fn name_edit_history(app: &mut PhotocraftApp) {
    const LABEL: &str = "Edit Type Layer";
    let Some(ed) = active_edit(app).filter(|ed| !ed.created) else { return };
    if app.session.active().is_some_and(|st| st.coalesce.as_deref() == Some(ed.session.as_str()) && st.history.undo_label() != Some(LABEL))
        && let Some(st) = app.session.active_mut()
    {
        st.history.set_current_label(LABEL);
    }
}

/// A context menu pick returns key focus to the Type field before asking for clipboard text.
pub(crate) fn paste_from_menu(ctx: &egui::Context) -> bool {
    focus::request(ctx, FocusTarget::Doc(super::controls::TYPE_EDITOR)) && crate::shortcut_dispatch::fire_bridged(ctx, "edit.paste") == Some(true)
}

/// A horizontal point edit in a mode that uses the Type Mask look for ordinary Type.
pub(crate) fn special_mode_mask_layer(app: &PhotocraftApp, document: usize) -> Option<LayerId> {
    let ed = app.ui.text_edit.as_ref()?;
    if ed.mask || !ed.created || app.session.active_index() != Some(document) || edit_home(app, ed) != Some(document) {
        return None;
    }
    let doc = &app.session.documents().get(document)?.doc;
    let id = LayerId(ed.layer);
    let text = text_layer(doc, id)?;
    use photocraft_doc::{
        ColorMode,
        text::{Orientation, TextShape},
    };
    (matches!(doc.mode, ColorMode::Indexed | ColorMode::Bitmap | ColorMode::Multichannel)
        && text.orientation == Orientation::Horizontal
        && matches!(text.shape, TextShape::Point))
    .then_some(id)
}

/// [`commit_with`] in the active document, which is the edit's own.
fn commit_here(app: &mut PhotocraftApp, by_user: bool) {
    // Read before the tool and the layer move on below: #12050 measures the commits the user
    // makes, and an unchanged edit that ends because a tool switch or another layer took the
    // work over (#6483) keeps today's behaviour of recording nothing.
    let ends_an_edit = by_user && user_ends_the_edit(app);
    if app.ui.tool.is_type() {
        crate::type_transform::finish(app);
    }
    crate::type_transform::reset(app);
    let Some(pending) = app.ui.text_edit.as_ref() else { return };
    let layer = LayerId(pending.layer);
    let text = current_text(app, layer);
    // #12041 / #17918: ordinary horizontal point text in Indexed Color or Bitmap projects
    // into the glyph selection and paints only if the image permits it. Keep the editor
    // available until that atomic command succeeds, so a refusal cannot strand a Type layer.
    let mut projects_glyphs = !pending.mask
        && pending.created
        && text.as_ref().is_some_and(|text| !text.trim().is_empty())
        && app
            .session
            .active()
            .is_some_and(|st| text_layer(&st.doc, layer).is_some_and(|text| photocraft_engine::type_cmds::commits_as_selection(st.doc.mode, text)));
    let projection = projects_glyphs
        .then(|| json!({"layer": pending.layer, "removeLayer": true, "operation": "new", "coalesce": pending.session.as_str(), "fillGlyphs": true}));
    let projected = projection.map(|params| app.run("type.createSelection", params));
    // The engine paints only a single shown, unlocked image layer (#17918); otherwise the commit
    // is the selection alone, which the status line says instead of passing it off as painted.
    if let Some(Ok(result)) = &projected
        && result.get("filled") == Some(&json!(false))
    {
        app.ui.status = tl!("The text was selected but not painted: the image layer is hidden or locked, or there is more than one.").into();
        app.ui.status_error = false;
    }
    let mut refusal = None;
    if let Some(Err(error)) = projected {
        app.ui.status = error.clone();
        app.ui.status_error = true;
        refusal = Some(error);
        // Only a commit the user makes in place keeps the editor for an explicit retry. After a
        // tool, layer or document switch the frame would resubmit the same commit every pass and
        // the kept editor would hold other tools' keys: that edit ends with its Type layer kept,
        // as a refused Multichannel commit does.
        if ends_an_edit && app.ui.text_edit.as_ref().is_some_and(|ed| worked_on_layer(app, ed)) {
            return;
        }
        projects_glyphs = false;
    }
    let Some(ed) = app.ui.text_edit.take() else { return };
    // The key of the edit's latest step, while nothing else came after it.
    let own_step = app.session.active().filter(|_| latest_step_matches(app, &ed.session)).and_then(|st| st.coalesce.clone());
    app.type_edit_origin = None;
    // An undone step still counts while it is available to redo.
    let recorded = app
        .recorded_type_edit
        .take()
        .is_some_and(|(key, rows)| key == ed.session && app.session.active().is_some_and(|st| rows.iter().any(|&id| st.history.row_of(id).is_some())))
        || latest_step_matches(app, &ed.session);
    app.ui.type_mask_layer_changes = None;
    let mask_start = app.ui.type_mask_start.take();
    if let Some(tool) = app.ui.text_edit_return_tool.take()
        && app.ui.tool.is_type()
    {
        app.ui.tool = tool;
    }
    if projects_glyphs {
        // #28617: the reference application leaves the Type tool at None after this commit, and the
        // next text in any document starts with it.
        app.ui.tool_options.type_aa = "none".into();
        // The projection removed the working layer: the layer below it is only active again, as after a Type Mask.
        super::chosen_preset::new_text_gone(app, &ed.session, true);
        return;
    }
    let Some(text) = text else { return };
    if ed.mask {
        // Type Mask: the text's glyphs combine with the selection the way the mask was started
        // (#12508): ⇧ at the click adds them, ⌥ at the start of a drag subtracts them, anything else
        // replaces, as in the reference application (#12073). Modifiers held only at this commit have
        // no say (#12073), and the working layer goes, all in the session's one history step.
        // No text: nothing changes.
        if !text.trim().is_empty()
            && let Err(e) = app.run(
                "type.createSelection",
                json!({"layer": ed.layer, "removeLayer": true, "operation": mask_operation(ed.mask_start_mode), "coalesce": ed.session}),
            )
        {
            app.ui.status = e;
            app.ui.status_error = true;
        }
        // No selection was made: take the session back as Cancel does, which also removes the
        // hidden working layer when an edit of the layer kept active (Properties) ended its
        // history run and the undo stopped short of it.
        if current_text(app, LayerId(ed.layer)).is_some() {
            cancel_mask(app, &ed, mask_start.as_ref());
        }
        super::chosen_preset::new_text_gone(app, &ed.session, true);
        return;
    }
    // #17919: a Multichannel document prints the glyphs into its active inks in the same step.
    if ed.created && !text.trim().is_empty() && app.session.active().is_some_and(|st| photocraft_engine::type_cmds::commits_as_ink_fill(st, layer)) {
        let params = json!({"layer": ed.layer, "removeLayer": true, "operation": "new", "coalesce": ed.session, "fillInks": true});
        if let Err(e) = app.run("type.createSelection", params) {
            // The refused step left the document alone: keep today's type layer, so what was typed
            // is not lost with a selection that was never made.
            //
            // #12047: the session ends here, so the retained layer takes the name from its text
            // like every other first commit - the document's generic "Layer N" name was only its
            // provisional one while the text was being edited.
            let name = photocraft_engine::type_cmds::layer_name(&text);
            let _ = app.run("type.edit", json!({"layer": ed.layer, "name": name, "coalesce": ed.session}));
            // Re-show the refusal after that: the command shell clears an error status on the
            // next command that succeeds (`app::commands`), which the rename above is.
            app.ui.status = e;
            app.ui.status_error = true;
            return;
        }
        photocraft_engine::type_cmds::name_selection_commit(&mut app.session);
        // The ink print removed the working layer too.
        super::chosen_preset::new_text_gone(app, &ed.session, true);
        return;
    }
    if text.trim().is_empty() && ed.created {
        drop_new_layer(app, ed.layer);
        super::chosen_preset::new_text_gone(app, &ed.session, true);
    } else if ed.created {
        let name = photocraft_engine::type_cmds::layer_name(&text);
        let _ = app.run("type.edit", json!({"layer": ed.layer, "name": name, "coalesce": ed.session}));
        // A refused Indexed/Bitmap commit ended by a switch keeps its type layer: re-show the
        // refusal, which the rename's success just cleared (`app::commands`).
        if let Some(error) = refusal {
            app.ui.status = error;
            app.ui.status_error = true;
        }
    } else if let Some(key) = own_step.filter(|_| ends_an_edit && text.is_empty() && auto_named_empty(app, layer)) {
        // #33088: the reference application names a layer kept without its text "Layer N", in the edit's own state.
        // A name the user gave it stays.
        if let Some(name) = app.session.active().map(|st| st.doc.next_layer_name("Layer")) {
            let _ = app.run("type.edit", json!({"layer": ed.layer, "name": name, "provisionalName": true, "coalesce": key}));
        }
    } else if ends_an_edit && worked_on_layer(app, &ed) && !recorded {
        // Ending an edit of an existing layer is a step of its own even when the session changed
        // nothing (#12050), so the History list shows the edit the user just ended. The Cancel
        // button ends through `cancel`, which never runs this.
        let _ = app.run("type.edit", json!({"layer": ed.layer, "coalesce": ed.session}));
    }
}

/// Does the layer have the name the engine gives a type layer whose text was deleted, and not one the user typed that
/// reads the same?
fn auto_named_empty(app: &PhotocraftApp, layer: LayerId) -> bool {
    app.session.active().and_then(|st| st.doc.layer(layer)).is_some_and(|l| l.name == photocraft_engine::type_cmds::layer_name(""))
        && photocraft_engine::type_cmds::follows_text(&app.session, layer)
}

/// The `type.createSelection` `operation` the mode a Type Mask was started with (#12508) asks for.
fn mask_operation(mode: Option<MaskSelectionMode>) -> &'static str {
    match mode {
        Some(MaskSelectionMode::Add) => "add",
        Some(MaskSelectionMode::Subtract) => "subtract",
        // No mode: today's rule (#12073). A start never adds and subtracts at once, and never
        // intersects, which the reference application did not show for ⇧⌥ (#12508).
        None => "new",
    }
}

/// A coalesce key for one step of its own inside a Type Mask session: its ⇧⌘ character toggles are one
/// history step per press (not measured in the reference application, #28582), so each press takes a
/// fresh key and no two presses share a state. The key still names the session, which is how
/// [`typing_mask_rows`] and [`undo_session`] find the session's states.
fn session_step_key(app: &mut PhotocraftApp, session: &str) -> String {
    format!("{session}-{}", app.ui.alloc_id())
}

/// Remember a Type edit's history step, of a new layer or an existing one, even if a later command changes the
/// coalescing key (deleting a snapshot ends the run of merged edits, #30343): the session owns these rows whatever
/// the key says, and Cancel takes them back.
pub(crate) fn remember_history_step(app: &mut PhotocraftApp) {
    if let Some(ed) = &app.ui.text_edit
        && ed.document.is_none_or(|doc| active_doc_id(app) == Some(doc))
        && latest_step_matches(app, &ed.session)
        && let Some(st) = app.session.active()
        && let Some(row) = st.history.row_id(st.history.past_len())
    {
        let Some((_, rows)) = app.recorded_type_edit.as_mut().filter(|(key, _)| *key == ed.session) else {
            app.recorded_type_edit = Some((ed.session.clone(), vec![row]));
            return;
        };
        // Coalesced keystrokes share a row. Undo can discard the newest step
        // while the history limit can evict the oldest, so remember both.
        if rows.last() == Some(&row) {
            return;
        }
        if rows.len() > st.history.max_states {
            let kept: std::collections::HashSet<_> = st.history.kept_ids().collect();
            rows.retain(|id| kept.contains(id));
        }
        rows.push(row);
    }
}

/// The id of the active document's current history state.
fn current_row_id(app: &PhotocraftApp) -> Option<u64> {
    let history = &app.session.active()?.history;
    history.row_id(history.past_len())
}

fn latest_step_matches(app: &PhotocraftApp, session: &str) -> bool {
    app.session
        .active()
        .and_then(|st| st.coalesce.as_deref())
        .and_then(|key| key.strip_prefix(session))
        .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with('-'))
}

/// Has this session opened a history state of its own in the document `st`?
fn recorded_in(st: &photocraft_engine::DocState, ed: &TextEdit) -> bool {
    let pressed = format!("{}-", ed.session);
    st.coalesce.as_deref().is_some_and(|k| k == ed.session || k.starts_with(pressed.as_str()))
}

/// #13097: how many of the newest History states of `st` a Type Mask being typed holds: the state
/// that made its hidden working layer, every later state of the session (its ⇧⌘ character toggles,
/// #12089) and the current one. The reference application lists none of them while the mask is
/// typed; its commit is the one "Type Mask Tool" state, and a cancel leaves nothing. These are the
/// states [`undo_session`] takes back on a cancel. Anything else: 0.
pub(crate) fn typing_mask_rows(app: &PhotocraftApp, st: &photocraft_engine::DocState) -> usize {
    let Some(ed) = app.ui.text_edit.as_ref().filter(|ed| ed.mask) else { return 0 };
    let layer = LayerId(ed.layer);
    if ed.document.is_some_and(|d| d != st.doc.id.0) || !recorded_in(st, ed) || text_layer(&st.doc, layer).is_none() {
        return 0;
    }
    let h = &st.history;
    1 + (0..h.past_len()).rev().take_while(|&i| h.state(i).is_some_and(|d| text_layer(&d, layer).is_some())).count()
}

/// Is a Type tool still the tool holding this session? The frame commits the edit when a tool
/// switch takes the work on (#6483), also between the Type tools and the Type Mask tools; that is
/// not an edit of the layer, so #12050's state is not opened for it.
fn user_ends_the_edit(app: &PhotocraftApp) -> bool {
    app.ui.tool.is_type() && app.ui.text_edit.as_ref().is_some_and(|ed| ed.mask == app.ui.tool.is_type_mask())
}

/// Is the session's layer still the one worked on? Selecting another layer or document commits the
/// session (#6483); #12050 does not measure that, so it records nothing. A background document's
/// edit is checked in its own document, where [`commit_ending`] has just made it active, so a
/// document switch cannot be told from an in-place commit here: [`commit_ending`] already found the
/// switch and passes `by_user` false, which is what keeps the unchanged edit from recording there
/// (#12050 review c4502824764).
fn worked_on_layer(app: &PhotocraftApp, ed: &TextEdit) -> bool {
    app.session.active().is_some_and(|st| st.active_layer == Some(LayerId(ed.layer))) || mask_kept_layer(app, ed)
}

/// A mask's worker is deliberately inactive; only its unchanged original document/layer choice
/// keeps that session open. A later selection, even one that returns to the original layer, ends it.
fn mask_kept_layer(app: &PhotocraftApp, ed: &TextEdit) -> bool {
    ed.mask
        && edit_home(app, ed) == app.session.active_index()
        && app.session.active().is_some_and(|st| text_layer(&st.doc, LayerId(ed.layer)).is_some())
        && app.ui.type_mask_layer_changes == Some(app.session.active_layer_changes())
}

/// Only the document holding the live mask disables its Layers panel.
pub(crate) fn mask_editing(app: &PhotocraftApp) -> bool {
    app.ui.text_edit.as_ref().is_some_and(|ed| {
        ed.mask && edit_home(app, ed) == app.session.active_index() && app.session.active().is_some_and(|st| text_layer(&st.doc, LayerId(ed.layer)).is_some())
    })
}

/// Commit the edit once its layer is no longer the one worked on (#6483): another layer became
/// active (a Layers panel menu, the canvas layer picker, automation) or another document did (a
/// tab, File ▸ New/Open). Photoshop commits then; left open, the session took single-key
/// shortcuts as typing and typed into whichever document was active.
pub fn end_if_left(app: &mut PhotocraftApp) {
    let Some(ed) = app.ui.text_edit.as_ref() else { return };
    let layer = LayerId(ed.layer);
    if edit_home(app, ed).is_none_or(|h| Some(h) != app.session.active_index()) {
        commit(app);
        app.ui.type_aa_followed = None;
        return;
    }
    let Some(st) = app.session.active() else { return };
    if st.active_layer == Some(layer) || mask_kept_layer(app, ed) {
        return;
    }
    // The selection just made stands: ending an empty Type Mask undoes its session, and undo
    // restores the selection from before it.
    let chosen = (st.active_layer, st.selected_layers.clone(), st.layer_anchor);
    let new_text_gone = ed.created && text_layer(&st.doc, layer).is_none();
    // The commit takes the edit, and with it the key a chosen type preset knows the new text by.
    let session = ed.session.clone();
    // A selection made after the new text went away (the marker `follow_anti_alias` took) is the user's choice.
    let chosen_since = app.ui.type_aa_gone_changes.take().is_some_and(|m| m != app.session.active_layer_changes());
    commit(app);
    let moved = app.session.active().is_some_and(|st| (st.active_layer, &st.selected_layers, st.layer_anchor) != (chosen.0, &chosen.1, chosen.2));
    if moved {
        let _ = app.session.restore_layer_selection(chosen.0, &chosen.1, chosen.2);
    }
    // The user chose this layer, also when the edit left none of its own: the tool takes its method (#28616). When the
    // new text went away under the edit (a History step) and no other layer was chosen since, the layer from before it
    // is only active again: the tool keeps its method and a type preset chosen before stays in force, as after a cancel.
    if new_text_gone && !chosen_since {
        super::chosen_preset::new_text_gone(app, &session, true);
    } else {
        app.ui.type_aa_followed = None;
    }
}

/// Tells the engine which layer of the active document has its text open for editing.
pub(crate) fn tell_edited_layer(app: &mut PhotocraftApp) {
    let edit = app.ui.text_edit.as_ref().filter(|ed| edit_home(app, ed).is_some_and(|home| app.session.active_index() == Some(home)));
    app.session.edited_text_layer = edit.map(|ed| LayerId(ed.layer));
}

/// End an empty Type Mask session before engine command `id` runs (#12089). Its hidden working
/// layer is undone only while the session's step is the latest, so a command that records a step
/// of its own would leave the layer and its "New Type Layer" state behind. The reference
/// application ends the mask session first: History then reads only the command's state. The
/// session's own commands (its coalesce key) and the History steps (Undo / Redo, Step Backward /
/// Forward, Toggle Last State and the History panel's states), which reach the session's step
/// themselves, keep it open; ending it first would spend one of their steps. So do the commands
/// that leave the document alone (queries, the tool colours), Save Default Type Styles and a Load of
/// them that replaces nothing, which record no step (#27923, #28285), and `prefs.set` of Search preferences only. A mask with text keeps today's behaviour. The command also learns
/// here which layer is the mask's working layer.
pub(crate) fn end_empty_mask_before(app: &mut PhotocraftApp, id: &str, params: &serde_json::Value) {
    tell_edited_layer(app);
    note_mask_layer(app);
    let Some(ed) = app.ui.text_edit.as_ref().filter(|ed| ed.mask) else { return };
    let own = format!("{}-", ed.session);
    let key = params.get("coalesce").and_then(serde_json::Value::as_str);
    if key.is_some_and(|k| k == ed.session || k.starts_with(own.as_str()))
        || steps_history(id)
        || leaves_document(id)
        || keeps_edit_open(app, id, params)
        || sets_only_search_prefs(id, params)
    {
        return;
    }
    let Some(home) = edit_home(app, ed).and_then(|i| app.session.documents().get(i)) else { return };
    let empty = text_layer(&home.doc, LayerId(ed.layer)).is_some_and(|t| t.text.trim().is_empty());
    if empty {
        commit_ending(app, false);
    }
}

/// `prefs.set` that sets only Search preferences (`search.*`, the switches on the Search panel's Preferences page): it
/// records no step and leaves the document alone, so an empty mask stays open through it. Any other path, or a mix of
/// paths, ends the mask like any other command.
fn sets_only_search_prefs(id: &str, params: &serde_json::Value) -> bool {
    if id != "prefs.set" {
        return false;
    }
    let search = |path: &str| path.starts_with("search.");
    if let Some(path) = params.get("path").and_then(serde_json::Value::as_str) {
        return params.get("values").is_none() && search(path);
    }
    params.get("values").and_then(serde_json::Value::as_object).is_some_and(|values| !values.is_empty() && values.keys().all(|path| search(path)))
}

/// Tells the session which layer of the active document is the open Type Mask's working layer.
pub(crate) fn note_mask_layer(app: &mut PhotocraftApp) {
    let mask = app.ui.text_edit.as_ref().filter(|ed| ed.mask);
    app.session.type_mask_layer = mask.filter(|ed| edit_home(app, ed).is_some_and(|home| app.session.active_index() == Some(home))).map(|ed| LayerId(ed.layer));
}

/// Type › Save and Load Default Type Styles record no step, so a text edit stays open through them. A load that
/// replaces styles of the document does record steps (#28285).
fn keeps_edit_open(app: &PhotocraftApp, id: &str, params: &serde_json::Value) -> bool {
    let replaces = || photocraft_engine::type_extra_cmds::default_styles_load_replaces(&app.session, params);
    id == "type.saveDefaultTypeStyles" || (id == "type.loadDefaultTypeStyles" && !replaces())
}

/// Commands that don't change the document: the engine's queries (`type.info`, `command.list`,
/// every `.list`, `.get` and `.info` reader and the few others named here) and the colour commands
/// (set, switch and default colours), which only change the tool colours: the Color panel runs the
/// first with its own coalesce key, the toolbar's colour icons run the others with none. Moving a
/// document tab (`document.move`) only reorders the open documents. They keep the empty mask open. The list is explicit: an engine command that isn't journaled can still
/// change the document (`actions.play` records an "Action" state, `timeline.*`), and those end
/// the empty mask like any other command.
fn leaves_document(id: &str) -> bool {
    id.ends_with(".list")
        || id.ends_with(".get")
        || id.ends_with(".info")
        || matches!(
            id,
            "tools.setColors"
                | "tools.swapColors"
                | "tools.defaultColors"
                | "session.inspect"
                | "document.inspect"
                | "document.pixel"
                | "document.sampleColor"
                | "layer.pickAt"
                | "layer.copyCSS"
                | "layer.layerStyle.defaultFor"
                | "type.fonts"
                | "type.hitTest"
                | "type.caret"
                | "type.navigate"
                | "edit.profileInfo"
                | "image.detectFaces"
                // Only reorders the open documents: a tab dragged along the strip, a floating window docked last.
                | "document.move"
        )
}

/// Commands that move through the History instead of recording a step of their own. Selecting a
/// snapshot records a new state, so it ends the empty mask like any other command.
fn steps_history(id: &str) -> bool {
    matches!(
        id,
        "edit.undo"
            | "edit.redo"
            | "history.undo"
            | "history.redo"
            | "history.stepBackward"
            | "history.stepForward"
            | "edit.toggleLastState"
            | "history.selectState"
    )
}

/// The open Type Mask that made its working layer, as [`end_undone_mask`] takes it: the session,
/// the document's id, the working layer and the document the mask started from. Read before a
/// command runs.
pub(crate) struct OpenMask {
    session: String,
    doc: photocraft_doc::DocId,
    worker: LayerId,
    start: Option<std::sync::Arc<photocraft_doc::Document>>,
}

pub(crate) fn open_mask(app: &PhotocraftApp) -> Option<OpenMask> {
    let ed = app.ui.text_edit.as_ref().filter(|ed| ed.mask && ed.created)?;
    let home = edit_home(app, ed).and_then(|i| app.session.documents().get(i))?;
    Some(OpenMask { session: ed.session.clone(), doc: home.doc.id, worker: LayerId(ed.layer), start: app.ui.type_mask_start.clone() })
}

/// The document the mask `worker` started from, if `start` is it: one of `st` that lacks the layer.
fn mask_start(
    st: &photocraft_engine::DocState,
    worker: LayerId,
    start: Option<&std::sync::Arc<photocraft_doc::Document>>,
) -> Option<std::sync::Arc<photocraft_doc::Document>> {
    start.filter(|doc| doc.id == st.doc.id && doc.layer(worker).is_none()).cloned()
}

/// A command that took the Type Mask `mask` ([`open_mask`] before it ran) its working layer away (an
/// Undo, a click on an earlier History state) has undone the whole session: it ends here, and no
/// redo brings that layer back as a text layer (#33252). The edit may already have ended during the
/// command (a Type transform dropped with the layer it lost): the undone states are seen to all the
/// same.
pub(crate) fn end_undone_mask(app: &mut PhotocraftApp, mask: Option<OpenMask>) {
    let Some(OpenMask { session, doc, worker, start }) = mask else { return };
    let Some(st) = app.session.documents().iter().find(|st| st.doc.id == doc) else { return };
    if st.doc.layer(worker).is_some() {
        return;
    }
    // What the edit left goes with it, unless another edit began during the command.
    if app.ui.text_edit.as_ref().is_none_or(|ed| ed.session == session && ed.layer == worker.0) {
        crate::type_box_preview::discard(app);
        crate::type_font_preview::clear(app);
        crate::type_transform::reset(app);
        app.ui.text_edit = None;
        app.ui.text_edit_return_tool = None;
        app.ui.type_mask_layer_changes = None;
        app.ui.type_mask_start = None;
        app.ui.type_insertion_style = None;
    }
    if let Some(st) = app.session.document_mut(doc) {
        strip_undone(st, worker, start.as_ref());
    }
}

/// Take the mask's working layer `worker` out of every undone state, so no redo or click on a later
/// History state brings it back (#33252): a state whose step changed that layer and nothing
/// [`changes_more_than`] sees (the session's own) goes, another command's step made while the mask
/// was open (Canvas Size, Select All, a new guide) stays without it, unless that leaves the document
/// without a layer: then it goes too. A state of the session's own that is the History Brush's source
/// stays the source, without the layer. The state that made the layer is compared with the document
/// the mask started from (`start`), not with the state listed before it: in non-linear History that
/// can be a later state the mask's step moved behind it. Returns whether an undone state held the layer.
fn strip_undone(st: &mut photocraft_engine::DocState, worker: LayerId, start: Option<&std::sync::Arc<photocraft_doc::Document>>) -> bool {
    use photocraft_engine::UndoneState;
    let current = st.doc.clone();
    let start = mask_start(st, worker, start);
    st.history.rework_undone(&current, |before, state| {
        if state.layer(worker).is_none() {
            return UndoneState::Keep;
        }
        let before = match &start {
            Some(start) if before.layer(worker).is_none() => &**start,
            _ => before,
        };
        let mut doc = state.clone();
        doc.remove(worker);
        if doc.layers.is_empty() {
            // The worker was the only layer left (the step deleted the others): no redo may
            // bring back a document without a layer.
            UndoneState::Discard
        } else if before.layer(worker) != state.layer(worker) && !changes_more_than(before, state, worker) {
            UndoneState::DiscardUnlessSource(std::sync::Arc::new(doc))
        } else {
            UndoneState::Replace(std::sync::Arc::new(doc))
        }
    })
}

/// Cancel the editing session: undo it back to where it started (removes a new layer).
pub fn cancel(app: &mut PhotocraftApp) {
    app.ui.type_insertion_style = None;
    // The session is undone below, which took the dragged box with it before too.
    crate::type_box_preview::discard(app);
    crate::type_transform::reset(app);
    let Some(ed) = app.ui.text_edit.take() else { return };
    let recorded = app.recorded_type_edit.take().filter(|(key, _)| *key == ed.session);
    app.type_edit_origin = None;
    if let Some(tool) = app.ui.text_edit_return_tool.take()
        && app.ui.tool.is_type()
    {
        app.ui.tool = tool;
    }
    app.ui.type_mask_layer_changes = None;
    let start = app.ui.type_mask_start.take();
    // A snapshot deleted while the session was open is no step of it: Undo would bring it back instead of taking a typing
    // step back. It is set aside for the walk below and held again after it (#30343).
    let home = edit_home(app, &ed).and_then(|home| app.session.documents().get(home).map(|st| st.doc.id));
    let aside = home.and_then(|id| app.session.document_mut(id).and_then(|st| st.history.take_deleted_snapshot()).map(|deleted| (id, deleted)));
    if ed.mask {
        // The deletion ended the run of merged edits, so the key no longer says the session's state is the current one.
        if let Some(st) = home.and_then(|id| app.session.document_mut(id))
            && st.coalesce.is_none()
            && recorded.as_ref().is_some_and(|(_, rows)| st.history.row_id(st.history.past_len()).is_some_and(|row| rows.contains(&row)))
        {
            st.coalesce = Some(ed.session.clone());
        }
        cancel_mask(app, &ed, start.as_ref());
    } else {
        if let Some((_, rows)) = recorded {
            undo_recorded_steps(app, &ed, &rows);
        }
        undo_session(app, &ed, None);
    }
    if let Some((id, deleted)) = aside
        && let Some(st) = app.session.document_mut(id)
    {
        st.history.hold_deleted(deleted);
    }
    if ed.created {
        // A step of its own can keep the new layer (#12047): its method, restored by the undo, is then to be followed.
        super::chosen_preset::new_text_gone(app, &ed.session, ed.mask || current_text(app, LayerId(ed.layer)).is_none());
    }
}

/// Undo the history states `rows` that an edit of an existing layer recorded
/// ([`remember_history_step`]), newest first, for as long as the current state is one of them: the
/// session's typing and its formatting keys can be states of their own (#28583). States from before
/// the session are not in `rows`, and another command's state made during it ends the walk.
fn undo_recorded_steps(app: &mut PhotocraftApp, ed: &TextEdit, rows: &[u64]) {
    // Row ids count per document.
    if ed.document.is_some_and(|doc| active_doc_id(app) != Some(doc)) {
        return;
    }
    for _ in rows {
        if !current_row_id(app).is_some_and(|row| rows.contains(&row)) || app.run("edit.undo", json!({})).is_err() {
            break;
        }
    }
}

/// Delete a layer this session made and keeps nothing of. Any other `layer.delete` of it is refused while it has Lock All
/// or sits in a group with Lock All (#30489), for instance a lock the Layers panel put on the empty layer during the edit;
/// the tool's own drop ignores both.
fn drop_new_layer(app: &mut PhotocraftApp, layer: u64) {
    app.session.type_tool_dropping_layer = Some(LayerId(layer));
    // A failure is already in the status bar ([`PhotocraftApp::run`]) and the layer stays in the Layers panel.
    let _ = app.run("layer.delete", json!({"layer": layer}));
    app.session.type_tool_dropping_layer = None;
}

/// How many History states an open edit that deleted all the text of an existing type layer has to take back to be as
/// before the edit (#33088). `None` when the text is not gone or was not there before, or when the edit cannot be taken
/// back alone: another change came between its states or after them (also one stepped back over, which stays to redo),
/// the state before it is no longer held, or stepping back would land on another state than the one the edit began on
/// (non-linear History keeps later states between them).
fn emptied_steps(app: &PhotocraftApp) -> Option<usize> {
    let ed = app.ui.text_edit.as_ref().filter(|ed| !ed.created && !ed.mask)?;
    let st = app.session.active()?;
    let layer = LayerId(ed.layer);
    if !text_layer(&st.doc, layer)?.text.is_empty() {
        return None;
    }
    let (_, rows) = app.recorded_type_edit.as_ref().filter(|(key, _)| *key == ed.session)?;
    let h = &st.history;
    let own = |i: usize| h.row_id(i).is_some_and(|id| rows.contains(&id));
    let steps = (0..=h.past_len()).rev().take_while(|&i| own(i)).count();
    let start = (h.past_len() + 1).checked_sub(steps + 1)?;
    // With non-linear History, later states can sit between the state the edit began on and its own rows: stepping back
    // must land on the state the edit began on, not on another one.
    let (_, origin) = app.type_edit_origin.as_ref().filter(|(key, _)| *key == ed.session)?;
    if h.row_id(start) != Some(*origin) {
        return None;
    }
    // A state of another change that was stepped back over still holds the emptied text in its snapshot: it would stay
    // to redo into the discarded edit, so the edit is committed instead.
    let redo_rows = h.past_len() + 1..h.past_len() + 1 + h.redo_labels().count();
    if !redo_rows.into_iter().all(own) {
        return None;
    }
    let had_text = text_layer(&*h.state(start)?, layer).is_some_and(|t| !t.text.is_empty());
    (steps > 0 && had_text && !(0..start).any(own)).then_some(steps)
}

/// Would [`discard_emptied`] take the open edit back?
pub(super) fn emptied(app: &PhotocraftApp) -> bool {
    emptied_steps(app).is_some()
}

/// Ends an edit that deleted all the text of an existing layer as Escape and a click outside do in the reference
/// application (#33088): the text and the name are as before the edit, and none of its History states stays, not even to
/// redo; a recorded action keeps neither the edit nor the History steps made during it ([`photocraft_engine::type_edit_steps::drop_discarded`]).
/// Returns false, with the edit still open, when there is nothing to take back (see [`emptied_steps`]). A step back that
/// fails (a background job holds the document) takes nothing: the edit stays open, the status says why, and this returns
/// true, so the caller neither commits nor cancels it.
pub(super) fn discard_emptied(app: &mut PhotocraftApp) -> bool {
    let Some(steps) = emptied_steps(app) else { return false };
    let rows = app.recorded_type_edit.as_ref().map(|(_, rows)| rows.clone()).unwrap_or_default();
    let mark = app.session.journal.len();
    for taken in 0..steps {
        // Step Backward, not Undo: with the legacy undo shortcuts a second Undo is a redo.
        if let Err(error) = app.run("history.stepBackward", json!({})) {
            for _ in 0..taken {
                let _ = app.run("history.stepForward", json!({}));
            }
            app.session.journal.truncate(mark);
            app.ui.status = error;
            app.ui.status_error = true;
            return true;
        }
    }
    if let Some(st) = app.session.active_mut() {
        while st.history.row_id(st.history.past_len() + 1).is_some_and(|id| rows.contains(&id)) && st.history.remove_later(0) {}
    }
    if let Some((key, layer)) = app.ui.text_edit.as_ref().map(|ed| (ed.session.clone(), LayerId(ed.layer))) {
        photocraft_engine::type_edit_steps::drop_discarded(&mut app.session, &key, layer, mark);
    }
    cancel(app);
    true
}

/// Remove only this mask's hidden worker in its owning document. An unrelated retained-layer
/// edit may have ended its coalesced history run, so undo alone cannot always remove it.
fn cancel_mask(app: &mut PhotocraftApp, ed: &TextEdit, start: Option<&std::sync::Arc<photocraft_doc::Document>>) {
    let current = app.session.active_index();
    let Some(home) = edit_home(app, ed) else { return };
    let used = app.session.use_order();
    if Some(home) != current {
        app.session.set_active(home);
    }
    let chosen = app.session.active().map(|st| (st.active_layer, st.selected_layers.clone(), st.layer_anchor));
    undo_session(app, ed, start);
    let worker = LayerId(ed.layer);
    if ed.created && app.session.active().is_some_and(|st| st.doc.layer(worker).is_some_and(|layer| !layer.visible && text_layer(&st.doc, worker).is_some())) {
        drop_new_layer(app, ed.layer);
    }
    // Undo must not replace a layer selection made after the mask began.
    if let Some((active, selected, anchor)) = chosen
        && active != Some(worker)
    {
        let _ = app.session.restore_layer_selection(active, &selected, anchor);
    }
    if let Some(current) = current.filter(|current| *current != home) {
        app.session.set_active(current);
        app.session.restore_use_order(used);
    }
}

/// Did the step from `before` to `after` change the canvas (its size or resolution), the selection,
/// or a layer other than `layer` (a group's own fields too)? Showing or hiding a layer need not be a
/// step of its own, so a difference in visibility does not count, nor does a group being expanded.
pub(super) fn changes_more_than(before: &photocraft_doc::Document, after: &photocraft_doc::Document, layer: LayerId) -> bool {
    let others = |doc: &photocraft_doc::Document| {
        let rest = doc.walk().into_iter().filter(|(_, _, l)| l.id != layer);
        rest.map(|(_, _, l)| {
            let mut own = photocraft_doc::Layer { visible: true, ..l.clone() };
            // A group is compared by its own fields: its layers are listed by the walk too.
            if let photocraft_doc::LayerContent::Group(group) = &mut own.content {
                group.children.clear();
                group.expanded = true;
            }
            (l.id, own)
        })
        .collect::<Vec<_>>()
    };
    before.size != after.size || before.resolution_dpi != after.resolution_dpi || before.selection != after.selection || others(before) != others(after)
}

/// Take back the step that made the mask's working layer with `Session::rollback`, when it is still
/// the latest record, made from `start`, and the listed state before it is not `start`: non-linear
/// History moved later states in between, which the rollback puts back where they were, so the image
/// is the one the mask started from. Returns whether it did.
fn rollback_first_step(app: &mut PhotocraftApp, start: Option<&photocraft_doc::Document>) -> bool {
    let Some(start) = start else { return false };
    let moved = app.session.active().is_some_and(|st| {
        let h = &st.history;
        h.recorded_before().is_some_and(|before| *before == *start)
            && h.past_len().checked_sub(1).and_then(|i| h.state(i)).is_some_and(|listed| *listed != *start)
    });
    moved && app.session.rollback()
}

/// The mask's first step was taken back with Undo steps, not by [`rollback_first_step`] (a step of its
/// own came after it, so it was no longer the latest record), and the state listed before it is not
/// the document the mask started from: return to the nearest earlier state that is, as a click on it
/// in the History panel does. The states stepped back over stay to redo. Does nothing when the
/// working layer is still there, the document is the start already, or no state holds the start (the
/// state limit dropped it).
fn select_start_state(app: &mut PhotocraftApp, start: Option<&photocraft_doc::Document>, layer: LayerId) {
    let Some(start) = start else { return };
    let row = app.session.active().filter(|st| st.doc.layer(layer).is_none() && *st.doc != *start).and_then(|st| {
        let h = &st.history;
        (0..h.past_len()).rev().find(|&i| h.state(i).is_some_and(|doc| *doc == *start))
    });
    if let Some(row) = row {
        let _ = app.run("history.selectState", json!({"state": row}));
    }
}

/// Undo the session's history step, if it is still the latest. A Type Mask session can own more
/// than one: its ⇧⌘ character toggles are steps of their own ([`session_step_key`]) after the
/// "New Type Layer" step that made the working layer (#12089). They go newest first, back to the
/// newest state without that layer; the states before the session don't have it, so they stay. A
/// step that left the working layer as it was, or changed more than it, is another command's (a
/// Properties edit of the layer that stayed active, Canvas Size): the undo stops there, so Cancel
/// keeps that edit, and [`cancel_mask`] deletes the working layer instead. The step that made the
/// working layer is compared with the document the mask started from (`start`), not with the state
/// listed before it: with Allow Non-Linear History that is a later state the step moved behind it.
/// When that step is still the latest record and the listed state before it is not the start, it is
/// taken back with `Session::rollback`, which puts the moved states back where they were.
fn undo_session(app: &mut PhotocraftApp, ed: &TextEdit, start: Option<&std::sync::Arc<photocraft_doc::Document>>) {
    if ed.mask {
        let layer = LayerId(ed.layer);
        let start = app.session.active().and_then(|st| mask_start(st, layer, start));
        // The session leaves nothing to redo that holds the working layer (#33252): its own states
        // go (the History Brush's source stays, without the layer), another command's keep their
        // step without the layer. With any of them undone, no other command has recorded a step
        // since, so what is left goes too.
        let forget = |app: &mut PhotocraftApp| {
            let start = start.as_ref();
            app.session.active_mut().is_some_and(|st| strip_undone(st, layer, start))
        };
        let stepped_back = forget(app);
        if !stepped_back && !latest_step_matches(app, &ed.session) {
            return;
        }
        // The steps to take back, whether the last of them is the one that made the working layer, and
        // whether the state listed before that one is not the document the mask started from.
        let (steps, first_is_last, listed_before_differs) = app.session.active().map_or((0, false, false), |st| {
            let h = &st.history;
            let doc_at = |i: usize| if i == h.past_len() { Some(st.doc.clone()) } else { h.state(i) };
            let mut steps = 0;
            for after in (1..=h.past_len()).rev() {
                let (Some(after_doc), Some(before_doc)) = (doc_at(after), doc_at(after - 1)) else { break };
                let made = text_layer(&before_doc, layer).is_none();
                let compared = match &start {
                    Some(start) if made => &**start,
                    _ => &*before_doc,
                };
                if changes_more_than(compared, &after_doc, layer) {
                    break;
                }
                if made {
                    // The step that made the working layer: the session's first.
                    let differs = start.as_ref().is_some_and(|start| !std::sync::Arc::ptr_eq(start, &before_doc) && **start != *before_doc);
                    return (steps + 1, true, differs);
                }
                if before_doc.layer(layer) == after_doc.layer(layer) {
                    break;
                }
                steps += 1;
            }
            (steps, false, false)
        });
        let mut completed = true;
        let mut rolled_back = false;
        for i in 0..steps {
            if first_is_last && i + 1 == steps && rollback_first_step(app, start.as_deref()) {
                rolled_back = true;
                continue;
            }
            // Not Undo: with the legacy undo shortcuts a second Undo is a redo.
            if app.run("history.stepBackward", json!({})).is_err() {
                completed = false;
                break;
            }
        }
        if completed && !rolled_back && first_is_last && listed_before_differs {
            select_start_state(app, start.as_deref(), layer);
        }
        forget(app);
        return;
    }
    let coalesced = app.session.active().is_some_and(|s| s.coalesce.as_deref() == Some(ed.session.as_str()));
    if coalesced {
        let _ = app.run("edit.undo", json!({}));
    }
    // #12047: a step of its own (another command's change of the layer) keeps the typed layer, as it
    // always did, and so does a step typed after it. The session ends here, so that layer takes the name of its
    // text like at the first commit and does not stay under its provisional "Layer N" for good.
    if ed.created
        && let Some(text) = current_text(app, LayerId(ed.layer))
    {
        let name = photocraft_engine::type_cmds::layer_name(&text);
        let _ = app.run("type.edit", json!({"layer": ed.layer, "name": name, "coalesce": ed.session}));
    }
}

#[cfg(test)]
#[path = "auto_list_detection_tests.rs"]
mod auto_list_detection_tests;

#[cfg(test)]
#[path = "bare_caret_pending_style_tests.rs"]
mod bare_caret_pending_style_tests;

#[cfg(test)]
#[path = "edit_cancel_formatting_tests.rs"]
mod edit_cancel_formatting_tests;

/// #12041: what the Type tool's commit does in a document whose colour mode has no type layers to
/// keep. The engine side - the mode check, the conversion it reuses and the step's name - is pinned
/// in `photocraft-engine`'s `cmd::type_indexed_mode_tests`; this is the tool's own commit, which is
/// where the difference is measured.
#[cfg(test)]
mod indexed_commit_tests {
    use super::commit;
    use crate::PhotocraftApp;
    use crate::state::Tool;
    use crate::tools::type_tool::host::type_text;

    use crate::canvas::testing::{ToolEvent, tool_event};
    use egui::Modifiers;
    use photocraft_doc::{ColorMode, LayerContent, LayerId, TextLayer};
    use serde_json::json;

    /// A new transparent document in `mode`: `rgb` keeps today's behaviour, `indexed` and `bitmap`
    /// are the two the issue is about.
    fn app(mode: &str) -> Box<PhotocraftApp> {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 200, "background": "transparent"})).unwrap();
        match mode {
            "indexed" => {
                app.run("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "forced": "none"})).unwrap();
                assert_eq!(doc_mode(&app), ColorMode::Indexed, "the document is Indexed Color");
            }
            "bitmap" => {
                app.run("image.mode.grayscale", json!({})).unwrap();
                app.run("image.mode.bitmap", json!({"method": "threshold", "frequency": 12, "shape": "diamond"})).unwrap();
                assert_eq!(doc_mode(&app), ColorMode::Bitmap, "the document is Bitmap");
            }
            "multichannel" => {
                app.run("image.mode.multichannel", json!({})).unwrap();
                assert_eq!(doc_mode(&app), ColorMode::Multichannel, "the document is Multichannel");
            }
            _ => assert_eq!(doc_mode(&app), ColorMode::Rgb, "the document is RGB"),
        }
        app.sync_views();
        app.ui.tool = Tool::Type;
        app
    }

    /// Opens a session with the tool in hand: a click, or a drag from `from` to `to` for a paragraph box.
    // PLAN: tools-w21's shared `type_new` helper replaces this setup.
    fn open(app: &mut PhotocraftApp, from: (f64, f64), to: (f64, f64)) {
        tool_event(app, ToolEvent::Down { x: from.0, y: from.1, pressure: 1.0 }, Modifiers::NONE);
        if from != to {
            tool_event(app, ToolEvent::Move { x: to.0, y: to.1, pressure: 1.0 }, Modifiers::NONE);
        }
        tool_event(app, ToolEvent::Up { x: to.0, y: to.1 }, Modifiers::NONE);
    }

    fn doc_mode(app: &PhotocraftApp) -> ColorMode {
        app.session.active().unwrap().doc.mode
    }

    fn text_of(app: &PhotocraftApp, id: LayerId) -> Option<TextLayer> {
        let doc = app.session.active().unwrap().doc.clone();
        super::text_layer(&doc, id).cloned()
    }

    fn text_layers(app: &PhotocraftApp) -> usize {
        app.session.active().unwrap().doc.walk().into_iter().filter(|(_, _, l)| matches!(l.content, LayerContent::Text(_))).count()
    }

    fn layers(app: &PhotocraftApp) -> usize {
        app.session.active().unwrap().doc.walk().len()
    }

    fn states(app: &PhotocraftApp) -> usize {
        app.session.active().unwrap().history.entries().len()
    }

    fn last_state(app: &PhotocraftApp) -> Option<String> {
        app.session.active().unwrap().history.entries().last().cloned()
    }

    fn selection(app: &PhotocraftApp) -> Option<photocraft_geom::Rect> {
        app.session.active().unwrap().doc.selection.as_ref().map(|m| m.content_bounds())
    }

    /// The reference application, in an Indexed Color and in a Bitmap document: clicking and typing
    /// works and the text is shown while editing, and the commit leaves no type layer but a
    /// selection in the shape of the glyphs, as the one history state named "New Type Layer".
    #[test]
    fn committing_in_indexed_color_or_bitmap_leaves_the_glyphs_selected() {
        // The bounds the same text covers where it does become a layer.
        let mut rgb = app("rgb");
        rgb.ui.tool_options.type_aa = "none".into();
        open(&mut rgb, (80.0, 120.0), (80.0, 120.0));
        type_text(&mut rgb, "Hi");
        commit(&mut rgb);
        let glyphs = rgb.session.active().unwrap().doc.layers.last().unwrap().surface().unwrap().content_bounds();
        assert_eq!(text_layers(&rgb), 1, "an RGB document keeps its type layer");
        assert!(selection(&rgb).is_none(), "and selects nothing");
        assert_eq!(last_state(&rgb).as_deref(), Some("New Type Layer"), "as the session's one state");

        for mode in ["indexed", "bitmap"] {
            let mut app = app(mode);
            let (layers_before, states_before) = (layers(&app), states(&app));

            // Typing: the working layer is there, and shown, as measured.
            open(&mut app, (80.0, 120.0), (80.0, 120.0));
            type_text(&mut app, "Hi");
            assert!(app.ui.text_edit.is_some(), "{mode}: the session is open");
            assert_eq!(text_layers(&app), 1, "{mode}: the text is edited on a layer");

            commit(&mut app);
            assert!(app.ui.text_edit.is_none(), "{mode}: the commit ends the session");
            assert_eq!(text_layers(&app), 0, "{mode}: committing leaves no type layer");
            assert_eq!(layers(&app), layers_before, "{mode}: the working layer went with it");
            assert_eq!(selection(&app), Some(glyphs), "{mode}: the typed glyphs are the selection");
            assert_eq!(states(&app), states_before + 1, "{mode}: one state for the session");
            assert_eq!(last_state(&app).as_deref(), Some("New Type Layer"), "{mode}: and its name");

            app.run("edit.undo", json!({})).unwrap();
            assert!(selection(&app).is_none(), "{mode}: one undo takes the selection");
            assert_eq!(layers(&app), layers_before, "{mode}: and the whole session");
        }
    }

    #[test]
    fn an_unpaintable_image_keeps_its_pixels_when_the_type_tool_commits() {
        for (mode, hidden) in [("indexed", false), ("bitmap", true)] {
            let mut app = app(mode);
            let image = app.session.active().unwrap().doc.layers[0].id;
            app.session
                .edit("Prepare unpaintable image", |doc, _| {
                    let layer = doc.layer_mut(image).unwrap();
                    layer.locks.pixels = !hidden;
                    layer.visible = !hidden;
                    Ok(())
                })
                .unwrap();
            let before = app.session.active().unwrap().doc.clone();
            let history = states(&app);

            open(&mut app, (80.0, 120.0), (80.0, 120.0));
            type_text(&mut app, "Hi");
            assert!(app.ui.text_edit.is_some(), "{mode}: the working text opened");
            commit(&mut app);

            assert!(app.ui.text_edit.is_none(), "{mode}: the edit finished");
            assert!(app.session.active().unwrap().doc.layers == before.layers, "{mode}: no extra layer or pixel edit");
            assert!(selection(&app).is_some_and(|bounds| !bounds.is_empty()), "{mode}: the glyphs are selected");
            assert!(app.ui.status.contains("not painted") && !app.ui.status_error, "{mode}: the status line says the glyphs were not painted");
            assert_eq!(states(&app), history + 1, "{mode}: one history step");
        }
    }

    #[test]
    fn refused_glyph_projection_keeps_the_requested_font_for_the_next_insertion() {
        use super::super::insertion_style;
        use photocraft_text::fonts::{DEFAULT_FAMILY, MONO_FAMILY};
        const MISSING: &str = "\u{250}";

        let mut app = app("indexed");
        open(&mut app, (80.0, 120.0), (80.0, 120.0));
        type_text(&mut app, "x");
        let id = LayerId(app.ui.text_edit.as_ref().unwrap().layer);
        let other = app.session.active().unwrap().doc.layers.iter().find(|layer| layer.id != id).unwrap().id;
        app.run("layer.delete", json!({"layer": other.0})).unwrap();

        assert!(insertion_style::set_font(&mut app, &json!({"font": MONO_FAMILY})));
        type_text(&mut app, MISSING);
        let pending = app.ui.type_insertion_style.as_ref().unwrap();
        assert!(pending.show_run_font, "the missing glyph displays its chosen fallback run");
        assert_eq!(pending.style.font_family, MONO_FAMILY, "the requested font remains the typing choice");

        commit(&mut app);
        let pending = app.ui.type_insertion_style.as_ref().unwrap();
        assert!(app.ui.text_edit.is_some(), "the refused projection keeps the in-place edit open");
        assert!(pending.show_run_font, "the existing fallback run remains the displayed choice");
        assert_eq!(pending.style.font_family, MONO_FAMILY, "the requested font survives refusal");

        type_text(&mut app, "a");
        let layer = text_of(&app, id).unwrap();
        let runs = layer.char_runs();
        assert_eq!(layer.text, format!("x{MISSING}a"));
        assert_eq!(runs[0].style.font_family, DEFAULT_FAMILY, "the prior fallback run stays selected");
        assert_eq!(runs.last().unwrap().style.font_family, MONO_FAMILY, "the next insertion uses the requested font");
    }

    /// #17921: `type.create` is refused in Indexed Color, Bitmap and Multichannel documents, but the
    /// Type tool still clicks, types and shows its text on a working layer there; the commit then
    /// paints and selects the glyphs in Indexed Color and Bitmap (#17918) or, in Multichannel, makes
    /// the selection and prints the glyphs into the active inks (#17919).
    #[test]
    fn the_type_tool_still_types_where_new_type_layer_is_refused() {
        for (mode, keeps_layer) in [("indexed", 0), ("bitmap", 0), ("multichannel", 0)] {
            let mut app = app(mode);
            assert!(app.run("type.create", json!({"x": 80, "y": 120, "text": "Hi"})).is_err(), "{mode}: New Type Layer is refused");
            assert_eq!(text_layers(&app), 0, "{mode}: and made nothing");

            open(&mut app, (80.0, 120.0), (80.0, 120.0));
            type_text(&mut app, "Hi");
            let ed = app.ui.text_edit.as_ref().map(|ed| LayerId(ed.layer));
            assert!(ed.is_some_and(|id| text_of(&app, id).is_some_and(|t| t.text == "Hi")), "{mode}: the tool types on its working layer");
            assert!(!app.session.type_tool_working_layer, "{mode}: the tool's exception ends with its click");

            commit(&mut app);
            assert!(app.ui.text_edit.is_none(), "{mode}: the commit ends the session");
            assert_eq!(text_layers(&app), keeps_layer, "{mode}: the commit does what it did before");
        }
    }

    /// #12041 measures the horizontal point text you click and type. Paragraph (box) text and
    /// vertical type are on its *Not measured* list, whose rule is that they keep today's
    /// behaviour - and today's behaviour is the right one here anyway: a coverage mask cannot bring
    /// back a box that reflows or a column that runs down the page, so their editable layer stays.
    #[test]
    fn paragraph_and_vertical_text_keep_their_type_layer_in_indexed_and_bitmap() {
        use photocraft_doc::text::{Orientation, TextShape};

        for mode in ["indexed", "bitmap"] {
            // A dragged paragraph box.
            let mut boxed = app(mode);
            open(&mut boxed, (40.0, 60.0), (320.0, 180.0));
            type_text(&mut boxed, "Hi");
            let box_layer = LayerId(boxed.ui.text_edit.as_ref().unwrap().layer);
            assert!(matches!(text_of(&boxed, box_layer).map(|t| t.shape), Some(TextShape::Box { .. })), "{mode}: the setup made paragraph text");
            commit(&mut boxed);
            assert_eq!(text_layers(&boxed), 1, "{mode}: paragraph text keeps its editable layer");
            assert!(selection(&boxed).is_none(), "{mode}: and is not turned into a selection");

            // Vertical point text.
            let mut column_app = app(mode);
            column_app.ui.tool = Tool::VerticalType;
            open(&mut column_app, (80.0, 120.0), (80.0, 120.0));
            type_text(&mut column_app, "Hi");
            let column = LayerId(column_app.ui.text_edit.as_ref().unwrap().layer);
            assert!(text_of(&column_app, column).is_some_and(|t| t.orientation == Orientation::Vertical), "{mode}: the setup made vertical text");
            commit(&mut column_app);
            assert_eq!(text_layers(&column_app), 1, "{mode}: vertical text keeps its editable layer");
            assert!(selection(&column_app).is_none(), "{mode}: and is not turned into a selection");
        }
    }

    /// The refusal branch of the conversion above (#12041): when the commit's
    /// `type.createSelection` is refused - its `removeLayer` would leave the document with no
    /// layer at all - the user's own commit keeps the editor open for a retry or Cancel (#17918),
    /// with the provisional "Layer N" name and the refusal in the status bar. When the edit
    /// instead ends without the user's commit (a tool switch, or the Find and Replace match
    /// ending it), the typed layer is kept as a type layer and, the session being over, takes the
    /// name from its text like any other first commit (#12047), and the refusal stays in the
    /// status bar.
    #[test]
    fn a_refused_conversion_still_names_the_retained_layer_from_its_text() {
        for (mode, switch_tool) in [("indexed", false), ("bitmap", false), ("indexed", true), ("bitmap", true)] {
            let mut app = app(mode);
            open(&mut app, (80.0, 120.0), (80.0, 120.0));
            type_text(&mut app, "Hi");
            let id = LayerId(app.ui.text_edit.as_ref().unwrap().layer);
            let name_of = |app: &PhotocraftApp| app.session.active().unwrap().doc.layer(id).unwrap().name.clone();
            assert_eq!(name_of(&app), "Layer 1", "{mode}: the name is provisional while editing");
            // Keep the session open and take the document's other layer away: the commit's
            // conversion with removeLayer would leave no layer at all, which the engine refuses
            // ("a document must keep at least one layer").
            let other = app.session.active().unwrap().doc.layers.iter().map(|l| l.id).find(|lid| *lid != id).unwrap();
            let states_before = states(&app);
            app.run("layer.delete", json!({"layer": other.0})).unwrap();
            commit(&mut app);
            assert!(app.ui.text_edit.is_some(), "{mode}: the user's refused commit keeps the editor for a retry");
            assert!(app.ui.status_error, "{mode}: the refusal is shown in the status bar");
            assert_eq!(name_of(&app), "Layer 1", "{mode}: the session is not over, so the name stays provisional");
            assert_eq!(states(&app), states_before + 1, "{mode}: the refused commit makes no state of its own");

            // An edit that ends without the user's commit finishes the session: a tool switch
            // (#17918) or the Find and Replace match ending it.
            if switch_tool {
                crate::tool_memory::select(&mut app, Tool::Move);
                commit(&mut app);
            } else {
                super::end_find_match(&mut app);
            }
            assert!(app.ui.text_edit.is_none(), "{mode}: the session ends");
            assert!(app.ui.status_error, "{mode}: the refusal is still shown after the session ends");
            assert_eq!(layers(&app), 1, "{mode}: the refused conversion keeps the typed layer");
            assert_eq!(text_layers(&app), 1, "{mode}: and it is still a type layer");
            assert!(selection(&app).is_none(), "{mode}: and selects nothing");
            assert_eq!(name_of(&app), "Hi", "{mode}: the retained layer follows its text, like any first commit");
            // The refused conversion makes no history state of its own; the delete and the
            // rename each do (the delete had already ended the typing session's coalesce group).
            assert_eq!(states(&app), states_before + 2, "{mode}: states after the refused commit: {:?}", states(&app));
        }
    }

    /// #28617: the Type tool's stored anti-aliasing method after these commits.
    mod indexed_commit_anti_alias_tests {
        include!("indexed_commit_anti_alias_tests.rs");
    }
}

#[cfg(test)]
#[path = "edit_caps_script_keys_tests.rs"]
mod edit_caps_script_keys_tests;

#[cfg(test)]
#[path = "edit_session_one_state_tests.rs"]
mod edit_session_one_state_tests;

#[cfg(test)]
#[path = "edit_toggle_one_state_tests.rs"]
mod edit_toggle_one_state_tests;

#[cfg(test)]
#[path = "thumbnail_edit_tool_restore_tests.rs"]
mod thumbnail_edit_tool_restore_tests;
