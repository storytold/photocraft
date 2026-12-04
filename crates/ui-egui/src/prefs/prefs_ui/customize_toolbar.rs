//! Edit › Toolbar…: the Customize Toolbar dialog (#14616), hosted on the framework's dialog host. It shows the stored
//! group layout (#14459) as two lists, Toolbar and Extra Tools, each a column of framed groups whose rows are the
//! tool's icon, name and current letter; Extra Tools rows are dimmed. Restore Defaults puts the default groups back and
//! empties Extra Tools; Clear Tools moves every group, in order, to Extra Tools. Both only change the dialog: Done (the
//! default button, Enter) commits the two lists with `edit.toolbar`, Cancel (Esc, the title bar's ×) leaves the toolbar
//! as it was.
//!
//! Save Preset… and Load Preset… (#14624) write and read `.tbr` toolbar presets through `edit.toolbar`'s `savePreset`
//! and `loadPreset`. A loaded preset fills both lists and the letters in the dialog only (`apply: false`); Done keeps it
//! with its letters and Show flags, Cancel drops it. A file that can't be read gives an alert and changes nothing.
//!
//! The dialog's state is its `toolbar` and `extras` fields (lists of groups of tool names), so `ui.inspect` reads it and
//! `ui.dialog.set` changes it. Dragging rows and groups between the lists is #14618. The rail's "…" button keeps the
//! Edit Toolbar drawer.

use std::collections::HashMap;
use std::sync::Arc;

use craft::ui::contract::{Bind, Show as _};
use craft::ui::dialog::{ButtonPlace, DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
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

/// The footer index of Restore Defaults: the extra buttons count from 2, after Done and Cancel.
const RESTORE_DEFAULTS: usize = 2;
/// The footer index of Clear Tools.
const CLEAR_TOOLS: usize = 3;
/// The footer index of Save Preset….
const SAVE_PRESET: usize = 4;
/// The footer index of Load Preset….
const LOAD_PRESET: usize = 5;
/// The name the Save Preset… dialog suggests.
const PRESET_NAME: &str = "Untitled.tbr";

fn label(text: &str) -> Label {
    Label::from(text.to_string())
}

/// The two lists the dialog edits, each a list of groups of tool names, and a preset Load Preset… read (base64), whose
/// letters and Show flags Done keeps too.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolLists {
    pub toolbar: Vec<Vec<String>>,
    pub extras: Vec<Vec<String>>,
    pub preset: Option<String>,
}

impl ToolLists {
    fn of(layout: ToolbarLayout) -> Self {
        ToolLists { toolbar: layout.toolbar, extras: layout.extras, preset: None }
    }

    /// The `edit.toolbar` params that make these lists (and a loaded preset) the toolbar's. The single-tool `hidden`
    /// list is cleared, so the lists say everything (a tool it held is already in Extra Tools here).
    fn params(&self) -> Value {
        let mut params = json!({"toolbar": self.toolbar, "extras": self.extras, "hidden": []});
        if let Some(data) = &self.preset {
            params["loadPreset"] = json!({ "data": data });
        }
        params
    }

    /// Restore Defaults: the default groups and no Extra Tools (a tool the defaults leave out stays in Extra Tools, as
    /// the layout itself places it). A loaded preset is dropped with its letters.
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

/// What a row shows besides its icon: the tool's translated name and its current letter.
type Rows = Arc<HashMap<Tool, (String, String)>>;

/// A preset button pressed, for the result pump to answer with a file dialog (the host shows the dialog without the
/// app).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PresetAsk {
    Save,
    Load,
}

/// The open Customize Toolbar dialog.
pub(crate) struct CustomizeToolbarDialog {
    lists: ToolLists,
    /// Each tool's name and letter, read from the app when the dialog opened (the host shows it without the app), or
    /// from a loaded preset.
    rows: Rows,
    /// The rows as the dialog opened, for Restore Defaults after a preset was loaded.
    opened_rows: Rows,
    ask: Option<PresetAsk>,
}

fn dialog_key() -> DialogId {
    dialog_id("photocraft.customizeToolbar")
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
fn list(ui: &mut egui::Ui, title: &str, groups: &[Vec<String>], rows: &Rows, dimmed: bool, salt: &str, height: f32) {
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
                            let Some((text, letter)) = rows.get(&tool) else { continue };
                            row(ui, tool, text, letter, dimmed);
                        }
                    });
                    ui.add_space(4.0);
                }
            });
        });
    });
}

/// A row: the tool's icon, its name, and its current letter at the end.
fn row(ui: &mut egui::Ui, tool: Tool, text: &str, letter: &str, dimmed: bool) {
    let t = Tokens::get(ui.ctx());
    let color = if dimmed { t.text_dim } else { t.text };
    ui.horizontal(|ui| {
        Icon::new(IconSpec::svg(crate::icons::tool_icon(tool))).show(ui);
        ui.label(RichText::new(text).color(color));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(letter).color(color));
        });
    });
}

impl StackDialog for CustomizeToolbarDialog {
    type Result = ToolLists;

    fn id(&self) -> DialogId {
        dialog_key()
    }

    fn show(&mut self, ui: &mut egui::Ui, _stack: &DialogStack) -> Option<DialogResult<ToolLists>> {
        let CustomizeToolbarDialog { lists, rows, opened_rows, ask } = self;
        let extras = [
            FooterButton::new(label(tl!("Restore Defaults")), DialogRole::Other).stays_open(true),
            FooterButton::new(label(tl!("Clear Tools")), DialogRole::Other).stays_open(true),
            FooterButton::new(label(tl!("Save Preset…")), DialogRole::Other).stays_open(true),
            FooterButton::new(label(tl!("Load Preset…")), DialogRole::Other).stays_open(true),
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
                ui.horizontal_top(|ui| {
                    ui.allocate_ui(egui::vec2(width, height + 40.0), |ui| list(ui, "Toolbar", &lists.toolbar, rows, false, "customize-toolbar-list", height));
                    ui.add_space(12.0);
                    ui.allocate_ui(egui::vec2(width, height + 40.0), |ui| {
                        list(ui, "Extra Tools", &lists.extras, rows, true, "customize-toolbar-extras", height)
                    });
                });
                true
            });
        match shown.picked {
            Some(RESTORE_DEFAULTS) => {
                lists.restore_defaults();
                *rows = opened_rows.clone();
                ui.ctx().request_repaint();
            }
            Some(CLEAR_TOOLS) => {
                lists.clear_tools();
                ui.ctx().request_repaint();
            }
            Some(SAVE_PRESET) => *ask = Some(PresetAsk::Save),
            Some(LOAD_PRESET) => *ask = Some(PresetAsk::Load),
            _ => {}
        }
        match (shown.accepted, shown.closed) {
            (Some(accepted), _) => Some(DialogResult::Ok(accepted)),
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn confirm(&mut self, _ctx: &egui::Context) -> Option<ToolLists> {
        Some(self.lists.clone())
    }

    fn json_fields(&self) -> Option<Value> {
        Some(json!({"__command": "edit.toolbar", "toolbar": self.lists.toolbar, "extras": self.lists.extras}))
    }

    fn set_json_field(&mut self, ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        match field {
            "toolbar" => self.lists.toolbar = parse_groups(field, value)?,
            "extras" => self.lists.extras = parse_groups(field, value)?,
            _ => return Err(format!("the Customize Toolbar dialog has no field `{field}`")),
        }
        ctx.request_repaint();
        Ok(())
    }
}

/// Opens the dialog on the stored layout. It needs no document.
pub(super) fn open(app: &mut PhotocraftApp) -> DialogId {
    let lists = ToolLists::of(app.session.prefs().toolbar.layout());
    let rows: HashMap<_, _> = Tool::ALL
        .into_iter()
        .map(|tool| {
            // The reference lists the bare names ("Rectangular Marquee"), without " Tool".
            let text = tl!(tool.label()).trim_end_matches(" Tool").to_string();
            let letter = crate::tool_shortcuts::shortcut(app, tool).unwrap_or_default();
            (tool, (text, letter))
        })
        .collect();
    let rows = Arc::new(rows);
    app.framework.dialogs.open(CustomizeToolbarDialog { lists, rows: rows.clone(), opened_rows: rows, ask: None })
}

/// The dialog's result pump (a `TAKERS` row): a preset button asks for its file, and Done makes the two lists (and a
/// loaded preset's letters and Show flags) the toolbar's. No history state.
pub(crate) fn take(app: &mut PhotocraftApp, _ctx: &egui::Context) {
    let ask = app.framework.dialogs.get_mut_by_id::<CustomizeToolbarDialog>(dialog_key()).and_then(|dialog| dialog.ask.take());
    let asked = match ask {
        Some(PresetAsk::Save) => app.pick_save(PRESET_NAME, |app, path| save_preset(app, &path)),
        Some(PresetAsk::Load) => app.pick_file_bytes_filtered(&["tbr"], |app, _name, bytes| load_preset(app, &bytes)),
        None => Ok(Value::Null),
    };
    if let Err(error) = asked
        && error != crate::file_dialog::CANCELLED
    {
        crate::dialogs::alerts::alert(app, error);
    }
    while let Some(result) = app.framework.dialogs.take::<CustomizeToolbarDialog>() {
        let DialogResult::Ok(lists) = result else { continue };
        if let Err(error) = app.run("edit.toolbar", lists.params()) {
            crate::notices::error(app, error);
        }
    }
}

/// Save Preset…: writes what the open dialog shows (its lists, and a loaded preset's letters and Show flags) to `path`
/// as a `.tbr`, keeping nothing (`apply: false`). The dialog stays open.
pub(super) fn save_preset(app: &mut PhotocraftApp, path: &str) -> Result<Value, String> {
    let dialog = app.framework.dialogs.get_by_id::<CustomizeToolbarDialog>(dialog_key()).ok_or("the Customize Toolbar dialog closed")?;
    let mut params = dialog.lists.params();
    params["apply"] = json!(false);
    params["savePreset"] = json!(true);
    let reply = app.run("edit.toolbar", params)?;
    let bytes = reply["preset"].as_str().and_then(photocraft_engine::paint::tile::b64_decode).ok_or("the toolbar command returned no preset")?;
    let write = app.services.write.as_mut().ok_or("no writer configured")?;
    write(path, &bytes)?;
    Ok(json!({ "path": path }))
}

/// Load Preset…: reads a `.tbr` into the open dialog (both lists and the letters its rows show), keeping nothing until
/// Done (`apply: false`). A file `edit.toolbar` refuses changes nothing in the dialog.
pub(super) fn load_preset(app: &mut PhotocraftApp, bytes: &[u8]) -> Result<Value, String> {
    let data = photocraft_engine::paint::tile::b64_encode(bytes);
    let reply = app.run("edit.toolbar", json!({"loadPreset": {"data": data}, "apply": false}))?;
    let groups = |key: &str| serde_json::from_value::<Vec<Vec<String>>>(reply[key].clone()).map_err(|e| e.to_string());
    let lists = ToolLists { toolbar: groups("toolbar")?, extras: groups("extras")?, preset: Some(data) };
    let dialog = app.framework.dialogs.get_mut_by_id::<CustomizeToolbarDialog>(dialog_key()).ok_or("the Customize Toolbar dialog closed")?;
    let mut rows = (*dialog.rows).clone();
    for (name, loaded) in reply["letters"].as_object().into_iter().flatten() {
        if let (Some(tool), Some(loaded)) = (Tool::from_name(name), loaded.as_str())
            && let Some((_, letter)) = rows.get_mut(&tool)
        {
            *letter = loaded.to_string();
        }
    }
    dialog.rows = Arc::new(rows);
    dialog.lists = lists;
    Ok(Value::Null)
}

#[cfg(test)]
#[path = "../../customize_toolbar_dialog_tests.rs"]
mod customize_toolbar_dialog_tests;

#[cfg(test)]
#[path = "../../customize_toolbar_presets_tests.rs"]
mod customize_toolbar_presets_tests;
