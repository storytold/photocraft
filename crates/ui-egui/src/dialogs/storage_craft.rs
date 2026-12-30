//! File › Storage Craft…: opens files stored in Storage Craft, sends each save back as a new version, and settles
//! saves that met someone else's newer version (docs/storage-craft.md).
//!
//! A file opens as a linked copy on this computer, so every format, autosave and saving offline work as for any other
//! file. After a person's save the background worker ([`photocraft_storage::Worker`]) uploads it. Only presses in this
//! window and a person's saves change anything in Storage Craft: input that automation gives does nothing here.
//!
//! The control channel reads the window through the `connected`, `files` and `status` fields.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use craft::behavior::{DisplayOrder, ItemSource, Selection};
use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, Pad, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing, clicked};
use craft::ui::dialog::{Dialog, DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use craft::ui::display::Text;
use craft::ui::layout_components::{Row, Stack};
use craft::ui::list::{List, ListRow};
use craft::ui::runtime::access::{Politeness, announce};
use craft::ui::runtime::env::Label;
use craft::ui::sections::{DialogRole, FooterButton};
use craft::ui::style::SurfaceKind;
use craft::ui::text::TextField;
use photocraft_storage::{Error, Event, Intent, Link, RemoteFile, Request, Resolution, Saved, Snapshot, Worker};
use serde_json::{Value, json};

use crate::PhotocraftApp;

pub(crate) const COMMAND: &str = "file.storageCraft";
/// The list shows this many rows, then scrolls.
const LIST_ROWS: u16 = 8;

/// The app's connection: the worker, and what its last answers said.
pub(crate) struct StorageCraft {
    worker: Worker,
    files: Vec<RemoteFile>,
    status: String,
}

/// A press in the window, run by [`take`].
#[derive(Clone, Debug, PartialEq)]
enum Ask {
    Connect,
    ChooseFiles,
    Cancel,
    Disconnect,
    Search,
    Open(String),
    Add,
    Refresh(PathBuf),
    Resolve(PathBuf, Resolution),
}

/// The document in front, as the window needs it.
#[derive(Clone, Default)]
struct Front {
    name: String,
    path: Option<PathBuf>,
    dirty: bool,
}

/// The window.
pub(crate) struct StorageWindow {
    snapshot: Snapshot,
    files: Vec<RemoteFile>,
    selected: Selection<String>,
    query: String,
    status: String,
    front: Option<Front>,
    asked: Option<Ask>,
    open: bool,
}

/// The files as the list's item source, keyed by their ID.
struct Files<'a>(&'a [RemoteFile]);

impl DisplayOrder<String> for Files<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> String {
        self.0.get(at).map(|file| file.id.clone()).unwrap_or_default()
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        self.0.get(at).map(|file| Cow::Borrowed(file.name.as_str()))
    }
}

impl ItemSource<String> for Files<'_> {}

impl StorageWindow {
    /// The linked copy the window acts on: the document in front, else one whose save needs a decision.
    fn link(&self) -> Option<&Link> {
        let links = &self.snapshot.links;
        let front = self.front.as_ref().and_then(|front| front.path.as_ref());
        links
            .iter()
            .find(|link| Some(&link.path) == front)
            .or_else(|| links.iter().find(|link| link.conflict.is_some() && Some(&link.craft_id) == self.snapshot.craft_id.as_ref()))
    }

    fn connect_rows(&mut self, ui: &mut egui::Ui) {
        if self.snapshot.connecting {
            Text::new(tl!("Finish connecting in your browser.")).show(ui);
            if clicked(&Button::new(tl!("Cancel Connection")).show(ui)) {
                self.asked = Some(Ask::Cancel);
            }
            return;
        }
        Text::new(tl!("Connect with your Craft ID to open files from Storage Craft and keep every save as a version.")).show(ui);
        if clicked(&Button::new(tl!("Connect")).enabled(!self.snapshot.busy).show(ui)) {
            self.asked = Some(Ask::Connect);
        }
    }

    fn account_row(&mut self, ui: &mut egui::Ui) {
        let idle = !self.snapshot.busy;
        Row::new().show(ui, |ui, _| {
            Text::new(tl!("Connected to Storage Craft.")).show(ui);
            if clicked(&Button::new(tl!("Disconnect")).enabled(idle).show(ui)) {
                self.asked = Some(Ask::Disconnect);
            }
            // A server without versions cannot protect a file that two apps share.
            if self.snapshot.versioning && clicked(&Button::new(tl!("Choose Files from Other Apps…")).enabled(idle).show(ui)) {
                self.asked = Some(Ask::ChooseFiles);
            }
        });
    }

    fn file_rows(&mut self, ui: &mut egui::Ui) {
        let idle = !self.snapshot.busy;
        Row::new().show(ui, |ui, _| {
            let shown = TextField::search(tl!("Find Files"), Bind::bound(&mut self.query)).width_chars(32).submits().show(ui);
            if clicked(&Button::new(tl!("Find")).enabled(idle).show(ui)) || (idle && shown.submitted) {
                self.asked = Some(Ask::Search);
            }
        });
        Row::new().sizing(Sizing::FillWidth).show(ui, |ui, _| {
            let files = &self.files;
            List::new(tl!("Storage Craft Files"))
                .surface(SurfaceKind::Sunken)
                .pad(Pad::Control)
                .min_rows(LIST_ROWS)
                .max_rows(LIST_ROWS)
                .sizing(Sizing::FillWidth)
                .select(SelectMode::Single)
                .selection(Bind::bound(&mut self.selected))
                .show_items(ui, &Files(files), &mut |id, _| {
                    let file = files.iter().find(|file| file.id == *id);
                    let row = ListRow::new(Label::from(file.map_or("", |file| file.name.as_str()).to_owned()));
                    match file {
                        Some(file) if !file.can_edit => row.description(tl!("View only")),
                        Some(file) if file.granted => row.description(tl!("From another app")),
                        _ => row,
                    }
                });
            Stack::new().show(ui, |ui, _| {
                let picked = self.selected.items.first().filter(|id| self.files.iter().any(|file| file.id == **id)).cloned();
                if clicked(&Button::new(tl!("Open")).enabled(idle && picked.is_some()).show(ui)) {
                    self.asked = picked.map(Ask::Open);
                }
            });
        });
    }

    /// The document in front: add it, or what its linked copy waits for.
    fn document_rows(&mut self, ui: &mut egui::Ui) {
        let idle = !self.snapshot.busy;
        let Some(link) = self.link().cloned() else {
            let Some(front) = &self.front else { return };
            let ready = front.path.is_some() && !front.dirty;
            let line = if ready {
                crate::i18n::fmt(tl!("“{name}” is only on this computer."), &[("name", &front.name)])
            } else {
                crate::i18n::fmt(tl!("Save “{name}” before you add it to Storage Craft."), &[("name", &front.name)])
            };
            Text::new(line).show(ui);
            if clicked(&Button::new(tl!("Add to Storage Craft")).enabled(idle && ready).show(ui)) {
                self.asked = Some(Ask::Add);
            }
            return;
        };
        let name = [("name", link.name.as_str())];
        if link.conflict.is_some() {
            Text::new(crate::i18n::fmt(
                tl!("Someone else changed “{name}” while you were editing it. Both versions are in Storage Craft. Which one should be current?"),
                &name,
            ))
            .show(ui);
            Row::new().show(ui, |ui, _| {
                for (label, action) in
                    [(tl!("Use Mine"), Resolution::UseMine), (tl!("Use Theirs"), Resolution::UseTheirs), (tl!("Keep Both"), Resolution::KeepBoth)]
                {
                    if clicked(&Button::new(label).enabled(idle).show(ui)) {
                        self.asked = Some(Ask::Resolve(link.path.clone(), action));
                    }
                }
            });
            return;
        }
        let line =
            if link.waiting { tl!("“{name}” has a save that is not in Storage Craft yet.") } else { tl!("“{name}” is linked to Storage Craft.") };
        Text::new(crate::i18n::fmt(line, &name)).show(ui);
        if clicked(&Button::new(tl!("Get Latest Version")).enabled(idle && !link.waiting).show(ui)) {
            self.asked = Some(Ask::Refresh(link.path));
        }
    }
}

impl StackDialog for StorageWindow {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id("photocraft.storageCraft")
    }

    fn show(&mut self, ui: &mut egui::Ui, _stack: &DialogStack) -> Option<DialogResult<()>> {
        let mut open = self.open;
        let close = FooterButton::new(tl!("Close"), DialogRole::Accept);
        let shown = Dialog::new(tl!("Storage Craft")).buttons([close]).opened(Bind::bound(&mut open)).close_on_enter(false).show(ui, |ui, _| {
            match self.snapshot.craft_id {
                None => self.connect_rows(ui),
                Some(_) => {
                    self.account_row(ui);
                    self.file_rows(ui);
                    self.document_rows(ui);
                }
            }
            if self.snapshot.busy && !self.snapshot.connecting {
                Text::new(tl!("Working…")).show(ui);
            } else if !self.status.is_empty() {
                Text::new(self.status.clone()).show(ui);
            }
        });
        self.open = open;
        shown.output.closed.map(|_| DialogResult::Ok(()))
    }

    fn confirm(&mut self, _ctx: &egui::Context) -> Option<()> {
        Some(())
    }

    fn json_fields(&self) -> Option<Value> {
        let files: Vec<&str> = self.files.iter().map(|file| file.name.as_str()).collect();
        Some(json!({"connected": self.snapshot.craft_id.is_some(), "files": files, "status": self.status}))
    }
}

/// Opens the window; an open one stays as it is.
pub(crate) fn open(app: &mut PhotocraftApp) -> Result<DialogId, String> {
    let storage = connection(app)?;
    let window = StorageWindow {
        snapshot: storage.worker.snapshot(),
        files: storage.files.clone(),
        selected: Selection::default(),
        query: String::new(),
        status: String::new(),
        front: front(app),
        asked: None,
        open: true,
    };
    Ok(app.framework.dialogs.open_unless_open(window).unwrap_or_else(|unopened| unopened.id()))
}

/// The worker, started on first use.
fn connection(app: &mut PhotocraftApp) -> Result<&mut StorageCraft, String> {
    if app.storage_craft.is_none() {
        let options = app.services.storage_craft.clone().ok_or_else(|| tl!("Storage Craft is not available here.").to_owned())?;
        let ctx = app.ctx().clone();
        let worker = Worker::start(options, move || ctx.request_repaint()).map_err(|error| explain(&error))?;
        app.storage_craft = Some(StorageCraft { worker, files: Vec::new(), status: String::new() });
    }
    app.storage_craft.as_mut().ok_or_else(|| tl!("Storage Craft is not available here.").to_owned())
}

fn front(app: &PhotocraftApp) -> Option<Front> {
    let st = app.session.active()?;
    Some(Front { name: st.doc.name.clone(), path: st.file_to_save().map(PathBuf::from).filter(|path| path.is_absolute()), dirty: st.is_dirty() })
}

/// A person saved `path`: if it is a linked copy, the worker uploads it.
pub(crate) fn saved(app: &mut PhotocraftApp, path: &str) {
    let linked = app.services.storage_craft.as_ref().is_some_and(|options| app.storage_craft.is_some() || options.folder.join("links.json").exists());
    if linked && let Ok(storage) = connection(app) {
        storage.worker.send(Request::Saved { path: path.into(), autosave: false });
    }
}

/// Each frame: acts on what the worker finished.
pub(crate) fn tick(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some(storage) = app.storage_craft.as_ref() else { return };
    let events: Vec<Event> = storage.worker.events().collect();
    for event in events {
        match event {
            Event::Browse(url) => {
                crate::links::open(app, ctx, &url);
                // The address carries a one-time challenge, so the status bar does not show it.
                app.ui.status = tl!("Finish connecting in your browser.").to_owned();
            }
            Event::Connected => {
                say(app, ctx, tl!("Connected to Storage Craft.").to_owned(), false);
                if let Some(storage) = app.storage_craft.as_mut() {
                    storage.status.clear();
                }
            }
            Event::Files(files) => {
                if files.is_empty() {
                    say(app, ctx, tl!("No files were found.").to_owned(), false);
                }
                if let Some(storage) = app.storage_craft.as_mut() {
                    storage.files = files;
                }
            }
            Event::Opened(opened) => {
                if opened.newer {
                    let line = tl!("Storage Craft has a newer version. This copy has changes that were not sent, so it was left as it is.");
                    notice(app, ctx, &opened.path, line);
                }
                if opened.replaced {
                    reload(app, ctx, &opened.path);
                }
                match app.open_path(&opened.path.to_string_lossy()) {
                    Ok(_) => {
                        app.framework.dialogs.cancel::<StorageWindow>(ctx);
                    }
                    Err(error) => say(app, ctx, error, true),
                }
            }
            Event::Saved { path, saved } => match saved {
                Saved::Unchanged => {}
                Saved::Current => say(app, ctx, named(tl!("Saved {name} to Storage Craft"), &path), false),
                // The window asks the question itself.
                Saved::Conflict if app.framework.dialogs.is_open::<StorageWindow>() => say(app, ctx, String::new(), false),
                Saved::Conflict => {
                    let line = tl!("Your save is in Storage Craft as a separate version. Choose File › Storage Craft… to decide which one is current.");
                    notice(app, ctx, &path, line);
                }
            },
            Event::Refreshed(done) => {
                if done.replaced {
                    reload(app, ctx, &done.path);
                } else {
                    say(app, ctx, tl!("This is the latest version.").to_owned(), false);
                }
            }
            Event::Resolved(done) => {
                say(app, ctx, tl!("Your choice was saved.").to_owned(), false);
                if done.replaced {
                    reload(app, ctx, &done.path);
                }
            }
            Event::SidecarSaved { .. } => {}
            Event::Failed { path: Some(path), error } => notice(app, ctx, &path, &explain(&error)),
            Event::Failed { path: None, error } => say(app, ctx, explain(&error), true),
        }
    }
}

/// The window's pump (a `TAKERS` row): runs the press it recorded, then shows the state after it.
pub(crate) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let _ = app.framework.dialogs.take::<StorageWindow>();
    let asked = app.framework.dialogs.get_mut::<StorageWindow>().and_then(|window| window.asked.take());
    if let Some(asked) = asked {
        if app.automation_input {
            say(app, ctx, tl!("Only a person can use the buttons in this window.").to_owned(), true);
        } else {
            run(app, ctx, asked);
        }
    }
    let (Some(storage), front) = (app.storage_craft.as_ref(), front(app)) else { return };
    if let Some(window) = app.framework.dialogs.get_mut::<StorageWindow>() {
        window.snapshot = storage.worker.snapshot();
        window.files.clone_from(&storage.files);
        window.status.clone_from(&storage.status);
        window.front = front;
    }
}

fn run(app: &mut PhotocraftApp, ctx: &egui::Context, asked: Ask) {
    // A newer version must not go under edits that are only in the open document.
    let path = match &asked {
        Ask::Refresh(path) | Ask::Resolve(path, Resolution::UseTheirs) => Some(path.clone()),
        Ask::Open(id) => {
            app.storage_craft.as_ref().and_then(|storage| storage.worker.snapshot().links.into_iter().find(|link| link.file == *id)).map(|link| link.path)
        }
        _ => None,
    };
    if let Some(path) = path
        && document_at(app, &path).is_some_and(|(_, dirty)| dirty)
    {
        say(app, ctx, named(tl!("Save or revert your changes to {name} first."), &path), true);
        return;
    }
    let query = app.framework.dialogs.get_mut::<StorageWindow>().map(|window| window.query.clone()).unwrap_or_default();
    let front = front(app);
    let Some(storage) = app.storage_craft.as_mut() else { return };
    storage.status.clear();
    let request = match asked {
        Ask::Cancel => {
            storage.worker.cancel_connect();
            return;
        }
        Ask::Connect => Request::Connect(Intent::Workspace),
        Ask::ChooseFiles => Request::Connect(Intent::ChooseFiles),
        Ask::Disconnect => {
            storage.files.clear();
            Request::Disconnect
        }
        Ask::Search => Request::Files { query },
        Ask::Open(id) => {
            let Some(file) = storage.files.iter().find(|file| file.id == id).cloned() else { return };
            Request::Open { file, sidecar: false }
        }
        Ask::Add => {
            let Some(path) = front.and_then(|front| front.path) else { return };
            Request::SaveNew { name: file_name(&path), path }
        }
        Ask::Refresh(path) => Request::Refresh { path },
        Ask::Resolve(path, action) => Request::Resolve { path, action },
    };
    storage.worker.send(request);
}

fn document_at(app: &PhotocraftApp, path: &Path) -> Option<(photocraft_doc::DocId, bool)> {
    app.session.documents().iter().find(|st| st.path.as_deref().map(Path::new) == Some(path)).map(|st| (st.doc.id, st.is_dirty()))
}

/// Shows a linked copy's new contents in its open document, as one undoable step. A document edited meanwhile keeps its
/// edits, and File › Save asks before it writes over the new contents.
fn reload(app: &mut PhotocraftApp, ctx: &egui::Context, path: &Path) {
    let Some((doc, dirty)) = document_at(app, path) else { return };
    if dirty {
        notice(app, ctx, path, tl!("A newer version was downloaded, but this document has unsaved changes. Use File › Revert to see it."));
        return;
    }
    let text = path.to_string_lossy();
    match app.with_document(doc, |app| app.session.execute("file.revert", json!({})).map_err(|error| error.to_string())) {
        Ok(_) => {
            if let Some(st) = app.session.document_mut(doc) {
                st.history.set_current_label("Update From File");
            }
            app.remember_stamp(doc, &text);
            app.sync_views();
            say(app, ctx, named(tl!("{name} now shows the latest version from Storage Craft"), path), false);
        }
        Err(error) => say(app, ctx, error, true),
    }
}

/// Says `line` in the window and the status bar.
fn say(app: &mut PhotocraftApp, ctx: &egui::Context, line: String, failed: bool) {
    if !line.is_empty() {
        announce(ctx, line.clone(), if failed { Politeness::Assertive } else { Politeness::Polite });
    }
    if let Some(storage) = app.storage_craft.as_mut() {
        storage.status.clone_from(&line);
    }
    app.ui.status = line;
    app.ui.status_error = failed;
}

/// Says something about one file that must not be missed, also while the window is closed.
fn notice(app: &mut PhotocraftApp, ctx: &egui::Context, path: &Path, line: &str) {
    say(app, ctx, line.to_owned(), true);
    if !app.framework.dialogs.is_open::<StorageWindow>() {
        let title = named(tl!("Storage Craft: {name}"), path);
        crate::notices::post(app, title, vec![line.to_owned()], craft::theme::variant::Tone::Warn, None);
    }
}

fn named(template: &str, path: &Path) -> String {
    crate::i18n::fmt(template, &[("name", &file_name(path))])
}

fn file_name(path: &Path) -> String {
    crate::file_open::display_name(&path.to_string_lossy())
}

/// The reason in the interface language. Storage Craft words its own refusals.
fn explain(error: &Error) -> String {
    let line = match error {
        Error::SignIn => tl!("Connect to Storage Craft to continue. Your save is on this computer."),
        Error::Cancelled => tl!("The connection was cancelled."),
        Error::OtherAccount => tl!("This file was opened with a different Craft ID."),
        Error::NotLinked => tl!("This file is not linked to Storage Craft."),
        Error::WouldOverwrite => tl!("Someone else changed this file in Storage Craft. Your changes are saved on this computer and were not uploaded."),
        Error::UnsavedChanges => tl!("This file has changes that are not in Storage Craft yet."),
        Error::Offline(_) => tl!("Storage Craft could not be reached. Your save is on this computer."),
        Error::Refused { message, .. } => message,
        Error::Disk(why) => return crate::i18n::fmt(tl!("The local file could not be used: {error}"), &[("error", why)]),
        Error::Protocol(why) => return crate::i18n::fmt(tl!("Storage Craft sent an unexpected response: {error}"), &[("error", why)]),
    };
    line.to_owned()
}

#[cfg(test)]
mod tests;
