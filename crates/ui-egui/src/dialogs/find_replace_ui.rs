//! Modeless Edit › Find and Replace Text. The engine owns matching and replacements.

use craft::behavior::DocKey;
use craft::ui::contract::{Bind, EditResponse, Props as _, Show as _};
use craft::ui::runtime::focus::{self, FocusTarget};
use craft::ui::text::TextField;
use photocraft_doc::{DocId, LayerContent, LayerId};
use photocraft_engine::edit_menu_cmds::{BlockedTextLayer, FindCursor, FindReplaceWarning, find_replace_warning};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{PhotocraftApp, theme::Tokens};

pub(crate) const COMMAND: &str = "edit.findAndReplaceText";
pub(crate) const CONTROL_ID: &str = "findAndReplaceText";
const TITLE: &str = "Find And Replace Text";
const SIZE: egui::Vec2 = egui::vec2(446.0, 230.0);
/// The text fields' document keys, the targets of the focus requests the window makes.
const FIND_FIELD: DocKey = DocKey::new("photocraft.find-replace.find");
const REPLACE_FIELD: DocKey = DocKey::new("photocraft.find-replace.replace");

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Fields {
    find: String,
    replace: String,
    all_layers: bool,
    forward: bool,
    case_sensitive: bool,
    #[serde(rename = "wholeWord")]
    whole_word: bool,
    ignore_accents: bool,
}

impl Default for Fields {
    fn default() -> Self {
        Self { find: String::new(), replace: String::new(), all_layers: true, forward: true, case_sensitive: false, whole_word: false, ignore_accents: false }
    }
}

impl Fields {
    fn same_search(&self, other: &Self) -> bool {
        self.find == other.find
            && self.all_layers == other.all_layers
            && self.forward == other.forward
            && self.case_sensitive == other.case_sensitive
            && self.whole_word == other.whole_word
            && self.ignore_accents == other.ignore_accents
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Done,
    Find,
    Change,
    ChangeAll,
    ChangeFind,
}

impl Action {
    fn command(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Find => "find",
            Self::Change => "change",
            Self::ChangeAll => "changeAll",
            Self::ChangeFind => "changeFind",
        }
    }

    fn needs_match(self) -> bool {
        matches!(self, Self::Change | Self::ChangeFind)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum FocusField {
    Find,
    Replace,
}

#[derive(Clone, Debug, PartialEq)]
struct CanvasMatch {
    revision: u64,
    session: String,
    anchor: usize,
    caret: usize,
    /// The match is selected inside the user's own type edit (#14670), which the window must not end.
    in_edit: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Skips {
    layers: Vec<LayerId>,
    kinds: SkippedKinds,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct SkippedKinds {
    hidden: bool,
    locked: bool,
}

impl SkippedKinds {
    fn skip_kind(&mut self, reason: BlockedTextLayer) {
        match reason {
            BlockedTextLayer::Hidden => self.hidden = true,
            BlockedTextLayer::Locked => self.locked = true,
        }
    }
}

impl Skips {
    fn contains(&self, id: LayerId, reason: BlockedTextLayer) -> bool {
        self.layers.contains(&id)
            || match reason {
                BlockedTextLayer::Hidden => self.kinds.hidden,
                BlockedTextLayer::Locked => self.kinds.locked,
            }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WarningChoice {
    Skip,
    Cancel,
    SkipAll,
}

#[derive(Clone, Debug, PartialEq)]
struct PendingSearch {
    action: Action,
    warning: FindReplaceWarning,
    skips: Skips,
    revision: u64,
    dont_show_again: bool,
    from_control: bool,
}

fn warning_pref(reason: BlockedTextLayer) -> &'static str {
    match reason {
        BlockedTextLayer::Hidden => "findReplaceHidden",
        BlockedTextLayer::Locked => "findReplaceLocked",
    }
}

fn warning_message(warning: &FindReplaceWarning) -> String {
    let message = match warning.reason {
        BlockedTextLayer::Hidden => tl!("The text layer “{name}” is hidden and cannot be searched.  Skip hidden layer and continue searching?"),
        BlockedTextLayer::Locked => tl!("The text layer “{name}” is locked and cannot be searched.  Skip locked layer and continue searching?"),
    };
    crate::i18n::fmt(message, &[("name", &warning.name)])
}

#[derive(Clone, Debug, PartialEq)]
struct Open {
    doc: DocId,
    layer: Option<LayerId>,
    selected: Vec<LayerId>,
    anchor: Option<LayerId>,
    cursor: Option<FindCursor>,
    start: Option<LayerId>,
    round_skips: SkippedKinds,
    canvas_match: Option<CanvasMatch>,
    focus: Option<FocusField>,
    pending: Option<PendingSearch>,
    /// The `coalesce` key of this opening: every replacement of the session is one history state.
    history_key: String,
    /// Find What or Change To had the keyboard focus in the last pass.
    field_focused: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct FindReplaceUi {
    fields: Fields,
    open: Option<Open>,
    /// Openings so far, for each session's history key.
    sessions: u64,
}

pub(crate) fn open(app: &mut PhotocraftApp) -> Result<Value, String> {
    sync(app);
    if !app.session.is_enabled(COMMAND) {
        return Err(tl!("Find and Replace Text is not available right now").into());
    }
    if let Some(window) = app.ui.find_replace.open.as_mut() {
        window.focus = Some(FocusField::Find);
    } else {
        let st = app.session.active().ok_or("no document open")?;
        app.ui.find_replace.sessions += 1;
        app.ui.find_replace.open = Some(Open {
            doc: st.doc.id,
            layer: st.active_layer,
            selected: st.selected_layers.clone(),
            anchor: st.layer_anchor,
            cursor: None,
            start: None,
            round_skips: SkippedKinds::default(),
            canvas_match: None,
            focus: Some(FocusField::Find),
            pending: None,
            history_key: format!("findReplace:{}", app.ui.find_replace.sessions),
            field_focused: false,
        });
    }
    Ok(json!({"dialog": CONTROL_ID}))
}

fn owns_edit(app: &PhotocraftApp, window: &Open) -> bool {
    window.canvas_match.as_ref().zip(app.ui.text_edit.as_ref()).is_some_and(|(m, edit)| m.session == edit.session && !m.in_edit)
}

/// Text-edit mode (#14670): a type layer of the window's document is being edited, and not by the window showing a
/// match. The search then covers that layer alone, starts at its caret and joins its session. A Type Mask session
/// is not measured and keeps today's search.
fn type_edit(app: &PhotocraftApp, window: &Open) -> Option<crate::state::TextEdit> {
    let edit = app.ui.text_edit.as_ref().filter(|edit| !edit.mask && !owns_edit(app, window))?;
    let active = app.session.active().filter(|st| st.doc.id == window.doc)?;
    edit.document.is_none_or(|doc| doc == active.doc.id.0).then(|| edit.clone())
}

fn has_match(app: &PhotocraftApp, window: &Open) -> bool {
    owns_edit(app, window)
        && window.canvas_match.as_ref().zip(app.ui.text_edit.as_ref()).is_some_and(|(m, edit)| {
            m.anchor == edit.anchor
                && m.caret == edit.caret
                && app.session.active().is_some_and(|st| st.doc.id == window.doc && st.revision == m.revision && st.active_layer == Some(LayerId(edit.layer)))
        })
}

pub(crate) fn close(app: &mut PhotocraftApp) -> Result<Value, String> {
    let window = app.ui.find_replace.open.take().ok_or("Find and Replace Text is closed")?;
    if owns_edit(app, &window) {
        crate::type_tool::end_find_match(app);
    }
    let current = app.session.active_index();
    if let Some(home) = app.session.documents().iter().position(|st| st.doc.id == window.doc) {
        app.session.set_active(home);
        if app.session.active().is_some_and(|st| (st.active_layer, &st.selected_layers, st.layer_anchor) != (window.layer, &window.selected, window.anchor)) {
            let _ = app.session.restore_layer_selection(window.layer, &window.selected, window.anchor);
        }
        if let Some(current) = current.filter(|&index| index != home) {
            app.session.set_active(current);
        }
    }
    Ok(Value::Null)
}

fn sync(app: &mut PhotocraftApp) {
    if app.ui.find_replace.open.as_ref().is_some_and(|window| app.session.active().is_none_or(|st| st.doc.id != window.doc)) {
        let _ = close(app);
    }
}

fn update_fields(app: &mut PhotocraftApp, fields: Fields) {
    if !app.ui.find_replace.fields.same_search(&fields)
        && let Some(mut window) = app.ui.find_replace.open.take()
    {
        if owns_edit(app, &window) {
            crate::type_tool::end_find_match(app);
        }
        window.cursor = None;
        window.start = None;
        window.round_skips = SkippedKinds::default();
        window.canvas_match = None;
        app.ui.find_replace.open = Some(window);
    }
    if fields != app.ui.find_replace.fields
        && let Some(window) = app.ui.find_replace.open.as_mut()
    {
        window.pending = None;
    }
    app.ui.find_replace.fields = fields;
}

fn apply(app: &mut PhotocraftApp, action: Action, mut skips: Skips, from_control: bool) -> Result<Value, String> {
    if action == Action::Done {
        return close(app);
    }
    sync(app);
    let window = app.ui.find_replace.open.as_ref().ok_or("Find and Replace Text is closed")?;
    if window.pending.is_some() {
        return Err(tl!("Answer the layer warning to continue").into());
    }
    let fields = &app.ui.find_replace.fields;
    if fields.find.is_empty() {
        return Err(tl!("Enter text to find").into());
    }
    if action.needs_match() && !has_match(app, window) {
        return Err(tl!("Find a match before changing it").into());
    }
    let mut params = serde_json::to_value(fields).map_err(|err| err.to_string())?;
    params["action"] = json!(action.command());
    params["coalesce"] = json!(window.history_key);
    let editing = type_edit(app, window);
    if let Some(edit) = &editing {
        params["allLayers"] = json!(false);
        params["layer"] = json!(edit.layer);
        params["caret"] = json!(edit.caret);
        params["anchor"] = json!(edit.anchor);
        params["coalesce"] = json!(edit.session);
    } else if !fields.all_layers {
        params["layer"] = json!(window.layer.ok_or("no layer was selected when Find and Replace Text opened")?.0);
    }
    if from_control && let Some(authorize) = app.services.automation_command.as_ref() {
        authorize(COMMAND, &params)?;
    }
    let cursor = window.cursor.clone();
    if action == Action::Find {
        skips.kinds.hidden |= window.round_skips.hidden;
        skips.kinds.locked |= window.round_skips.locked;
    }
    if matches!(action, Action::Find | Action::ChangeAll) {
        let warning = find_replace_warning(&app.session, &params, cursor.as_ref(), window.start, |id, reason| {
            skips.contains(id, reason) || super::alerts::dismissed(app, warning_pref(reason))
        })
        .map_err(|err| err.to_string())?;
        if let Some(warning) = warning {
            let revision = app.session.active().ok_or("no document open")?.revision;
            let reply = json!({"warning": warning_message(&warning)});
            let window = app.ui.find_replace.open.as_mut().ok_or("Find and Replace Text is closed")?;
            let from_control = from_control || app.automation_input;
            window.pending = Some(PendingSearch { action, warning, skips, revision, dont_show_again: false, from_control });
            return Ok(reply);
        }
    }
    // The dialog has its own search position. A document edit can invalidate an outside match.
    // Finding a match advances the view's revision when it selects a layer, while
    // a text edit replaces the document snapshot.
    let before = app.session.active().map(|st| st.doc.clone());
    let outside_cursor = std::mem::replace(&mut app.session.edit_state.find_cursor, cursor);
    let outside_start = std::mem::replace(&mut app.session.edit_state.find_start, window.start);
    let result = app.run(COMMAND, params);
    let unchanged = before.as_ref().zip(app.session.active()).is_some_and(|(before, after)| std::sync::Arc::ptr_eq(before, &after.doc));
    let restore = if unchanged { outside_cursor } else { None };
    let cursor = std::mem::replace(&mut app.session.edit_state.find_cursor, restore);
    let start = std::mem::replace(&mut app.session.edit_state.find_start, if unchanged { outside_start } else { None });
    let reply = result?;
    let mut window = app.ui.find_replace.open.take().ok_or("Find and Replace Text is closed")?;
    if owns_edit(app, &window) {
        crate::type_tool::end_find_match(app);
    }
    window.cursor = cursor;
    window.start = start;
    if window.cursor.is_none() {
        window.round_skips = SkippedKinds::default();
    } else if action == Action::Find {
        window.round_skips = skips.kinds;
    }
    window.canvas_match = match &editing {
        Some(edit) => show_in_edit(app, edit, &reply),
        None => show_match(app, &reply["found"]),
    };
    if window.canvas_match.is_some() {
        window.focus = Some(FocusField::Replace);
    }
    app.ui.find_replace.open = Some(window);
    Ok(reply)
}

fn answer(app: &mut PhotocraftApp, choice: WarningChoice, from_control: bool) -> Result<Value, String> {
    sync(app);
    let window = app.ui.find_replace.open.as_mut().ok_or("Find and Replace Text is closed")?;
    let mut pending = window.pending.take().ok_or("there is no layer warning")?;
    if choice == WarningChoice::Cancel {
        return cancel_session(app);
    }
    let from_control = from_control || pending.from_control;
    if app.session.active().is_none_or(|st| st.revision != pending.revision) {
        return apply(app, pending.action, Skips::default(), from_control);
    }
    match choice {
        WarningChoice::Skip => pending.skips.layers.push(pending.warning.layer),
        WarningChoice::SkipAll => pending.skips.kinds.skip_kind(pending.warning.reason),
        WarningChoice::Cancel => {}
    }
    if pending.dont_show_again {
        pending.skips.kinds.skip_kind(pending.warning.reason);
    }
    let result = apply(app, pending.action, pending.skips, from_control)?;
    if pending.dont_show_again {
        super::alerts::remember_skip(app, warning_pref(pending.warning.reason));
    }
    Ok(result)
}

/// Cancel on a layer warning closes the window and takes back every replacement of the session (#18263): its one
/// history state goes, as if the window had never changed anything. Done and Escape keep the changes.
fn cancel_session(app: &mut PhotocraftApp) -> Result<Value, String> {
    let window = app.ui.find_replace.open.as_ref().ok_or("Find and Replace Text is closed")?;
    let (doc, key) = (window.doc, window.history_key.clone());
    if owns_edit(app, window) {
        crate::type_tool::end_find_match(app);
    }
    // The session's state is still the last one only while no other edit, undo or redo came after it.
    if app.session.active().is_some_and(|st| st.doc.id == doc && st.coalesce.as_deref() == Some(key.as_str())) {
        app.session.rollback();
    }
    close(app)?;
    Ok(json!({"cancelled": true}))
}

pub(crate) fn warning_open(app: &PhotocraftApp) -> bool {
    app.ui.find_replace.open.as_ref().is_some_and(|window| window.pending.is_some())
}

fn show_match(app: &mut PhotocraftApp, found: &Value) -> Option<CanvasMatch> {
    let layer = LayerId(found.get("layer")?.as_u64()?);
    let start = usize::try_from(found.get("start")?.as_u64()?).ok()?;
    let end = usize::try_from(found.get("end")?.as_u64()?).ok()?;
    let (session, anchor, caret) = crate::type_tool::select_find_match(app, layer, start..end)?;
    Some(CanvasMatch { session, anchor, caret, revision: app.session.active()?.revision, in_edit: false })
}

/// [`show_match`] in text-edit mode (#14670): the match becomes the selection of the user's own edit, which stays
/// open. With no match the selection stays where it was, inside the text the replacements left.
fn show_in_edit(app: &mut PhotocraftApp, edit: &crate::state::TextEdit, reply: &Value) -> Option<CanvasMatch> {
    let st = app.session.active()?;
    let LayerContent::Text(text) = &st.doc.layer(LayerId(edit.layer))?.content else { return None };
    let chars = |bytes: &Value| Some(text.text.get(..usize::try_from(bytes.as_u64()?).ok()?)?.chars().count());
    let len = text.text.chars().count();
    let (revision, found) = (st.revision, reply.get("found").filter(|found| !found.is_null()));
    let selection = match found {
        Some(found) => Some((chars(&found["start"])?, chars(&found["end"])?)),
        // Change: the caret goes after the replacement.
        None => reply.get("changed").and_then(|changed| chars(&changed["end"])).map(|end| (end, end)),
    };
    let current = app.ui.text_edit.as_mut().filter(|current| current.session == edit.session)?;
    let (anchor, caret) = selection.unwrap_or((current.anchor.min(len), current.caret.min(len)));
    (current.anchor, current.caret) = (anchor, caret);
    app.ui.type_insertion_style = None;
    found.map(|_| CanvasMatch { session: edit.session.clone(), anchor, caret, revision, in_edit: true })
}

/// Whether one of the window's text fields has the keyboard focus. The edit commands (Undo, Cut, Paste, ...) are
/// then that field's: one the field cannot take never reaches the document (#18268).
pub(crate) fn field_focused(app: &PhotocraftApp) -> bool {
    app.ui.find_replace.open.as_ref().is_some_and(|window| window.field_focused)
}

pub(crate) fn inspect(app: &PhotocraftApp) -> Option<Value> {
    let window = app.ui.find_replace.open.as_ref()?;
    let warning = window
        .pending
        .as_ref()
        .map(|pending| json!({"layer": pending.warning.layer.0, "message": warning_message(&pending.warning), "dontShowAgain": pending.dont_show_again}));
    Some(json!({
        "id": CONTROL_ID,
        "kind": CONTROL_ID,
        "title": TITLE,
        "fields": app.ui.find_replace.fields,
        "hasMatch": has_match(app, window),
        "warning": warning,
        "typeEditMode": type_edit(app, window).is_some(),
    }))
}

pub(crate) fn set_field(app: &mut PhotocraftApp, key: &str, value: Value) -> Result<Value, String> {
    sync(app);
    if key == "dontShowAgain" {
        let pending = app.ui.find_replace.open.as_mut().and_then(|window| window.pending.as_mut()).ok_or("there is no layer warning")?;
        pending.dont_show_again = value.as_bool().ok_or("`dontShowAgain` must be a boolean")?;
        return Ok(Value::Null);
    }
    let window = inspect(app).ok_or("Find and Replace Text is closed")?;
    if key == "allLayers" && window["typeEditMode"] == true {
        return Err(tl!("Search All Layers is not available while editing type").into());
    }
    let mut fields = window["fields"].clone();
    let previous = fields.get_mut(key).ok_or_else(|| format!("unknown field `{key}`"))?;
    *previous = value;
    update_fields(app, serde_json::from_value(fields).map_err(|err| err.to_string())?);
    Ok(Value::Null)
}

pub(crate) fn command(app: &mut PhotocraftApp, action: &str) -> Result<Value, String> {
    let action = match action {
        "done" => Action::Done,
        "skip" => return answer(app, WarningChoice::Skip, true),
        "skipAll" => return answer(app, WarningChoice::SkipAll, true),
        "cancelSearch" => return answer(app, WarningChoice::Cancel, true),
        "find" => Action::Find,
        "change" => Action::Change,
        "changeAll" => Action::ChangeAll,
        "changeFind" => Action::ChangeFind,
        _ => return Err(format!("unknown Find and Replace Text action `{action}`")),
    };
    apply(app, action, Skips::default(), true)
}

/// A labelled text field with the edit menu on right-click (#18268). `focus` moves the focus to it with its whole
/// text selected, so typing replaces it. Enter submits; Escape keeps the text and goes on to close the window.
fn field(ui: &mut egui::Ui, label: &'static str, key: DocKey, buffer: &mut String, focus: bool) -> EditResponse<String> {
    ui.label(label);
    let focus = focus && !ui.is_sizing_pass();
    let shown = TextField::new(label, Bind::bound(buffer)).doc_key(key).keeps_on_escape().submits().select_all(focus).show(ui);
    if focus {
        let _ = focus::request(ui.ctx(), FocusTarget::Doc(key));
    }
    shown
}

pub(crate) fn escape(app: &mut PhotocraftApp, ctx: &egui::Context) -> bool {
    if app.ui.find_replace.open.is_some()
        && app.discard.is_none()
        && app.framework.dialogs.stack().top().is_none()
        && !crate::prefs_ui::shortcuts_open(app)
        && !egui::Popup::is_any_open(ctx)
        && crate::window_keys::take_escape(ctx)
    {
        if warning_open(app) {
            let _ = answer(app, WarningChoice::Cancel, false);
        } else {
            let _ = close(app);
        }
        return true;
    }
    false
}

pub(super) fn show(app: &mut PhotocraftApp, ctx: &egui::Context) -> Option<egui::Rect> {
    sync(app);
    let window = app.ui.find_replace.open.as_ref()?;
    let warning_was_open = window.pending.is_some();
    let can_change = has_match(app, window);
    let editing = type_edit(app, window).is_some();
    let focus = window.focus;
    let mut fields = app.ui.find_replace.fields.clone();
    let mut action = None;
    let mut focused = false;
    let mut field_focused = false;
    let t = Tokens::get(ctx);
    let window = egui::Window::new(tl!(TITLE))
        .id(egui::Id::unique(CONTROL_ID))
        .order(egui::Order::Foreground)
        .collapsible(false)
        .resizable(false)
        .default_pos(ctx.content_rect().center() - SIZE / 2.0)
        .frame(egui::Frame::window(&ctx.global_style()).fill(t.card).inner_margin(egui::Margin::same(14)));
    let response = window.show(ctx, |ui| {
        let width = (ctx.content_rect().width() - 40.0).clamp(260.0, SIZE.x - 28.0);
        ui.set_min_width(width);
        ui.horizontal_top(|ui| {
            let buttons = [tl!("Done"), tl!("Find Next"), tl!("Change"), tl!("Change All"), tl!("Change/Find")];
            let button_width = buttons.iter().map(|label| label.chars().count() as f32 * 8.0 + 16.0).fold(96.0, f32::max);
            ui.vertical(|ui| {
                ui.set_width((width - button_width - 22.0).max(155.0));
                let find = field(ui, tl!("Find What:"), FIND_FIELD, &mut fields.find, matches!(focus, Some(FocusField::Find)));
                let replace = field(ui, tl!("Change To:"), REPLACE_FIELD, &mut fields.replace, matches!(focus, Some(FocusField::Replace)));
                focused = !ui.is_sizing_pass();
                field_focused = [&find, &replace].iter().any(|f| focus::has(ui.ctx(), f.response.id));
                // A field keeps its text on Escape and takes that Escape; it closes the window too.
                let escaped = find.escaped || replace.escaped;
                if find.submitted && !fields.find.is_empty() {
                    action = Some(Action::Find);
                } else if replace.submitted || escaped {
                    action = Some(Action::Done);
                }
                ui.add_space(8.0);
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        if editing {
                            // Text-edit mode searches the edited layer alone: greyed and unticked (#14670).
                            ui.add_enabled(false, egui::Checkbox::new(&mut false, tl!("Search All Layers")));
                        } else {
                            ui.checkbox(&mut fields.all_layers, tl!("Search All Layers"));
                        }
                        ui.checkbox(&mut fields.forward, tl!("Forward"));
                    });
                    ui.vertical(|ui| {
                        ui.checkbox(&mut fields.case_sensitive, tl!("Case Sensitive"));
                        ui.checkbox(&mut fields.whole_word, tl!("Whole Word Only"));
                        ui.checkbox(&mut fields.ignore_accents, tl!("Ignore Accents"));
                    });
                });
            });
            ui.add_space(12.0);
            ui.vertical(|ui| {
                if ui.add_sized([button_width, 24.0], egui::Button::new(buttons[0])).clicked() {
                    action = Some(Action::Done);
                }
                ui.add_space(8.0);
                for (button, label) in [Action::Find, Action::Change, Action::ChangeAll, Action::ChangeFind].into_iter().zip(buttons.into_iter().skip(1)) {
                    let enabled = !fields.find.is_empty() && (!button.needs_match() || (can_change && app.ui.find_replace.fields.same_search(&fields)));
                    if ui.add_enabled_ui(enabled, |ui| ui.add_sized([button_width, 24.0], egui::Button::new(label))).inner.clicked() {
                        action = Some(button);
                    }
                }
            });
        });
    });
    if let Some(window) = app.ui.find_replace.open.as_mut() {
        if focused {
            window.focus = None;
        }
        window.field_focused = field_focused;
    }
    update_fields(app, fields);
    if let Some(action) = action
        && let Err(error) = apply(app, action, Skips::default(), false)
    {
        app.ui.status = error;
        app.ui.status_error = true;
    }
    show_warning(app, ctx, warning_was_open).or_else(|| response.map(|r| r.response.rect))
}

fn show_warning(app: &mut PhotocraftApp, ctx: &egui::Context, accepts_submit: bool) -> Option<egui::Rect> {
    let pending = app.ui.find_replace.open.as_mut()?.pending.as_mut()?;
    let message = warning_message(&pending.warning);
    let id = egui::Id::unique((CONTROL_ID, "layer-warning"));
    let t = Tokens::get(ctx);
    let mut choice = None;
    let frame = egui::Frame::popup(&ctx.global_style()).fill(t.card).inner_margin(egui::Margin::same(14));
    let warning = egui::Modal::new(id).frame(frame).show(ctx, |ui| {
        ui.set_width((ctx.content_rect().width() - 40.0).clamp(260.0, 388.0));
        ui.horizontal_top(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(26.0, 26.0), egui::Sense::hover());
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "⚠", egui::FontId::proportional(20.0), t.warning);
            ui.add(egui::Label::new(message).wrap());
        });
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui.add_sized([82.0, 24.0], egui::Button::new(tl!("Skip"))).clicked() {
                choice = Some(WarningChoice::Skip);
            }
            if ui.add_sized([82.0, 24.0], egui::Button::new(tl!("Cancel"))).clicked() {
                choice = Some(WarningChoice::Cancel);
            }
            if ui.add_sized([82.0, 24.0], egui::Button::new(tl!("Skip All"))).clicked() {
                choice = Some(WarningChoice::SkipAll);
            }
        });
        ui.add_space(8.0);
        ui.checkbox(&mut pending.dont_show_again, tl!("Don't show again"));
    });
    if accepts_submit && choice.is_none() && warning.is_top_modal && !warning.any_popup_open {
        use craft::ui::runtime::keys::{Intent, with_window_intents};
        let rtl = crate::i18n::current().dir() == crate::i18n::Dir::Rtl;
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)) || with_window_intents(ctx, rtl, |intents| intents.take(Intent::Submit)) {
            choice = Some(WarningChoice::Skip);
        }
    }
    if let Some(choice) = choice
        && let Err(error) = answer(app, choice, false)
    {
        app.ui.status = error;
        app.ui.status_error = true;
    }
    Some(warning.response.rect)
}

#[cfg(test)]
#[path = "find_replace_dialog_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "find_replace_cancel_session_tests.rs"]
mod cancel_session_tests;

#[cfg(test)]
#[path = "find_replace_edit_mode_tests.rs"]
mod edit_mode_tests;
