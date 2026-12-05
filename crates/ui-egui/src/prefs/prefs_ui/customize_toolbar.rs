//! Edit › Toolbar…: the Customize Toolbar dialog (#14616), hosted on the framework's dialog host. It shows the stored
//! group layout (#14459) as two lists, Toolbar and Extra Tools, each a column of framed groups whose rows are the
//! tool's icon, name and current letter; Extra Tools rows are dimmed. Restore Defaults puts the default groups back and
//! empties Extra Tools; Clear Tools moves every group, in order, to Extra Tools. Both only change the dialog: Done (the
//! default button, Enter) commits the two lists with `edit.toolbar`, Cancel (Esc, the title bar's ×) leaves the toolbar
//! as it was.
//!
//! The dialog's state is its `toolbar` and `extras` fields (lists of groups of tool names), so `ui.inspect` reads it and
//! `ui.dialog.set` changes it. Dragging rows and groups between the lists is #14618. The rail's "…" button keeps the
//! Edit Toolbar drawer.
//!
//! A tool's letter is edited in place (#14623): its tooltip says so, and a double-click on it opens a one-character
//! field over it, shown in uppercase. Enter or Tab commits it; Escape (or another loss of focus) ends the edit without
//! committing. A character that is no letter, or a letter that a command other than a tool holds, is refused with an
//! alert titled "Customize Toolbar" and the old letter stays; a letter other tools hold is taken silently, and an empty
//! field takes the tool's letter away. Done stores the changed letters through `edit.keyboardShortcuts`, the writer the
//! Keyboard Shortcuts dialog uses; Cancel drops them. The `letters` field (tool name to letter, `""` for none) reads and
//! sets them over the control channel.

use std::collections::HashMap;
use std::sync::Arc;

use craft::keymap::{Chord, CommandKind};
use craft::ui::contract::{Bind, Show as _};
use craft::ui::dialog::{Alert, ButtonPlace, DialogId, DialogResult, DialogStack, HostedAlert, StackDialog, dialog_id};
use craft::ui::display::Icon;
use craft::ui::patterns::form_dialogs::FormDialog;
use craft::ui::primitives::IconSpec;
use craft::ui::runtime::env::Label;
use craft::ui::sections::{DialogRole, FooterButton};
use egui::RichText;
use photocraft_engine::prefs::{ToolbarCustomization, ToolbarLayout};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::state::Tool;
use crate::theme::Tokens;

/// The help text above the lists, in our own words (the clean-room rule: no copied wording).
pub(super) const HELP: &str = "Arrange the tools and their groups in the Toolbar list. Tools you rarely use can go to the Extra Tools list; they then share one slot at the end of the toolbar.";

/// The tooltip over a tool's letter.
pub(super) const LETTER_TIP: &str = "Click to change the keyboard shortcut";

/// The title of the alerts the letter editor shows.
const TITLE: &str = "Customize Toolbar";

/// The width of a row's letter, and of the field that edits it.
const LETTER_WIDTH: f32 = 22.0;

/// The footer index of Restore Defaults: the extra buttons count from 2, after Done and Cancel.
const RESTORE_DEFAULTS: usize = 2;
/// The footer index of Clear Tools.
const CLEAR_TOOLS: usize = 3;

fn label(text: &str) -> Label {
    Label::from(text.to_string())
}

/// The two lists the dialog edits, each a list of groups of tool names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolLists {
    pub toolbar: Vec<Vec<String>>,
    pub extras: Vec<Vec<String>>,
}

impl ToolLists {
    fn of(layout: ToolbarLayout) -> Self {
        ToolLists { toolbar: layout.toolbar, extras: layout.extras }
    }

    /// Restore Defaults: the default groups and no Extra Tools (a tool the defaults leave out stays in Extra Tools, as
    /// the layout itself places it).
    pub(super) fn restore_defaults(&mut self) {
        *self = ToolLists::of(ToolbarCustomization::default().layout());
    }

    /// Clear Tools: every Toolbar group moves, in order, to the front of Extra Tools.
    pub(super) fn clear_tools(&mut self) {
        let mut extras = std::mem::take(&mut self.toolbar);
        extras.append(&mut self.extras);
        self.extras = extras;
    }
}

/// What Done commits: the two lists, and the letters the dialog changed (`None`: the tool has no letter).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Customized {
    pub lists: ToolLists,
    pub letters: Vec<(Tool, Option<String>)>,
}

/// Each tool's translated name, read from the app when the dialog opened (the host shows it without the app).
type Rows = Arc<HashMap<Tool, String>>;

/// The open letter editor: its tool, the field's text, and whether the field takes the focus in the next pass.
struct Editor {
    tool: Tool,
    draft: String,
    focus: bool,
}

/// What the rows asked for in a pass: the tool whose letter a double-click asked to edit, and how the open editor ended
/// (`Some(true)`: committed with Enter or Tab, `Some(false)`: left without committing).
#[derive(Default)]
struct RowsOut {
    open: Option<Tool>,
    ended: Option<bool>,
}

/// What the rows read and edit: the names, the letters, the open editor and what they asked for.
struct RowsCx<'a> {
    rows: &'a Rows,
    letters: &'a HashMap<Tool, String>,
    editor: &'a mut Option<Editor>,
    out: &'a mut RowsOut,
}

/// The open Customize Toolbar dialog.
pub(crate) struct CustomizeToolbarDialog {
    lists: ToolLists,
    rows: Rows,
    /// Each tool's letter in the dialog: the current one as of the open, then the edits.
    letters: HashMap<Tool, String>,
    /// The letters as of the open, which Done compares with.
    opened: HashMap<Tool, String>,
    /// The plain letters that commands other than tools hold, with the command's name.
    taken: HashMap<char, String>,
    editor: Option<Editor>,
    /// A refused letter's message, which the result pump shows as an alert over the dialog.
    alert: Option<String>,
}

impl CustomizeToolbarDialog {
    /// Gives `tool` the letter `text`: an empty text takes its letter away, and a letter other tools hold is taken as it
    /// is. A character that is no letter A-Z, or a letter a command other than a tool holds, is refused with the
    /// alert's message, and the old letter stays.
    pub(super) fn set_letter(&mut self, tool: Tool, text: &str) -> Result<(), String> {
        let mut chars = text.chars();
        match (chars.next(), chars.next()) {
            (None, _) => {
                self.letters.remove(&tool);
                Ok(())
            }
            (Some(c), None) if c.is_ascii_alphabetic() => {
                let letter = c.to_ascii_uppercase();
                if let Some(command) = self.taken.get(&letter) {
                    return Err(in_use(letter, command));
                }
                self.letters.insert(tool, letter.to_string());
                Ok(())
            }
            _ => Err(crate::i18n::fmt(tl!("{char} is an invalid shortcut.  You can only use A-Z for tool shortcuts."), &[("char", text)])),
        }
    }

    /// The letters Done stores: the tools whose letter changed since the open.
    fn changed(&self) -> Vec<(Tool, Option<String>)> {
        Tool::ALL.into_iter().filter(|tool| self.letters.get(tool) != self.opened.get(tool)).map(|tool| (tool, self.letters.get(&tool).cloned())).collect()
    }

    /// What the rows asked for: the end of an edit commits it or drops it; a double-click opens the editor on a letter.
    fn handle(&mut self, out: RowsOut) {
        if let Some(commit) = out.ended
            && let Some(Editor { tool, draft, .. }) = self.editor.take()
            && commit
            && let Err(message) = self.set_letter(tool, &draft)
        {
            self.alert = Some(message);
        }
        if let Some(tool) = out.open {
            let draft = self.letters.get(&tool).cloned().unwrap_or_default();
            self.editor = Some(Editor { tool, draft, focus: true });
        }
    }

    fn customized(&self, lists: ToolLists) -> Customized {
        Customized { lists, letters: self.changed() }
    }
}

/// The alert for a letter that `command`, a command other than a tool, holds.
fn in_use(letter: char, command: &str) -> String {
    let letter = letter.to_string();
    crate::i18n::fmt(tl!("The shortcut '{letter}' is already in use by {command}."), &[("letter", letter.as_str()), ("command", tl!(command))])
}

/// The plain letters that commands other than tools hold, each with the first such command's name: the letters a tool
/// cannot take here. Read from the keymap the Keyboard Shortcuts dialog edits.
fn taken_letters(app: &PhotocraftApp) -> HashMap<char, String> {
    let keymap = super::shortcuts::draft_keymap(app);
    ('A'..='Z')
        .filter_map(|letter| {
            let chord = Chord::parse(&letter.to_string()).ok()?;
            let holder = keymap.holders(&chord).into_iter().find_map(|command| {
                let def = keymap.bindable(&command)?;
                (!matches!(def.kind, CommandKind::Tool { .. })).then(|| def.label.to_string())
            })?;
            Some((letter, holder))
        })
        .collect()
}

/// A list field set over the control channel: a list of groups of tool names; `null` is no groups. Anything else is an
/// error rather than an empty list stored as the layout (CodeRabbit on #14811).
fn parse_groups(field: &str, value: Value) -> Result<Vec<Vec<String>>, String> {
    if value.is_null() {
        return Ok(Vec::new());
    }
    serde_json::from_value(value).map_err(|e| format!("`{field}` must be a list of tool groups, each a list of tool names: {e}"))
}

/// One list: its title over a scrolling column of framed groups.
fn list(ui: &mut egui::Ui, title: &str, groups: &[Vec<String>], cx: &mut RowsCx<'_>, dimmed: bool, salt: &str, height: f32) {
    let t = Tokens::get(ui.ctx());
    ui.vertical(|ui| {
        ui.label(RichText::new(tl!(title)).color(t.text).strong());
        egui::Frame::new().stroke(egui::Stroke::new(1.0, t.field_border)).inner_margin(6.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical().id_salt(salt).max_height(height).auto_shrink([false, false]).show(ui, |ui| {
                for group in groups {
                    egui::Frame::new().stroke(egui::Stroke::new(1.0, t.card_border)).corner_radius(3.0).inner_margin(4.0).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        for name in group {
                            let Some(tool) = Tool::from_name(name) else { continue };
                            let Some(text) = cx.rows.get(&tool) else { continue };
                            row(ui, tool, text, cx, dimmed);
                        }
                    });
                    ui.add_space(4.0);
                }
            });
        });
    });
}

/// A row: the tool's icon, its name, and its current letter at the end, or the field that edits it.
fn row(ui: &mut egui::Ui, tool: Tool, text: &str, cx: &mut RowsCx<'_>, dimmed: bool) {
    let t = Tokens::get(ui.ctx());
    let color = if dimmed { t.text_dim } else { t.text };
    ui.horizontal(|ui| {
        Icon::new(IconSpec::svg(crate::icons::tool_icon(tool))).show(ui);
        ui.label(RichText::new(text).color(color));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| match cx.editor.as_mut() {
            Some(editor) if editor.tool == tool => letter_field(ui, text, editor, cx.out),
            _ => {
                let letter = cx.letters.get(&tool).map_or("", String::as_str);
                let size = egui::vec2(LETTER_WIDTH, ui.spacing().interact_size.y);
                let shown = ui.add_sized(size, egui::Label::new(RichText::new(letter).color(color)).sense(egui::Sense::click()));
                let name = format!("{}: {text}", tl!("Keyboard Shortcut"));
                shown.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{name} {letter}")));
                if shown.on_hover_text(tl!(LETTER_TIP)).double_clicked() {
                    cx.out.open = Some(tool);
                }
            }
        });
    });
}

/// The open letter editor: one character, shown in uppercase. Enter or Tab commits it; Escape or another loss of focus
/// ends it without committing.
fn letter_field(ui: &mut egui::Ui, text: &str, editor: &mut Editor, out: &mut RowsOut) {
    // Focus stays in the field on Tab, which commits it instead of moving on.
    let field = egui::TextEdit::singleline(&mut editor.draft).char_limit(1).desired_width(LETTER_WIDTH).align(egui::Align2::CENTER_TOP).lock_focus(true);
    let shown = ui.add(field);
    let name = format!("{}: {text}", tl!("Keyboard Shortcut"));
    shown.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name.clone()));
    if std::mem::take(&mut editor.focus) {
        shown.request_focus();
    }
    // ASCII only: a character whose Unicode uppercase is a letter (the long s) stays as typed, so the check refuses it.
    let upper = editor.draft.to_ascii_uppercase();
    if upper != editor.draft {
        editor.draft = upper;
    }
    if shown.has_focus() && ui.input(|input| input.key_pressed(egui::Key::Tab)) {
        shown.surrender_focus();
        out.ended = Some(true);
    } else if shown.lost_focus() {
        out.ended = Some(ui.input(|input| input.key_pressed(egui::Key::Enter)));
    }
}

impl StackDialog for CustomizeToolbarDialog {
    type Result = Customized;

    fn id(&self) -> DialogId {
        dialog_id("photocraft.customizeToolbar")
    }

    fn show(&mut self, ui: &mut egui::Ui, _stack: &DialogStack) -> Option<DialogResult<Customized>> {
        let mut out = RowsOut::default();
        let CustomizeToolbarDialog { lists, rows, letters, editor, .. } = self;
        let extras = [
            FooterButton::new(label(tl!("Restore Defaults")), DialogRole::Other).stays_open(true),
            FooterButton::new(label(tl!("Clear Tools")), DialogRole::Other).stays_open(true),
        ];
        // The lists take what the window has left after the title and help text (about 200 points), up to 440 and at
        // least 120, so the dialog fits a short window.
        let height = (ui.ctx().content_rect().height() - 200.0).clamp(120.0, 440.0);
        let shown = FormDialog::new(label(tl!("Customize Toolbar")), Bind::bound(&mut *lists))
            .ok_label(label(tl!("Done")))
            .button_place(ButtonPlace::Side)
            .alt_resets(false)
            .extra_buttons(extras)
            .show(ui, |ui, _form, lists| {
                let t = Tokens::get(ui.ctx());
                ui.set_width(640.0);
                ui.add(egui::Label::new(RichText::new(tl!(HELP)).color(t.text)).wrap());
                ui.add_space(8.0);
                let width = (ui.available_width() - 12.0) / 2.0;
                let mut cx = RowsCx { rows, letters, editor, out: &mut out };
                ui.horizontal_top(|ui| {
                    ui.allocate_ui(egui::vec2(width, height + 40.0), |ui| {
                        list(ui, "Toolbar", &lists.toolbar, &mut cx, false, "customize-toolbar-list", height)
                    });
                    ui.add_space(12.0);
                    ui.allocate_ui(egui::vec2(width, height + 40.0), |ui| {
                        list(ui, "Extra Tools", &lists.extras, &mut cx, true, "customize-toolbar-extras", height)
                    });
                });
                true
            });
        if out.open.is_some() || out.ended.is_some() {
            ui.ctx().request_repaint();
        }
        self.handle(out);
        match shown.picked {
            Some(RESTORE_DEFAULTS) => {
                self.lists.restore_defaults();
                ui.ctx().request_repaint();
            }
            Some(CLEAR_TOOLS) => {
                self.lists.clear_tools();
                ui.ctx().request_repaint();
            }
            _ => {}
        }
        match (shown.accepted, shown.closed) {
            (Some(accepted), _) => Some(DialogResult::Ok(self.customized(accepted))),
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn confirm(&mut self, _ctx: &egui::Context) -> Option<Customized> {
        Some(self.customized(self.lists.clone()))
    }

    fn json_fields(&self) -> Option<Value> {
        let letters: serde_json::Map<String, Value> =
            Tool::ALL.into_iter().map(|tool| (format!("{tool:?}"), json!(self.letters.get(&tool).map_or("", String::as_str)))).collect();
        Some(json!({"__command": "edit.toolbar", "toolbar": self.lists.toolbar, "extras": self.lists.extras, "letters": letters}))
    }

    fn set_json_field(&mut self, ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        match field {
            "toolbar" => self.lists.toolbar = parse_groups(field, value)?,
            "extras" => self.lists.extras = parse_groups(field, value)?,
            // Each tool's letter as the editor commits it; one refused letter changes none of them.
            "letters" => {
                let Value::Object(letters) = value else { return Err("`letters` maps tool names to a letter, or \"\" for none".to_string()) };
                let before = self.letters.clone();
                for (name, letter) in letters {
                    let result = match (Tool::from_name(&name), letter.as_str()) {
                        (None, _) => Err(format!("`letters`: `{name}` is not a tool")),
                        (Some(_), None) => Err(format!("`letters`: the letter of `{name}` is a string")),
                        (Some(tool), Some(letter)) => self.set_letter(tool, letter),
                    };
                    if let Err(error) = result {
                        self.letters = before;
                        return Err(error);
                    }
                }
            }
            _ => return Err(format!("the Customize Toolbar dialog has no field `{field}`")),
        }
        ctx.request_repaint();
        Ok(())
    }
}

/// Opens the dialog on the stored layout. It needs no document.
pub(super) fn open(app: &mut PhotocraftApp) -> DialogId {
    let lists = ToolLists::of(app.session.prefs().toolbar.layout());
    // The reference lists the bare names ("Rectangular Marquee"), without " Tool".
    let rows = Tool::ALL.into_iter().map(|tool| (tool, tl!(tool.label()).trim_end_matches(" Tool").to_string())).collect();
    let letters: HashMap<Tool, String> = Tool::ALL
        .into_iter()
        .filter_map(|tool| crate::tool_shortcuts::shortcut(app, tool).filter(|letter| !letter.is_empty()).map(|letter| (tool, letter)))
        .collect();
    let taken = taken_letters(app);
    let dialog = CustomizeToolbarDialog { lists, rows: Arc::new(rows), opened: letters.clone(), letters, taken, editor: None, alert: None };
    app.framework.dialogs.open(dialog)
}

/// The dialog's result pump (a `TAKERS` row). A refused letter's alert opens over the dialog. Done makes the two lists
/// the toolbar's layout; the single-tool `hidden` list is cleared, so the lists say everything (a tool it held is
/// already in Extra Tools here). The changed letters go through `edit.keyboardShortcuts`; a letter back at the tool's
/// default drops the override, so the tool keeps its group's Shift cycling. No history state.
pub(crate) fn take(app: &mut PhotocraftApp, _ctx: &egui::Context) {
    if let Some(dialog) = app.framework.dialogs.get_mut::<CustomizeToolbarDialog>()
        && let Some(message) = dialog.alert.take()
    {
        let parent = dialog.id();
        app.framework.dialogs.open_child(HostedAlert::new(Alert::new(tl!(TITLE), message)), parent);
    }
    while let Some(result) = app.framework.dialogs.take::<CustomizeToolbarDialog>() {
        let DialogResult::Ok(Customized { lists, letters }) = result else { continue };
        let mut done = app.run("edit.toolbar", json!({"toolbar": lists.toolbar, "extras": lists.extras, "hidden": []})).map(|_| ());
        if done.is_ok() && !letters.is_empty() {
            // A command other than a tool may have taken a letter while the dialog was open (a shortcut set over the
            // control channel): the letter is refused now, with the same alert as at the edit, and the write takes no
            // key away from another command (`removeConflicts: false`).
            let taken = taken_letters(app);
            let mut refused = None;
            let (mut reset, mut set) = (Vec::new(), serde_json::Map::new());
            for (tool, letter) in letters {
                if let Some((c, command)) = letter.as_deref().and_then(|l| l.chars().next()).and_then(|c| taken.get(&c).map(|command| (c, command))) {
                    refused.get_or_insert_with(|| in_use(c, command));
                    continue;
                }
                let id = crate::tool_shortcuts::id(tool);
                if letter == crate::tool_shortcuts::default(tool) {
                    reset.push(id);
                } else {
                    set.insert(id, json!(letter.unwrap_or_default()));
                }
            }
            done = app.run("edit.keyboardShortcuts", json!({"reset": reset, "set": set, "removeConflicts": false})).map(|_| ());
            if let Some(message) = refused {
                crate::dialogs::alerts::show(app, Alert::new(tl!(TITLE), message));
            }
        }
        if let Err(error) = done {
            crate::notices::error(app, error.to_string());
        }
    }
}

#[cfg(test)]
#[path = "../../customize_toolbar_dialog_tests.rs"]
mod customize_toolbar_dialog_tests;

#[cfg(test)]
#[path = "../../customize_toolbar_inline_shortcut_tests.rs"]
mod customize_toolbar_inline_shortcut_tests;
