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
use photocraft_storage::{AnswerPage, Error, Event, Intent, Link, RemoteFile, Request, Resolution, Saved, Snapshot, Worker, same_file};
use serde_json::{Value, json};

use crate::PhotocraftApp;

pub(crate) const COMMAND: &str = "file.storageCraft";
/// The list shows this many rows, then scrolls.
const LIST_ROWS: u16 = 8;

/// The app's connection: the worker, and what its last answers said.
pub(crate) struct StorageCraft {
    worker: Worker,
    files: Vec<RemoteFile>,
    /// Storage Craft has more files than `files`.
    more: bool,
    status: String,
    /// Downloads that wait until the person finishes an edit, so that no document changes under it.
    held: Vec<Event>,
    /// Copies whose newest contents their open document does not show yet.
    unshown: Vec<PathBuf>,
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
    Send(PathBuf),
    SaveSeparately(PathBuf),
    Unlink(PathBuf),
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
    more: bool,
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
    /// The linked copy in front. One whose first upload did not finish still has to be added.
    fn link(&self) -> Option<&Link> {
        let front = self.front.as_ref()?.path.as_ref()?;
        self.snapshot.links.iter().find(|link| same_file(&link.path, front) && !link.file.is_empty())
    }

    /// Another copy whose save needs a decision, once the document in front needs none.
    fn other_conflict(&self) -> Option<&Link> {
        let asks = |link: &&Link| link.conflict.is_some() && Some(&link.craft_id) == self.snapshot.craft_id.as_ref();
        if self.link().as_ref().is_some_and(asks) { None } else { self.snapshot.links.iter().find(asks) }
    }

    fn connect_rows(&mut self, ui: &mut egui::Ui) {
        if self.snapshot.connecting {
            Text::new(tl!("Finish connecting in your browser.")).show(ui);
            if clicked(&Button::new(tl!("Cancel Connection")).show(ui)) {
                self.asked = Some(Ask::Cancel);
            }
            return;
        }
        Text::new(tl!("Connect with your Craft ID to open files from Storage Craft and keep your saves as versions.")).show(ui);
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
        if self.more {
            Text::new(tl!("Storage Craft has more files. Search by name to find them.")).show(ui);
        }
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
        if Some(&link.craft_id) != self.snapshot.craft_id.as_ref() {
            Text::new(crate::i18n::fmt(tl!("“{name}” is linked with a different Craft ID. Unlink it to add it with this one."), &name)).show(ui);
            self.unlink_button(ui, link.path);
            return;
        }
        if link.conflict.is_some() {
            self.question(ui, &link);
            return;
        }
        let line = if link.waiting {
            tl!("“{name}” has a save that is not in Storage Craft yet.")
        } else if link.can_edit {
            tl!("“{name}” is linked to Storage Craft.")
        } else {
            tl!("You can only view “{name}” in Storage Craft. Your saves stay on this computer.")
        };
        Text::new(crate::i18n::fmt(line, &name)).show(ui);
        Row::new().show(ui, |ui, _| {
            if link.waiting {
                if clicked(&Button::new(tl!("Send Now")).enabled(idle).show(ui)) {
                    self.asked = Some(Ask::Send(link.path.clone()));
                }
                // Without versions the server cannot keep this save beside a newer one.
                if !self.snapshot.versioning && clicked(&Button::new(tl!("Add as a Separate File")).enabled(idle).show(ui)) {
                    self.asked = Some(Ask::SaveSeparately(link.path.clone()));
                }
            } else if clicked(&Button::new(tl!("Get Latest Version")).enabled(idle).show(ui)) {
                self.asked = Some(Ask::Refresh(link.path.clone()));
            }
            self.unlink_button(ui, link.path.clone());
        });
    }

    fn unlink_button(&mut self, ui: &mut egui::Ui, path: PathBuf) {
        if clicked(&Button::new(tl!("Unlink")).enabled(!self.snapshot.busy).show(ui)) {
            self.asked = Some(Ask::Unlink(path));
        }
    }

    /// Which version of a conflicting save is current.
    fn question(&mut self, ui: &mut egui::Ui, link: &Link) {
        let idle = !self.snapshot.busy;
        let name = [("name", link.name.as_str())];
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
            // Choosing more files connects again, and that can be cancelled too.
            if self.snapshot.craft_id.is_none() || self.snapshot.connecting {
                self.connect_rows(ui);
            } else {
                self.account_row(ui);
                self.file_rows(ui);
                self.document_rows(ui);
                if let Some(link) = self.other_conflict().cloned() {
                    self.question(ui, &link);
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
    let shown = app.framework.dialogs.is_open::<StorageWindow>();
    let storage = connection(app)?;
    if !shown {
        storage.status.clear();
    }
    let window = StorageWindow {
        snapshot: storage.worker.snapshot(),
        files: storage.files.clone(),
        more: storage.more,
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
        let mut options = app.services.storage_craft.clone().ok_or_else(|| tl!("Storage Craft is not available here.").to_owned())?;
        options.page = AnswerPage {
            received: tl!("Storage Craft has your answer. Return to PhotoCraft to finish.").to_owned(),
            refused: tl!("The connection was not made. You can close this page.").to_owned(),
            unknown: tl!("This is not a Storage Craft answer.").to_owned(),
        };
        let ctx = app.ctx().clone();
        let worker = Worker::start(options, move || ctx.request_repaint()).map_err(|error| explain(&error, false))?;
        app.storage_craft = Some(StorageCraft { worker, files: Vec::new(), more: false, status: String::new(), held: Vec::new(), unshown: Vec::new() });
    }
    app.storage_craft.as_mut().ok_or_else(|| tl!("Storage Craft is not available here.").to_owned())
}

fn front(app: &PhotocraftApp) -> Option<Front> {
    let st = app.session.active()?;
    Some(Front { name: st.doc.name.clone(), path: st.file_to_save().map(PathBuf::from).filter(|path| path.is_absolute()), dirty: st.is_dirty() })
}

/// `path` was written from a document that was at `from`. If it is a linked copy, a person's save is uploaded, and an
/// agent's waits for the person's next one.
pub(crate) fn saved(app: &mut PhotocraftApp, from: Option<&str>, path: &str, agent: bool) {
    let used = app.services.storage_craft.as_ref().is_some_and(|options| app.storage_craft.is_some() || options.folder.join("links.json").exists());
    if !used {
        return;
    }
    let (path, ctx) = (Path::new(path), app.ctx().clone());
    let links = match connection(app) {
        Ok(storage) => {
            if !agent {
                // The worker reads the links again, so it also knows one that another window just added.
                storage.worker.send(Request::Saved { path: path.into(), autosave: false });
            }
            storage.worker.snapshot().links
        }
        // The links may be unreadable, so this could be a save that Storage Craft never gets.
        Err(error) => return notice(app, &ctx, path, &error),
    };
    let linked = |path: &Path| links.iter().find(|link| same_file(&link.path, path));
    if let Some(link) = linked(path) {
        if agent && link.waiting {
            notice(app, &ctx, path, tl!("An agent saved this copy while your own save was waiting to be sent. Storage Craft gets both together."));
        } else if agent {
            notice(app, &ctx, path, tl!("An agent saved this copy. Storage Craft gets the changes when you save it yourself."));
        }
    } else if from.is_some_and(|from| linked(Path::new(from)).is_some()) {
        say(app, &ctx, named(tl!("Saved {name} on this computer only. The file in Storage Craft is unchanged."), path), false);
    }
}

/// Whether `folder` is where linked copies live, which is no place for the person's own files.
pub(crate) fn keeps_copies_in(app: &PhotocraftApp, folder: &Path) -> bool {
    app.services.storage_craft.as_ref().is_some_and(|options| folder.starts_with(options.folder.join("files")))
}

/// Each frame: acts on what the worker finished.
pub(crate) fn tick(app: &mut PhotocraftApp, ctx: &egui::Context) {
    // Its own window is no edit in progress, and closes when a file opens.
    let busy = app.mid_edit(ctx) || (app.dialog_open() && !app.framework.dialogs.is_open::<StorageWindow>());
    let Some(storage) = app.storage_craft.as_mut() else { return };
    let mut events = std::mem::take(&mut storage.held);
    events.extend(storage.worker.events());
    if busy {
        let loads = |event: &Event| matches!(event, Event::Opened(_) | Event::Refreshed(_) | Event::Resolved(_));
        (storage.held, events) = events.into_iter().partition(loads);
    }
    for event in events {
        match event {
            Event::Browse(url) => {
                // The address carries a one-time challenge, so the status bar does not show it.
                match app.services.open_url.as_ref().map(|open| open(&url)) {
                    Some(Ok(())) => say(app, ctx, tl!("Finish connecting in your browser.").to_owned(), false),
                    Some(Err(_)) => {
                        ctx.copy_text(url);
                        say(app, ctx, tl!("The browser could not be opened. The address was copied: paste it into a browser to continue.").to_owned(), true);
                    }
                    None => ctx.open_url(egui::OpenUrl::new_tab(url)),
                }
            }
            Event::Connected => {
                say(app, ctx, tl!("Connected to Storage Craft.").to_owned(), false);
                if let Some(storage) = app.storage_craft.as_mut() {
                    storage.status.clear();
                }
            }
            Event::Files { files, more } => {
                if files.is_empty() {
                    say(app, ctx, tl!("No files were found.").to_owned(), false);
                }
                if let Some(storage) = app.storage_craft.as_mut() {
                    (storage.files, storage.more) = (files, more);
                }
            }
            Event::Opened(opened) => {
                if opened.conflict {
                    notice(app, ctx, &opened.path, conflict_line());
                } else if opened.newer {
                    let line = tl!("Storage Craft has a newer version. This copy has changes that were not sent, so it was left as it is.");
                    notice(app, ctx, &opened.path, line);
                }
                if opened.replaced {
                    reload(app, ctx, &opened.path);
                }
                match app.open_path(&opened.path.to_string_lossy()) {
                    // Large files go on opening in the background, which has its own progress and errors.
                    Ok(_) => {
                        app.framework.dialogs.cancel::<StorageWindow>(ctx);
                    }
                    Err(error) => say(app, ctx, error, true),
                }
            }
            Event::Saved { path, saved } => match saved {
                Saved::Unchanged => {}
                Saved::Current => say(app, ctx, named(tl!("Saved {name} to Storage Craft"), &path), false),
                Saved::Conflict => notice(app, ctx, &path, conflict_line()),
            },
            Event::Refreshed(done) => {
                let unshown = app.storage_craft.as_ref().is_some_and(|storage| storage.unshown.contains(&done.path));
                if done.replaced || unshown {
                    reload(app, ctx, &done.path);
                } else {
                    say(app, ctx, tl!("This is the latest version.").to_owned(), false);
                }
            }
            Event::Resolved(done) => {
                if done.undecided {
                    let line = tl!("Your version is now a separate file. Storage Craft still asks which version of the original is current; decide it there.");
                    notice(app, ctx, &done.path, line);
                } else {
                    say(app, ctx, tl!("Your choice was saved.").to_owned(), false);
                }
                if done.replaced {
                    reload(app, ctx, &done.path);
                }
            }
            Event::SidecarSaved { .. } => {}
            Event::Failed { path: Some(path), error } => notice(app, ctx, &path, &explain(&error, true)),
            Event::Failed { path: None, error } => say(app, ctx, explain(&error, false), true),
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
        window.more = storage.more;
        window.status.clone_from(&storage.status);
        window.front = front;
    }
}

fn run(app: &mut PhotocraftApp, ctx: &egui::Context, asked: Ask) {
    // A newer version must not go under edits that are only in the open document.
    let links = app.storage_craft.as_ref().map(|storage| storage.worker.snapshot().links).unwrap_or_default();
    let paths = match &asked {
        Ask::Refresh(path) | Ask::Resolve(path, Resolution::UseTheirs) => vec![path.clone()],
        // One file can have more than one copy here, and the client picks which one it updates.
        Ask::Open(id) => links.into_iter().filter(|link| link.file == *id).map(|link| link.path).collect(),
        _ => Vec::new(),
    };
    if let Some(path) = paths.into_iter().find(|path| document_at(app, path).is_some_and(|(_, dirty)| dirty)) {
        say(app, ctx, named(tl!("Save or revert your changes to {name} first."), &path), true);
        return;
    }
    let query = app.framework.dialogs.get_mut::<StorageWindow>().map(|window| window.query.clone()).unwrap_or_default();
    let front = front(app);
    let Some(storage) = app.storage_craft.as_mut() else { return };
    storage.status.clear();
    app.ui.status.clear();
    app.ui.status_error = false;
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
        Ask::Send(path) => Request::Saved { path, autosave: false },
        Ask::SaveSeparately(path) => Request::SaveSeparately { path },
        Ask::Unlink(path) => Request::Unlink { path },
    };
    storage.worker.send(request);
    announce(ctx, tl!("Working…").to_owned(), Politeness::Polite);
}

fn document_at(app: &PhotocraftApp, path: &Path) -> Option<(photocraft_doc::DocId, bool)> {
    app.session.documents().iter().find(|st| st.path.as_deref().is_some_and(|at| same_file(Path::new(at), path))).map(|st| (st.doc.id, st.is_dirty()))
}

/// Shows a linked copy's new contents in its open document, as one undoable step. A document edited meanwhile keeps its
/// edits, and File › Save asks before it writes over the new contents.
fn reload(app: &mut PhotocraftApp, ctx: &egui::Context, path: &Path) {
    let Some((doc, dirty)) = document_at(app, path) else { return };
    // The file watcher may have shown this version already, and a second reload would be a second step to undo.
    let text = path.to_string_lossy();
    let now = app.services.file_stamp.as_ref().and_then(|stamp| stamp(&text));
    if now.is_some() && now.as_ref() == app.disk_stamps.get(&doc).map(|(_, shown)| shown) {
        if let Some(storage) = app.storage_craft.as_mut() {
            storage.unshown.retain(|at| at != path);
        }
        return say(app, ctx, named(tl!("{name} now shows the latest version from Storage Craft"), path), false);
    }
    if let Some(storage) = app.storage_craft.as_mut() {
        storage.unshown.retain(|at| at != path);
        storage.unshown.push(path.into());
    }
    if dirty {
        notice(app, ctx, path, tl!("A newer version was downloaded, but this document has unsaved changes. Use File › Revert to see it."));
        return;
    }
    match app.with_document(doc, |app| app.session.execute("file.revert", json!({})).map_err(|error| error.to_string())) {
        Ok(_) => {
            if let Some(st) = app.session.document_mut(doc) {
                st.history.set_current_label("Update From File");
            }
            if let Some(storage) = app.storage_craft.as_mut() {
                storage.unshown.retain(|at| at != path);
            }
            app.remember_stamp(doc, &text);
            app.sync_views();
            say(app, ctx, named(tl!("{name} now shows the latest version from Storage Craft"), path), false);
        }
        Err(error) => {
            let line = crate::i18n::fmt(tl!("The new version was downloaded but could not be shown: {error}"), &[("error", &error)]);
            notice(app, ctx, path, &line);
        }
    }
}

fn conflict_line() -> &'static str {
    tl!("Your save is in Storage Craft as a separate version. Choose File › Storage Craft… to decide which one is current.")
}

/// Says `line` in the window and the status bar.
fn say(app: &mut PhotocraftApp, ctx: &egui::Context, line: String, failed: bool) {
    if !line.is_empty() {
        announce(ctx, line.clone(), if failed { Politeness::Assertive } else { Politeness::Polite });
    }
    if let Some(storage) = app.storage_craft.as_mut() {
        storage.status.clone_from(&line);
    }
    // A result from the background must not hide what went wrong with something else.
    if !line.is_empty() && (failed || !app.ui.status_error) {
        app.ui.status = line;
        app.ui.status_error = failed;
    }
}

/// Says something about one file that must not be missed: it stays until dismissed, also when more results follow.
fn notice(app: &mut PhotocraftApp, ctx: &egui::Context, path: &Path, line: &str) {
    say(app, ctx, line.to_owned(), true);
    let title = named(tl!("Storage Craft: {name}"), path);
    crate::notices::post(app, title, vec![line.to_owned()], craft::theme::variant::Tone::Warn, None);
}

fn named(template: &str, path: &Path) -> String {
    crate::i18n::fmt(template, &[("name", &file_name(path))])
}

fn file_name(path: &Path) -> String {
    crate::file_open::display_name(&path.to_string_lossy())
}

/// The reason in the interface language; `saved` when it is about a file that was saved. Storage Craft words its own
/// refusals.
fn explain(error: &Error, saved: bool) -> String {
    let line = match error {
        Error::SignIn if !saved => tl!("Connect to Storage Craft to continue."),
        Error::Offline(_) if !saved => tl!("Storage Craft could not be reached."),
        Error::ViewOnly => tl!("You can only view this file in Storage Craft. Your save is on this computer."),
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
