//! Open documents whose own file another app changes. While Preferences › General › Auto-Update
//! Open File-based Documents is on (it is off by default, #25927), the desktop app watches each open
//! document's file with craft's [`FileWatch`]: a document without unsaved changes is reloaded in
//! place (one undoable "Update From File" step, same tab and view), and the status
//! bar says so; one with unsaved changes asks first, once it is in front, and Cancel keeps the
//! changes until the file changes again.
//!
//! - **Off**, no file is watched and none is read: only the size and times of a version PhotoCraft
//!   itself read or wrote are kept, so a version another app wrote meanwhile is found once the
//!   setting is turned on. A question that waits for its document keeps waiting until then.
//! - **PhotoCraft's own reads and writes** (open, save, a reload) are recorded with the watcher
//!   ([`PhotocraftApp::remember_stamp`]), so they never count as a change.
//! - **A version with the same contents** (`touch`, a sync tool's attributes, a checkout of
//!   identical bytes) is not a change: the watcher compares the file with the digest it keeps of
//!   the bytes PhotoCraft last read or wrote ([`FileWatch::check_disk`], off the UI thread).
//! - **A version that is no longer the file's** when its turn comes (a newer one was written, or
//!   PhotoCraft saved over it or to another file meanwhile) is dropped.
//! - **A half-written file** that can't be read leaves the document as it is and says why; the
//!   writer's next version is read in its turn.
//! - **Not while busy:** nothing is applied while a dialog or a file picker is open, a pointer
//!   button is down or was let go this frame, a stroke is still being painted, text is being
//!   edited, a transform box is open (its preview is not in the document yet), or a background job
//!   (a save among them) runs; the next frame after looks again.
//! - **A document automation opened** (`app.open`) was read through the automation read
//!   authority, which keeps an agent inside the folders it was given. Its file's contents are
//!   only ever read through that authority again: the watcher looks at the file's size and
//!   times alone, takes no digest of it, and a new version is read by asking the authority for
//!   the path the agent asked for. A file the authority refuses (it now leads outside those
//!   folders, or the agent link is off) is not read, and the status bar says why; the version is
//!   read again once the automation services are installed anew (the agent link back). So is a
//!   path that names another file than it did at the open (the folders changed). Once such a
//!   document is saved to another file (Save As), no path of the authority's is known for that
//!   file, so it is no longer watched.
//! - **A file an automation save named** (a document automation did not open) is not watched
//!   either: automation may have been given write access to it alone. A save by the user makes it
//!   the document's file again.
//! - **A path that is not a full one** is not watched: relative to an automation root, it
//!   names no file of the desktop's.
//!
//! The web build has no files, so this module is desktop only.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use craft::host::Wake;
use craft::platform::watch::{Changed, DiskCheck, FileStamp, FileWatch};
use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_doc::DocId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::dialogs::alerts;

/// What the app keeps for its open documents' files.
pub(crate) struct DocWatch {
    /// The window's context once a frame has run: the watcher's [`Wake`] repaints it.
    ctx: Arc<OnceLock<egui::Context>>,
    watch: FileWatch<u64>,
    /// The documents with a full path, as last listed, and those of them whose path is not a
    /// folder's. A missing file stays in the list (a writer that replaces the file removes it for a
    /// moment): the watcher's thread passes over it until it is back.
    listed: Vec<(u64, String)>,
    files: Vec<(u64, PathBuf)>,
    /// PhotoCraft read or wrote a document's file since the watcher's thread was last told: the
    /// thread learns of that version with the next list it is handed, changed or not.
    untold: bool,
    /// New versions being compared with the bytes their document came from.
    checking: HashMap<u64, (Changed<u64>, DiskCheck)>,
    /// Changes waiting for their document, which has unsaved changes, to come to the front.
    ask: HashMap<u64, Changed<u64>>,
    /// The documents automation opened: their files are read only through its read authority.
    automation: HashMap<u64, Automation>,
    /// `app.open` is opening a document: the version the open records is not handed to
    /// [`FileWatch`], which would take a digest of the file from its path.
    opening_for_automation: bool,
    /// The setting as the last frame saw it.
    on: bool,
    /// The version each file had just before an open began to read it, by path: a version written
    /// between that read and the end of the open is a change.
    reading: HashMap<String, FileStamp>,
    /// The version a save's worker wrote, while that save is recorded: one another app wrote
    /// before the save's frame came is a change.
    /// A background save is being recorded: its worker's receipt, or `None`
    /// when the writer observed nothing. The outer `None` means no
    /// background save is being recorded.
    wrote: Option<Option<FileStamp>>,
    /// New versions of documents automation opened whose read the authority refused, to be read
    /// again once the automation services are installed anew (the agent link back, other folders).
    refused: HashMap<u64, Changed<u64>>,
    /// [`crate::Services::automation_generation`] as the last idle frame saw it.
    generation: u64,
    /// Documents whose file an automation save named, by that path: automation may have been given
    /// write access to it alone, so the desktop does not read it back.
    saved_by_automation: HashMap<u64, String>,
}

/// The version the file at `path`, a full path, has now.
pub(crate) fn version_at(path: &str) -> Option<FileStamp> {
    let path = Path::new(path);
    path.is_absolute().then(|| FileStamp::at(path)).flatten()
}

/// A document automation opened.
struct Automation {
    /// The path the agent asked `app.open` for, which the read authority reads again.
    asked: String,
    /// The document's own file then, which `asked` names to the authority. A document saved to
    /// another file since is not that file any more.
    path: String,
    /// Where the read authority found the file `asked` names when the document was opened. The
    /// authority is asked again only while it still names that file: its folders may have changed.
    located: Option<String>,
    /// The hash of the bytes the document was last read from or saved as; `None` when the file
    /// couldn't be read through the authority after a save.
    loaded: Option<u64>,
    /// The version of its file PhotoCraft last wrote: found again, it is not a change.
    own: Option<FileStamp>,
}

fn hash(bytes: &[u8]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

impl Default for DocWatch {
    fn default() -> Self {
        let ctx: Arc<OnceLock<egui::Context>> = Arc::default();
        let woken = Arc::clone(&ctx);
        let wake = Wake::new(move || {
            if let Some(ctx) = woken.get() {
                ctx.request_repaint();
            }
        });
        Self {
            ctx,
            watch: FileWatch::new(wake),
            listed: Vec::new(),
            files: Vec::new(),
            untold: false,
            checking: HashMap::new(),
            ask: HashMap::new(),
            automation: HashMap::new(),
            opening_for_automation: false,
            on: false,
            reading: HashMap::new(),
            wrote: None,
            refused: HashMap::new(),
            generation: 0,
            saved_by_automation: HashMap::new(),
        }
    }
}

impl DocWatch {
    /// `app.open` starts (`true`) or ends opening a document. While it does, the version the
    /// open records ([`Self::known_as`]) is kept from [`FileWatch`]: the document is not yet
    /// known to be automation's, and a path the agent gave in full would have its digest taken.
    pub(crate) fn opening_for_automation(&mut self, opening: bool) {
        self.opening_for_automation = opening;
    }

    /// Automation opened `doc`, whose own file is `path`, from `bytes`, which its read authority
    /// read for the path `asked`, which it located at `located`; `read` is the version the file
    /// had just before that.
    pub(crate) fn opened_by_automation(&mut self, doc: DocId, asked: &str, located: Option<&str>, path: &str, bytes: &[u8], read: Option<FileStamp>) {
        let own = read.or_else(|| version_at(path));
        self.saved_by_automation.remove(&doc.0);
        self.automation
            .insert(doc.0, Automation { asked: asked.to_owned(), located: located.map(str::to_owned), path: path.to_owned(), loaded: Some(hash(bytes)), own });
        // Without it the watcher would start from the version it finds first.
        if self.on {
            self.watch.known_stamp_only_as(doc.0, Path::new(path), own);
            self.untold = true;
        }
    }

    /// A save's worker wrote, before that save is recorded: its receipt, or
    /// `None` when the writer observed nothing.
    pub(crate) fn wrote(&mut self, version: Option<FileStamp>) {
        self.wrote = Some(version);
    }

    /// The save being recorded, once: its receipt, `Some(None)` when it
    /// observed nothing, or `None` when no background save is recorded.
    pub(crate) fn take_wrote(&mut self) -> Option<Option<FileStamp>> {
        self.wrote.take()
    }

    /// Drop any pending save receipt without reporting a save: the save that
    /// set it has finished recording (or was never recorded, e.g. a copy or
    /// a closed document). This is distinct from [`Self::wrote`] with `None`,
    /// which reports an unobserved save that must still be recorded.
    pub(crate) fn clear_wrote(&mut self) {
        self.wrote = None;
    }

    /// An automation save wrote `doc`, which was at `before` (its file until then), to `path`, and
    /// the file is the document's now. Unless it already was the document's file, or the document
    /// is one automation opened (its file is read through the read authority), automation may
    /// have been given write access to `path` alone: the desktop doesn't watch it.
    pub(crate) fn saved_by_automation(&mut self, doc: DocId, path: &str, before: Option<&str>) {
        let marked = before.is_some_and(|before| self.saved_by_automation.get(&doc.0).is_some_and(|marked| marked == before));
        let own_file = before.is_some_and(|before| photocraft_engine::file_cmds::same_file(before, path));
        if self.automation.contains_key(&doc.0) || (own_file && !marked) {
            self.saved_by_automation.remove(&doc.0);
        } else {
            self.saved_by_automation.insert(doc.0, path.to_owned());
        }
    }

    /// The user saved `doc`: its file is the user's, whoever named it before.
    pub(crate) fn saved_by_user(&mut self, doc: DocId) {
        self.saved_by_automation.remove(&doc.0);
    }

    /// An open is about to read the file at `path`.
    pub(crate) fn reading(&mut self, path: &str) {
        match FileStamp::at(Path::new(path)) {
            Some(stamp) => self.reading.insert(path.to_owned(), stamp),
            None => self.reading.remove(path),
        };
    }

    /// An open of `path` starts from bytes read elsewhere: a version noted for an earlier open of it
    /// that failed is not theirs.
    pub(crate) fn forget_reading(&mut self, path: &str) {
        self.reading.remove(path);
    }

    /// `doc` was opened from the file at `path`: it holds the version the file had when the open
    /// began to read it ([`Self::reading`]), or the one it has now when that wasn't noted.
    pub(crate) fn opened(&mut self, doc: DocId, path: &str) {
        let read = self.reading.remove(path);
        self.known_as(doc, path, read);
    }

    /// PhotoCraft read or wrote the version `read` of `doc`'s file at `path`, or without it the one
    /// the file has now: that version is not a change. A path that is not a full one is not looked
    /// at. For a document automation opened only the file's stamp is kept: the watcher takes no
    /// digest of its bytes.
    pub(crate) fn known_as(&mut self, doc: DocId, path: &str, read: Option<FileStamp>) {
        self.checking.remove(&doc.0);
        self.ask.remove(&doc.0);
        self.refused.remove(&doc.0);
        if !Path::new(path).is_absolute() || self.opening_for_automation {
            return;
        }
        if let Some(automation) = self.automation.get_mut(&doc.0) {
            automation.own = read.or_else(|| FileStamp::at(Path::new(path)));
            return;
        }
        let path = Path::new(path);
        let stamp = read.or_else(|| FileStamp::at(path));
        if self.on {
            self.watch.known_as(doc.0, path, stamp);
        } else {
            // The digest is taken when the setting is turned on.
            self.watch.known_stamp_only_as(doc.0, path, stamp);
        }
        self.untold = true;
    }

    /// A background save that observed nothing wrote `doc`'s file at `path`, but no
    /// version of it is known: forget the previous baseline instead of adopting
    /// the destination's current version, which a second writer may have put
    /// there after the save. The document is unstamped until its file is read
    /// or written again.
    pub(crate) fn forget_known(&mut self, doc: DocId, _path: &str) {
        self.checking.remove(&doc.0);
        self.ask.remove(&doc.0);
        self.refused.remove(&doc.0);
        if let Some(automation) = self.automation.get_mut(&doc.0) {
            automation.own = None;
            return;
        }
        self.watch.forget(&doc.0);
        self.untold = true;
    }

    /// The setting is off: nothing is watched. The versions PhotoCraft knows stay recorded, and so
    /// do the changes found but not answered yet: the watcher does not report them again, so they
    /// go on once the setting is back on.
    fn turn_off(&mut self) {
        if !std::mem::take(&mut self.on) {
            return;
        }
        self.watch.set([]);
        self.listed.clear();
        self.files.clear();
    }

    /// The setting was turned on: each file that still has the version its document came from
    /// gets its digest now; one another app changed meanwhile has none, so it counts as changed.
    /// A document automation opened hands over its stamp alone, as its file is never read here.
    fn turn_on(&mut self) {
        self.on = true;
        for (id, path) in &self.files {
            if let Some(automation) = self.automation.get(id) {
                self.watch.known_stamp_only_as(*id, path, automation.own);
                continue;
            }
            let now = FileStamp::at(path);
            if self.watch.check_stamp(id, path).answer() == Some(false) {
                self.watch.known_as(*id, path, now);
            }
        }
        self.untold = true;
    }

    /// Tests: the watcher looks at the files on the caller's thread, once each frame, and its
    /// digests and comparisons run there too.
    #[cfg(test)]
    pub(crate) fn inline(&mut self) {
        self.watch = FileWatch::new(Wake::none()).inline();
        self.listed.clear();
        self.untold = true;
    }
}

/// The question about a document with unsaved changes whose file changed: the document, and the
/// version of its file the question is about.
pub(crate) struct ReloadAsk {
    doc: DocId,
    change: Changed<u64>,
}

/// The `PROMPTS` entry: Reload reads the file again, Cancel keeps the unsaved changes. `false` for
/// another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(mut ask) = answer.take_tag::<ReloadAsk>() else { return false };
    if answer.choice == PromptChoice::Proceed {
        // An answer that automation gives with a synthetic key or click is judged as File › Revert, which this does; a
        // control request is judged before it gets here. Refused, the question is asked again.
        if app.automation_input
            && let Some(authorize) = app.services.automation_command.as_ref()
            && let Err(error) = authorize("file.revert", &json!({}))
        {
            app.ui.status = error.to_string();
            app.ui.status_error = true;
            app.doc_watch.ask.insert(ask.doc.0, ask.change);
            return true;
        }
        // The file as it is now, also when it was written again while the question was open.
        if let Some(now) = FileStamp::at(&ask.change.path) {
            ask.change.stamp = now;
        }
        app.reload_changed(ask.doc, &ask.change, None);
    }
    true
}

impl PhotocraftApp {
    /// Each frame: tells the watcher which files to watch and acts on the versions it found.
    pub(crate) fn tick_doc_watch(&mut self, ctx: &egui::Context) {
        let _ = self.doc_watch.ctx.get_or_init(|| ctx.clone());
        if !self.session.prefs().general.auto_update_open_documents {
            self.doc_watch.turn_off();
            return;
        }
        let open: Vec<u64> = self.session.documents().iter().map(|d| d.doc.id.0).collect();
        self.doc_watch.automation.retain(|id, _| open.contains(id));
        // A full path only: one relative to an automation read root names no file of the desktop's.
        // And not a document automation opened that was since saved to another file: the read
        // authority has no path for that file.
        // Nor a file an automation save named: automation may only write there.
        let (automation, written) = (&self.doc_watch.automation, &self.doc_watch.saved_by_automation);
        let listed: Vec<(u64, String)> = self
            .session
            .documents()
            .iter()
            .filter_map(|d| Some((d.doc.id.0, d.path.clone()?)))
            .filter(|(id, path)| Path::new(path).is_absolute() && automation.get(id).is_none_or(|a| a.path == *path) && written.get(id) != Some(path))
            .collect();
        let relist = listed != self.doc_watch.listed;
        if relist {
            let open = |id: &u64| listed.iter().any(|(doc, _)| doc == id);
            self.doc_watch.checking.retain(|id, _| open(id));
            self.doc_watch.ask.retain(|id, _| open(id));
            self.doc_watch.refused.retain(|id, _| open(id));
            self.doc_watch.files = listed.iter().filter(|(_, path)| !Path::new(path).is_dir()).map(|(id, path)| (*id, path.into())).collect();
            self.doc_watch.listed = listed;
        }
        if !self.doc_watch.on {
            self.doc_watch.turn_on();
            self.note_saved_while_off();
        }
        // When the list changed, and when PhotoCraft read or wrote a file since: handing the
        // list over is also how the watcher's thread learns of that version. Without it the
        // thread goes on comparing with the version before, and what it finds is dropped as stale.
        if relist || std::mem::take(&mut self.doc_watch.untold) {
            self.doc_watch.watch.set(self.doc_watch.files.iter().cloned());
        }
        self.doc_watch.watch.tick();
        // Not while a dialog or a picker may be working on a document, during a drag or a stroke
        // (until the frame after the button is let go: the canvas commits the stroke later in the
        // release frame, and that makes the document one with unsaved changes), while text is
        // edited, or while a job runs (a background save's file is PhotoCraft's own version, which
        // the watcher learns of when the save ends); the changes wait in the watcher.
        if self.dialog_open()
            || self.file_dialog_open()
            || self.ui.text_edit.is_some()
            || crate::panels::apply_data_set_ui::previewing(self)
            || !self.session.jobs().is_empty()
            || self.live_stroke.is_some()
            || self.ui.transform.is_some()
            || crate::cam_transform::active(self)
            || ctx.input(|i| i.pointer.any_down() || i.pointer.any_released())
        {
            return;
        }
        for change in self.doc_watch.watch.take_changes() {
            // An older version still being compared, or waiting to be asked about, is no longer the file's.
            self.doc_watch.ask.remove(&change.key);
            self.doc_watch.refused.remove(&change.key);
            if self.doc_watch.automation.contains_key(&change.key) {
                self.automation_file_changed(change);
                continue;
            }
            let check = self.doc_watch.watch.check_disk(&change.key, &change.path, None);
            self.doc_watch.checking.insert(change.key, (change, check));
        }
        // The automation services were installed anew (the agent link is back, or reads other
        // folders): a version the authority refused before is read again through it.
        let generation = self.services.automation_generation;
        if std::mem::replace(&mut self.doc_watch.generation, generation) != generation {
            for (_, change) in std::mem::take(&mut self.doc_watch.refused) {
                self.automation_file_changed(change);
            }
        }
        // The comparisons that have answered; the watcher's wake runs a frame for the others.
        let answered: Vec<(u64, bool)> = self.doc_watch.checking.iter_mut().filter_map(|(id, (_, check))| Some((*id, check.answer()?))).collect();
        for (id, differs) in answered {
            if let Some((change, _)) = self.doc_watch.checking.remove(&id) {
                self.file_compared(change, differs);
            }
        }
        self.ask_about_changed_file();
    }

    /// Whether `change` is still the version of its document's file: the document still uses that
    /// file (no Save As since), and the file hasn't been written since, by another app (the
    /// watcher reports that version next) or by a save of PhotoCraft's.
    fn still_the_files(&self, change: &Changed<u64>) -> bool {
        let uses = self.session.documents().iter().any(|d| d.doc.id.0 == change.key && d.path.as_deref().map(Path::new) == Some(change.path.as_path()));
        uses && FileStamp::at(&change.path) == Some(change.stamp)
    }

    /// The file of a document automation opened has a new version. Its bytes are read through
    /// the read authority, never from the path: the same bytes again are not a change, and a
    /// file the authority refuses is not read.
    fn automation_file_changed(&mut self, change: Changed<u64>) {
        let Some(automation) = self.doc_watch.automation.get(&change.key) else { return };
        // PhotoCraft's own save of it.
        if automation.own == Some(change.stamp) || !self.still_the_files(&change) {
            return;
        }
        let loaded = automation.loaded;
        let Some(st) = self.session.documents().iter().find(|d| d.doc.id.0 == change.key) else { return };
        let (doc, dirty) = (st.doc.id, st.is_dirty());
        let Some(bytes) = self.read_through_automation(&change) else { return };
        if loaded == Some(hash(&bytes)) {
            return;
        }
        if dirty {
            self.doc_watch.ask.insert(change.key, change);
            return;
        }
        self.reload_changed(doc, &change, Some(bytes));
    }

    /// The bytes of the file `change` is about, read through the automation read authority for
    /// the path the agent opened it by. `None`, with the reason in the status bar, when the
    /// authority is off or refuses the file.
    fn read_through_automation(&mut self, change: &Changed<u64>) -> Option<Vec<u8>> {
        match self.automation_bytes(change.key) {
            Ok(bytes) => Some(bytes),
            Err(e) => {
                // Read again once the automation services are installed anew.
                self.doc_watch.refused.insert(change.key, change.clone());
                let name = crate::file_open::display_name(&change.path.to_string_lossy());
                self.ui.status = crate::i18n::fmt(tl!("{name} changed on disk and can't be read: {error}"), &[("name", name.as_str()), ("error", &e)]);
                self.ui.status_error = true;
                None
            }
        }
    }

    /// The bytes of the file of document `id`, which automation opened, as its read authority
    /// reads them now for the path the agent opened it by. Not for a document saved to another
    /// file since.
    fn automation_bytes(&mut self, id: u64) -> Result<Vec<u8>, String> {
        let automation = self.doc_watch.automation.get(&id).ok_or("not a document automation opened")?;
        let moved = !self.session.documents().iter().any(|d| d.doc.id.0 == id && d.path.as_deref() == Some(automation.path.as_str()));
        if moved {
            return Err("the document was saved to another file".into());
        }
        let asked = automation.asked.clone();
        // The authority's folders may have changed since: the path must still name the file it did.
        let located = self.services.automation_locate.as_ref().and_then(|locate| locate(&asked));
        if located != automation.located {
            return Err("the path the document was opened by names another file now".into());
        }
        match self.services.automation_read.as_mut() {
            Some(read) => read(&asked).map(|file| file.bytes).map_err(|e| e.to_string()),
            None => Err("automation read authority is not configured".into()),
        }
    }

    /// The setting was turned on: the bytes of documents automation opened that were saved while it
    /// was off are read through the read authority now, so the same bytes again are not a change. Only
    /// while the file has the version the save wrote, before and after that read.
    fn note_saved_while_off(&mut self) {
        let saved: Vec<(u64, String, FileStamp)> =
            self.doc_watch.automation.iter().filter(|(_, a)| a.loaded.is_none()).filter_map(|(id, a)| Some((*id, a.path.clone(), a.own?))).collect();
        for (id, path, own) in saved {
            if version_at(&path) != Some(own) {
                continue;
            }
            let loaded = self.automation_bytes(id).ok().filter(|_| version_at(&path) == Some(own)).map(|bytes| hash(&bytes));
            if let Some(automation) = self.doc_watch.automation.get_mut(&id) {
                automation.loaded = loaded;
            }
        }
    }

    /// PhotoCraft saved `doc` to its own file. For a document automation opened, the saved
    /// bytes are what the same bytes again are compared with: they are read back through the
    /// read authority (the save's own bytes don't come this way), and only count while the file
    /// still has the version the save wrote. While the setting is off nothing is read.
    pub(crate) fn automation_document_saved(&mut self, doc: DocId) {
        let path = self.session.documents().iter().find(|d| d.doc.id == doc).and_then(|d| d.path.clone());
        // The setting as it is now: the watcher's own view of it is the last frame's, and a control
        // request that turned it off runs before the next frame.
        let on = self.doc_watch.on && self.session.prefs().general.auto_update_open_documents;
        let Some(automation) = self.doc_watch.automation.get_mut(&doc.0) else { return };
        // Saved under another spelling of the same file's path: still the authority's file.
        if let Some(path) = path
            && path != automation.path
            && photocraft_engine::file_cmds::same_file(&path, &automation.path)
        {
            automation.path = path;
            // The watcher knows the version by the old spelling only: without this it would start
            // from the version it finds first.
            if on {
                self.doc_watch.watch.known_stamp_only_as(doc.0, Path::new(&automation.path), automation.own);
                self.doc_watch.untold = true;
            }
        }
        let (own, file) = (automation.own, automation.path.clone());
        let loaded = if on { self.automation_bytes(doc.0).ok().map(|bytes| hash(&bytes)) } else { None };
        // Another app may have written the file between the save and that read.
        let loaded = loaded.filter(|_| own.is_some() && FileStamp::at(Path::new(&file)) == own);
        if let Some(automation) = self.doc_watch.automation.get_mut(&doc.0) {
            automation.loaded = loaded;
        }
    }

    /// The comparison of a new version answered: reload its document, or ask first when it has
    /// unsaved changes.
    fn file_compared(&mut self, change: Changed<u64>, differs: bool) {
        // The bytes the document was read from or saved as (a `touch`, a sync tool): no change.
        if !differs || !self.still_the_files(&change) {
            return;
        }
        let Some(st) = self.session.documents().iter().find(|d| d.doc.id.0 == change.key) else { return };
        if st.is_dirty() {
            self.doc_watch.ask.insert(change.key, change);
            return;
        }
        self.reload_changed(st.doc.id, &change, None);
    }

    /// Reads `doc`'s file again, as File › Revert does: one undoable step, and the document is
    /// unmodified after it. A document automation opened is read through its read authority
    /// (`bytes`, when the caller already read them that way). A file that can't be read leaves
    /// the document as it is and says why.
    fn reload_changed(&mut self, doc: DocId, change: &Changed<u64>, bytes: Option<Vec<u8>>) {
        if !self.still_the_files(change) {
            return;
        }
        if self.session.documents().iter().any(|d| d.doc.id == doc && d.file_in_question) {
            self.doc_watch.ask.insert(doc.0, change.clone());
            self.ui.status = crate::app::files::FILE_IN_QUESTION.into();
            self.ui.status_error = true;
            return;
        }
        let path = change.path.to_string_lossy().into_owned();
        let name = crate::file_open::display_name(&path);
        let reverted = if self.doc_watch.automation.contains_key(&doc.0) {
            let Some(bytes) = bytes.or_else(|| self.read_through_automation(change)) else { return };
            let reverted = self.with_document(doc, |app| photocraft_engine::file_cmds::revert_with(&mut app.session, &bytes).map_err(|e| e.to_string()));
            reverted.map(|_| Some(hash(&bytes)))
        } else {
            self.with_document(doc, |app| app.session.execute("file.revert", json!({})).map_err(|e| e.to_string())).map(|_| None)
        };
        match reverted {
            Ok(loaded) => {
                // A background reload has already returned to the tab in front.
                if let Some(st) = self.session.document_mut(doc) {
                    st.history.set_current_label("Update From File");
                }
                // This version is the document's own now (Save no longer asks about it). One written
                // while it was read is not: the watcher finds it next.
                self.record_disk_version(doc, &path, change.stamp);
                self.doc_watch.known_as(doc, &path, Some(change.stamp));
                if let Some(automation) = self.doc_watch.automation.get_mut(&doc.0) {
                    automation.loaded = loaded;
                }
                self.sync_views();
                self.ui.status = crate::i18n::fmt(tl!("Reloaded {name}: it changed on disk"), &[("name", name.as_str())]);
                self.ui.status_error = false;
            }
            Err(e) => {
                self.ui.status = crate::i18n::fmt(tl!("{name} changed on disk and can't be read: {error}"), &[("name", name.as_str()), ("error", &e)]);
                self.ui.status_error = true;
            }
        }
    }

    /// The document in front has unsaved changes and its file changed: ask whether to read it
    /// again. A document whose changes were undone meanwhile just reloads.
    fn ask_about_changed_file(&mut self) {
        // While the file may hold another document, reading it again could load that one.
        let Some(st) = self.session.active().filter(|st| !st.file_in_question) else { return };
        let (doc, dirty, name) = (st.doc.id, st.is_dirty(), st.doc.name.clone());
        let Some(change) = self.doc_watch.ask.remove(&doc.0) else { return };
        if !self.still_the_files(&change) {
            return;
        }
        if !dirty {
            self.reload_changed(doc, &change, None);
            return;
        }
        let message = crate::i18n::fmt(tl!("“{name}” changed on disk. Reload it?"), &[("name", name.as_str())]);
        let prompt = StandardPrompt::custom(message)
            .paragraph(tl!("Changes made since it was last saved will be lost."))
            .button(PromptChoice::Proceed, tl!("Reload"))
            .button(PromptChoice::Cancel, tl!("Cancel"))
            .tag(ReloadAsk { doc, change: change.clone() });
        // Another question is open: this one waits for the next frame without it.
        if alerts::open_prompt(self, prompt).is_err() {
            self.doc_watch.ask.insert(doc.0, change);
        }
    }
}

#[cfg(test)]
mod tests;
