//! Edit › Toolbar…: the Customize Toolbar dialog (#14616), hosted on the framework's dialog host. It shows the stored
//! group layout (#14459) as two lists side by side, Toolbar and Extra Tools: each a scrolling well of framed groups
//! with a gap between them, a group's rows the tool's icon, name and current letter at the end. Extra Tools rows are
//! dimmed. Done, Cancel, Restore Defaults and Clear Tools stand in a column beside the lists. Restore Defaults puts the
//! default groups back and empties Extra Tools; Clear Tools moves every group, in order, to Extra Tools. Both only
//! change the dialog: Done (the default button, Enter) commits the two lists with `edit.toolbar`, Cancel (Escape, the
//! title bar's close button) leaves the toolbar as it was. No history state.
//!
//! The dialog's state is its `toolbar` and `extras` fields (lists of groups of tool names), so `ui.inspect` reads it,
//! `ui.dialog.set` changes it and `ui.dialog.confirm` is Done. Dragging rows and groups between the lists is #14618.

use std::borrow::Cow;
use std::collections::HashMap;

use craft::behavior::{DisplayOrder, ItemSource};
use craft::ui::contract::{Bind, Show as _, ShowCollection as _};
use craft::ui::dialog::{ButtonPlace, DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use craft::ui::display::Text;
use craft::ui::list::{List, ListRow, RowInk};
use craft::ui::patterns::form_dialogs::FormDialog;
use craft::ui::primitives::IconSpec;
use craft::ui::runtime::env::Label;
use craft::ui::sections::{DialogRole, FooterButton};
use photocraft_engine::prefs::{ToolbarCustomization, ToolbarLayout};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::state::Tool;
use crate::theme::Tokens;

/// The reference application's help text above the lists.
pub(super) const HELP: &str = "Drag and drop tools or their groupings in the toolbar list view. Move excess, unused, or low priority tools into the extra list. When enabled, extra tools will appear in their own slot at the bottom of the toolbar.";

/// The footer's extra buttons, by their pick index (Done is 0, Cancel 1).
const RESTORE_DEFAULTS: usize = 2;
const CLEAR_TOOLS: usize = 3;

/// A list's well, in points: the reference's lists are about 310 wide and show five groups' worth of rows.
const WELL: egui::Vec2 = egui::vec2(310.0, 470.0);
/// The room between the two lists, between a well's edge and its groups, and between two groups.
const GAP: f32 = 12.0;
const WELL_MARGIN: f32 = 8.0;
const GROUP_GAP: f32 = 10.0;
/// The room inside a group's frame around its rows.
const GROUP_MARGIN: f32 = 4.0;

fn label(text: &str) -> Label {
    Label::from(text.to_string())
}

/// What the dialog edits and Done commits: the Toolbar groups and the Extra Tools groups, as tool names.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Lists {
    pub(crate) toolbar: Vec<Vec<String>>,
    pub(crate) extras: Vec<Vec<String>>,
}

impl Lists {
    fn of(layout: ToolbarLayout) -> Self {
        Lists { toolbar: layout.toolbar, extras: layout.extras }
    }

    /// Restore Defaults: the default groups and no Extra Tools (a tool the defaults leave out stays in Extra Tools, as
    /// the layout itself places it).
    pub(super) fn restore_defaults(&mut self) {
        *self = Lists::of(ToolbarCustomization::default().layout());
    }

    /// Clear Tools: every Toolbar group moves, in order, to Extra Tools, ahead of the groups already there.
    pub(super) fn clear_tools(&mut self) {
        let mut extras = std::mem::take(&mut self.toolbar);
        extras.append(&mut self.extras);
        self.extras = extras;
    }
}

/// One group's tools as a list's rows, keyed by position.
struct Group(Vec<Tool>);

impl DisplayOrder<usize> for Group {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.0.len()).then_some(*key)
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        self.0.get(at).map(|tool| Cow::Borrowed(tl!(tool.label())))
    }
}

impl ItemSource<usize> for Group {}

/// One list: its title over a scrolling well of framed groups. Names that are no tool are left out, and a group left
/// with no tool shows no frame.
fn list(ui: &mut egui::Ui, title: &str, groups: &[Vec<String>], dimmed: bool, letters: &HashMap<Tool, String>) {
    let t = Tokens::get(ui.ctx());
    ui.vertical(|ui| {
        ui.set_width(WELL.x);
        Text::new(label(title)).show(ui);
        egui::Frame::new().fill(t.field).stroke(egui::Stroke::new(1.0, t.field_border)).inner_margin(WELL_MARGIN).show(ui, |ui| {
            let inner = WELL - egui::Vec2::splat(2.0 * WELL_MARGIN);
            egui::ScrollArea::vertical().id_salt(title).min_scrolled_height(inner.y).max_height(inner.y).auto_shrink([false, false]).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = GROUP_GAP;
                let groups = groups.iter().map(|g| Group(g.iter().filter_map(|name| Tool::from_name(name)).collect())).filter(|g| !g.0.is_empty());
                for (n, group) in groups.enumerate() {
                    egui::Frame::new()
                        .fill(t.card)
                        .stroke(egui::Stroke::new(1.0, t.card_border))
                        .corner_radius(t.radius_sm)
                        .inner_margin(GROUP_MARGIN)
                        .show(ui, |ui| group_rows(ui, title, n + 1, &group, dimmed, letters));
                }
            });
        });
    });
}

/// A group's rows: each the tool's icon, its name and its letter at the end.
fn group_rows(ui: &mut egui::Ui, title: &str, n: usize, group: &Group, dimmed: bool, letters: &HashMap<Tool, String>) {
    ui.set_width(ui.available_width());
    let rows = u16::try_from(group.0.len()).unwrap_or(u16::MAX);
    let n = n.to_string();
    let name = crate::i18n::fmt(tl!("{list}, group {n}"), &[("list", title), ("n", &n)]);
    List::<usize>::new(label(&name)).min_rows(rows).max_rows(rows).show_items(ui, group, &mut |key, _| {
        let Some(tool) = group.0.get(*key) else { return ListRow::spacer() };
        let mut row = ListRow::new(label(tl!(tool.label()))).icon(IconSpec::svg(crate::icons::tool_icon(*tool)));
        if let Some(letter) = letters.get(tool) {
            row = row.trailing(label(letter));
        }
        if dimmed { row.ink(RowInk::Dimmed) } else { row }
    });
}

/// The open Customize Toolbar dialog.
pub(crate) struct CustomizeToolbarDialog {
    lists: Lists,
    /// Each tool's current letter, as of the open.
    letters: HashMap<Tool, String>,
}

impl StackDialog for CustomizeToolbarDialog {
    type Result = Lists;

    fn id(&self) -> DialogId {
        dialog_id("photocraft.customizeToolbar")
    }

    fn show(&mut self, ui: &mut egui::Ui, _stack: &DialogStack) -> Option<DialogResult<Lists>> {
        let CustomizeToolbarDialog { lists, letters } = self;
        let shown = FormDialog::new(label(tl!("Customize Toolbar")), Bind::bound(&mut *lists))
            .ok_label(label(tl!("Done")))
            .button_place(ButtonPlace::Side)
            // Holding Alt keeps Cancel: Restore Defaults is the dialog's own reset.
            .alt_resets(false)
            .extra_buttons([
                FooterButton::new(label(tl!("Restore Defaults")), DialogRole::Other).stays_open(true),
                FooterButton::new(label(tl!("Clear Tools")), DialogRole::Other).stays_open(true),
            ])
            .show(ui, |ui, _form, lists| {
                ui.set_width(2.0 * WELL.x + GAP);
                Text::new(label(tl!(HELP))).show(ui);
                ui.add_space(GAP);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = GAP;
                    list(ui, tl!("Toolbar"), &lists.toolbar, false, letters);
                    list(ui, tl!("Extra Tools"), &lists.extras, true, letters);
                });
                // Done with an empty Toolbar list is allowed.
                true
            });
        match shown.picked {
            Some(RESTORE_DEFAULTS) => lists.restore_defaults(),
            Some(CLEAR_TOOLS) => lists.clear_tools(),
            _ => {}
        }
        match (shown.accepted, shown.closed) {
            (Some(accepted), _) => Some(DialogResult::Ok(accepted)),
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn confirm(&mut self, _ctx: &egui::Context) -> Option<Lists> {
        Some(self.lists.clone())
    }

    fn json_fields(&self) -> Option<Value> {
        Some(json!({"__command": "edit.toolbar", "toolbar": self.lists.toolbar, "extras": self.lists.extras}))
    }

    fn set_json_field(&mut self, ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        let list = match field {
            "toolbar" => &mut self.lists.toolbar,
            "extras" => &mut self.lists.extras,
            _ => return Err(format!("the Customize Toolbar dialog has no field `{field}`")),
        };
        // A value that isn't a list of groups of tool names is refused here, not stored as an empty list at Done.
        let groups: Vec<Vec<String>> =
            serde_json::from_value(value).map_err(|e| format!("field `{field}` takes a list of tool groups, each a list of tool names: {e}"))?;
        if let Some(unknown) = groups.iter().flatten().find(|name| Tool::from_name(name).is_none()) {
            return Err(format!("field `{field}`: `{unknown}` is not a tool"));
        }
        *list = groups;
        ctx.request_repaint();
        Ok(())
    }
}

/// Opens the dialog on the stored layout; the rail's Edit Toolbar button and `edit.toolbar` both come here.
pub(crate) fn open(app: &mut PhotocraftApp) -> DialogId {
    let lists = Lists::of(app.session.prefs().toolbar.layout());
    let letters = Tool::ALL
        .into_iter()
        .filter_map(|tool| {
            let id = crate::tool_shortcuts::id(tool);
            crate::shortcuts::effective_shortcut(app, &id, crate::tool_shortcuts::default(tool).as_deref()).map(|letter| (tool, letter))
        })
        .collect();
    app.framework.dialogs.open(CustomizeToolbarDialog { lists, letters })
}

/// The dialog's result pump (a `TAKERS` row): Done writes the two lists through `edit.toolbar`, which adds no history
/// state; Cancel, Escape and the close button change nothing.
pub(crate) fn take(app: &mut PhotocraftApp, _ctx: &egui::Context) {
    if let Some(DialogResult::Ok(lists)) = app.framework.dialogs.take::<CustomizeToolbarDialog>()
        && let Err(error) = app.run("edit.toolbar", json!({"toolbar": lists.toolbar, "extras": lists.extras}))
    {
        app.ui.status = error;
        app.ui.status_error = true;
    }
}

#[cfg(test)]
#[path = "../../customize_toolbar_dialog_tests.rs"]
mod customize_toolbar_dialog_tests;
