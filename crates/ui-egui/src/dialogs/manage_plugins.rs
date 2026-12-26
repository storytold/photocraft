//! Plugins › Manage Plugins… (#30806): the installed plug-ins by name, each removable with `plugin.remove`. A removal
//! takes effect at once, so the window has one button, Close, and nothing to cancel.
//!
//! The control channel reads the list and picks a plug-in through the `plugins` and `selected` fields.

use std::borrow::Cow;

use craft::behavior::{DisplayOrder, ItemSource, Selection};
use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, Pad, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing, clicked};
use craft::ui::dialog::{Dialog, DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use craft::ui::display::Text;
use craft::ui::layout_components::{Row, Stack};
use craft::ui::list::{List, ListRow};
use craft::ui::runtime::env::Label;
use craft::ui::sections::{DialogRole, FooterButton};
use craft::ui::style::SurfaceKind;
use serde_json::{Value, json};

use crate::PhotocraftApp;

/// The list shows this many rows, then scrolls.
const LIST_ROWS: u16 = 8;

/// One installed plug-in as the window lists it.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
struct Entry {
    id: String,
    /// Its name, with the id after it when another plug-in has the same name.
    name: String,
    /// The Additional Plug-ins Folder keeps its file, which PhotoCraft reads again at the next start.
    returns: bool,
}

/// The installed plug-ins by name.
fn entries(app: &PhotocraftApp) -> Vec<Entry> {
    let plugins = crate::plugin_ui::by_name();
    let entry = |plugin: &std::sync::Arc<photocraft_plugins::Plugin>| {
        let (id, name) = (plugin.id(), &plugin.manifest().name);
        let shared = plugins.iter().any(|other| other.id() != id && other.manifest().name == *name);
        Entry {
            id: id.to_owned(),
            name: if shared { format!("{name} ({id})") } else { name.clone() },
            returns: photocraft_engine::plugin_cmds::returns_after_removal(&app.session, id),
        }
    };
    plugins.iter().map(entry).collect()
}

/// The entries as the list's item source, keyed by the plug-in id.
struct Entries<'a>(&'a [Entry]);

impl DisplayOrder<String> for Entries<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> String {
        self.0.get(at).map(|entry| entry.id.clone()).unwrap_or_default()
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        self.0.get(at).map(|entry| Cow::Borrowed(entry.name.as_str()))
    }
}

impl ItemSource<String> for Entries<'_> {}

/// The window.
pub(crate) struct ManagePlugins {
    entries: Vec<Entry>,
    selected: Selection<String>,
    /// The plug-in Remove was pressed for, until [`take`] runs the command.
    remove: Option<String>,
    open: bool,
}

impl ManagePlugins {
    fn picked(&self) -> Option<&Entry> {
        let id = self.selected.items.first()?;
        self.entries.iter().find(|entry| entry.id == *id)
    }
}

impl StackDialog for ManagePlugins {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id("photocraft.managePlugins")
    }

    fn show(&mut self, ui: &mut egui::Ui, _stack: &DialogStack) -> Option<DialogResult<()>> {
        let picked = self.picked().cloned();
        let ManagePlugins { entries, selected, remove, open } = self;
        let close = FooterButton::new(tl!("Close"), DialogRole::Accept);
        let shown = Dialog::new(tl!("Manage Plugins")).buttons([close]).opened(Bind::bound(open)).show(ui, |ui, _| {
            if entries.is_empty() {
                Text::new(tl!("No plug-ins are installed.")).show(ui);
                return;
            }
            Row::new().sizing(Sizing::FillWidth).show(ui, |ui, _| {
                List::new(tl!("Installed Plug-ins"))
                    .surface(SurfaceKind::Sunken)
                    .pad(Pad::Control)
                    .min_rows(LIST_ROWS)
                    .max_rows(LIST_ROWS)
                    .sizing(Sizing::FillWidth)
                    .select(SelectMode::Single)
                    .selection(Bind::bound(selected))
                    .show_items(ui, &Entries(entries), &mut |id, _| {
                        let name = entries.iter().find(|entry| entry.id == *id).map_or("", |entry| entry.name.as_str());
                        ListRow::new(Label::from(name.to_owned())).tooltip(id.clone())
                    });
                Stack::new().show(ui, |ui, _| {
                    if clicked(&Button::new(tl!("Remove")).enabled(picked.is_some()).show(ui)) {
                        *remove = picked.as_ref().map(|entry| entry.id.clone());
                    }
                });
            });
            if let Some(entry) = &picked {
                let note = if entry.returns {
                    tl!("The Additional Plug-ins Folder has this plug-in too. Its file there is kept, so it is back the next time PhotoCraft starts.")
                } else {
                    tl!("Remove deletes this plug-in's file from PhotoCraft's plug-in folder.")
                };
                Text::new(note).show(ui);
            }
        });
        shown.output.closed.map(|_| DialogResult::Ok(()))
    }

    fn confirm(&mut self, _ctx: &egui::Context) -> Option<()> {
        Some(())
    }

    fn json_fields(&self) -> Option<Value> {
        Some(json!({"plugins": self.entries, "selected": self.picked().map(|entry| &entry.id)}))
    }

    fn set_json_field(&mut self, ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        if field != "selected" {
            return Err(format!("the Manage Plugins window has no field `{field}` to set"));
        }
        self.selected = match &value {
            Value::Null => Selection::default(),
            Value::String(id) if self.entries.iter().any(|entry| entry.id == *id) => Selection::single(id.clone()),
            _ => return Err(format!("field `selected` takes the id of an installed plug-in, got {value}")),
        };
        ctx.request_repaint();
        Ok(())
    }
}

/// Opens the window with nothing selected; an open one stays as it is.
pub(crate) fn open(app: &mut PhotocraftApp) -> DialogId {
    let entries = entries(app);
    let window = ManagePlugins { entries, selected: Selection::default(), remove: None, open: true };
    app.framework.dialogs.open_unless_open(window).unwrap_or_else(|unopened| unopened.id())
}

/// The window's pump (a `TAKERS` row): removes the plug-in Remove was pressed for, and keeps the list on what is
/// installed, also when a script installs or removes one.
pub(crate) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let _ = app.framework.dialogs.take::<ManagePlugins>();
    let Some(window) = app.framework.dialogs.get_mut::<ManagePlugins>() else { return };
    if let Some(id) = window.remove.take() {
        let name = window.entries.iter().find(|entry| entry.id == id).map_or_else(|| id.clone(), |entry| entry.name.clone());
        match app.run("plugin.remove", json!({"id": id})) {
            Ok(_) => {
                app.ui.status = crate::i18n::fmt(tl!("Removed the plug-in {name}"), &[("name", &name)]);
                app.ui.status_error = false;
            }
            // The window covers the status bar, so a file that could not be deleted is said over it.
            Err(error) => {
                super::alerts::alert(app, error);
            }
        }
    }
    let now = entries(app);
    if let Some(window) = app.framework.dialogs.get_mut::<ManagePlugins>()
        && window.entries != now
    {
        window.entries = now;
        if window.picked().is_none() {
            window.selected = Selection::default();
        }
        ctx.request_repaint();
    }
}
