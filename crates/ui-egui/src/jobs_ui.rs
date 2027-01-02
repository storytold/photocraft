//! Background jobs in the shell (#210): long commands and file opens run on worker threads (see
//! `photocraft_engine::jobs`) while the window keeps drawing at full frame rate.
//!
//! - [`run`] starts a job-capable command in the background (when [`PhotocraftApp::background_jobs`]
//!   is on: the desktop app; tests and the web run inline as before).
//! - [`tick`] (every frame) applies finished jobs, reports failures, answers control requests
//!   waiting on a job, finishes background opens and keeps frames coming while anything runs.
//! - [`status_progress`] shows the status-bar progress with a Cancel button; [`dialog`] the blocking
//!   progress overlay for jobs that lock the active document (filters, Content-Aware Fill, …),
//!   shown after a short delay so quick jobs don't flash it. Esc cancels.
//! - Files opening in the background get a document tab at once ([`OpenTab`]); its canvas area
//!   shows the progress, and closing the tab cancels the open.
//! - Saves encode and write on a worker ([`start_save`], #2017); the document is locked
//!   meanwhile, and the save is recorded when the job ends. With Preferences › File Handling ›
//!   Save in Background on (the default) you keep working while the file is written, the progress
//!   in the document's tab and the status bar; off, the save runs in the foreground (#6207): the
//!   modal progress dialog shows at once and no shortcut or tool input reaches the app until the
//!   file is complete ([`foreground_save`]).
//!
//! The canvas keeps showing the pre-job state: workers never touch the session's documents.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::dialogs::contact_sheet_ui::COMMAND as CONTACT_SHEET;
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, Sizing};
use craft::ui::dialog::{BlockingOverlay, PromptAnswer, PromptChoice, StandardPrompt};
use craft::ui::display::{Picture, Progress, Shade, Text};
use craft::ui::layout::RowAlign;
use craft::ui::layout_components::Row;
use craft::ui::primitives::textures::Revision;
use craft::ui::runtime::overlay::CloseReason;
use craft::ui::shell::OpeningCard;
use craft::ui::style::TypeRole;
use photocraft_doc::DocId;
use photocraft_engine::Opening;
use photocraft_engine::jobs::{BatchQuestion, CancelRefused, JobCtx, JobEvent, JobId, JobInfo, JobOutcome, OPEN_JOB, OpenSource, Started};
use serde_json::{Value, json};

use crate::{ExportSettings, PhotocraftApp, SaveFileFn, notices};

mod raw_guess;
pub use raw_guess::RawGuess;

/// Delay before the blocking progress overlay appears (quick jobs finish without it).
pub const DIALOG_DELAY_MS: f64 = 250.0;

/// A file opening in the background: shown as a document tab with progress.
#[derive(Clone, Debug)]
pub struct OpenTab {
    pub job: JobId,
    /// Display name (the file name).
    pub name: String,
    /// Where it was read from (File › Save writes back there; added to Open Recent).
    pub path: Option<String>,
    /// Actual read source when it differs from the save/recent path (an untitled Smart Object or byte-backed template).
    pub error_source: Option<String>,
    /// The tab position it goes to when it opens (a file dropped on the tabs); `None`: the end.
    pub slot: Option<usize>,
    /// Its place in a set of files opened together, when it is one of several (see [`OpenOrder`]).
    pub order: Option<OpenOrder>,
    /// Whether the file could be a camera raw: RAW Develop waits for such opens before showing its filmstrip, so a
    /// raw that is still opening still gets its tile.
    pub may_be_raw: RawGuess,
}

/// A file's place in a set opened together. The tabs follow the set's order even if the files
/// finish in a different order or wait for an Open SVG dialog (#3248, #8910).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OpenOrder {
    /// The set, from [`begin_batch`] or [`begin_drop_batch`].
    pub batch: u64,
    /// The file's position in the set.
    pub seq: usize,
}

/// A member of a set whose document is in place.
#[derive(Clone, Debug)]
struct OpenMember {
    /// The file's position in the set.
    seq: usize,
    document: DocId,
    /// The opening of `document` that is this member: once it is closed, the same id opened again is not.
    opening: Option<Opening>,
}

/// The open tabs, in order, the position of the active one, and the document closing it would leave active
/// ([`photocraft_engine::Session::active_after_closing`]), as they were when an open's scripts were about to run.
#[derive(Clone, Debug)]
struct OpenFocus {
    documents: Vec<DocId>,
    active: usize,
    falls_to: Option<DocId>,
}

impl OpenFocus {
    /// The document the session makes active when only the active tab has been closed since, as the session chose it
    /// then. `None` when any other tab was closed, opened or moved, or the active one is still open.
    fn after_closing_active(&self, now: &[DocId]) -> Option<DocId> {
        if self.active >= self.documents.len() {
            return None;
        }
        let mut rest = self.documents.clone();
        rest.remove(self.active);
        if rest != now {
            return None;
        }
        self.falls_to
    }
}

/// A set of files opened together: where its tabs start and which members have opened.
#[derive(Clone, Debug)]
pub(crate) struct OpenBatch {
    id: u64,
    /// The tab position of the set's first document: after the documents and opens there when it
    /// started. Used only while no member is open ([`batch_slot`]); later members go next to the
    /// nearest one still open.
    base: usize,
    /// A set dropped on the tab strip that may wait for an SVG size dialog ([`begin_drop_batch`]): the neighbours the
    /// set goes between, kept as ids because the tabs around it can close or move meanwhile (#8910).
    drop: Option<DropAnchor>,
    /// Every member whose document is in place. The one with the highest `seq` still open is the one the
    /// set leaves active ([`keep_last_active`]), whichever order the opens finish in (#28779).
    opened: Vec<OpenMember>,
    /// A member was a raw the open-time Camera Raw dialog held when the set's opens ended: the dialog makes the raw
    /// active, so the set is kept until it is done with ([`settle_raw_batches`]).
    raw_held: bool,
    /// Failure messages of members that did not open, in the order they failed: shown as one
    /// grouped alert when the set is done, not one modal per file (#23908).
    failures: Vec<String>,
}

/// The tabs a set dropped on the tab strip goes between.
#[derive(Clone, Debug)]
struct DropAnchor {
    /// The documents left of the drop when it landed.
    left: Vec<DocId>,
    /// The document right of it, if any.
    right: Option<DocId>,
}

/// A file whose background open was refused at the job limit, waiting for a slot: started by
/// [`PhotocraftApp::drain_pending_opens`] as running jobs end, in the order given (#23908).
#[derive(Clone, Debug)]
pub(crate) struct PendingOpen {
    pub(crate) path: String,
    pub(crate) order: Option<OpenOrder>,
    /// Whether the file could be a camera raw, guessed when it was queued.
    pub(crate) may_be_raw: RawGuess,
}

/// The engine's refusal when every background job slot is taken (`engine-core` jobs): the marker
/// a queued batch open waits on instead of failing (#23908).
const TOO_MANY_JOBS: &str = "too many background jobs";

/// Whether `error` is the engine's background-job-limit refusal.
pub(crate) fn is_job_limit_error(error: &str) -> bool {
    // The refusal starts the message: a path-prefixed read error naming such a file is not it.
    error.starts_with(TOO_MANY_JOBS)
}

/// A file being placed in the background (File › Place, or a file dropped on the canvas): Free
/// Transform starts on its layer when the job lands, and the files dropped after it follow.
#[derive(Clone, Debug)]
pub struct PlaceJob {
    pub job: JobId,
    /// Display name (the file name).
    pub name: String,
    /// The document it lands in: Free Transform starts only while that one is in view.
    pub doc: DocId,
}

/// The job command of a background save.
pub const SAVE_JOB: &str = "file.save";

/// A save worker's state, shared between the worker and the UI. Whether it may still be
/// cancelled is its job's ([`JobCtx::commit`]), so every cancel path agrees.
#[derive(Debug, Default)]
pub struct SaveState {
    finished: AtomicBool,
    /// The version of the file right after it was written.
    #[cfg(not(target_arch = "wasm32"))]
    version: std::sync::OnceLock<craft::platform::watch::FileStamp>,
}

impl SaveState {
    /// The worker has returned (or unwound): nothing of this save can still touch the file.
    pub fn finished(&self) -> bool {
        self.finished.load(Ordering::Acquire)
    }
}

/// Marks the worker finished when the work closure is dropped, which also covers a panic.
struct WorkerDone(Arc<SaveState>);

impl Drop for WorkerDone {
    fn drop(&mut self) {
        self.0.finished.store(true, Ordering::Release);
    }
}

/// What a save worker gets (see [`crate::Services::save_file`]): the job's progress and
/// cancellation, and [`commit`](Self::commit), the point after which the save can no longer
/// be cancelled.
pub struct SaveCtl {
    pub job: JobCtx,
}

impl SaveCtl {
    pub fn progress(&self, fraction: f32, message: &str) {
        self.job.progress(fraction, message);
    }

    /// `Err` once the save was cancelled: stop, write nothing.
    pub fn check(&self) -> Result<(), String> {
        if self.job.cancelled() { Err(SAVE_CANCELLED.into()) } else { Ok(()) }
    }

    /// Call once, right before replacing the file. `Ok`: the save can no longer be cancelled
    /// (Cancel, Esc, `jobs.cancel`, cancelling every job and closing the document all leave it
    /// running) and must run to the end; `Err`: it was cancelled first and nothing may be
    /// written.
    pub fn commit(&self) -> Result<(), String> {
        self.job.commit().map_err(|_| SAVE_CANCELLED.into())
    }
}

/// The error a cancelled save worker returns.
const SAVE_CANCELLED: &str = "cancelled";

/// A save running in the background: what to record once the file is written.
#[derive(Clone, Debug)]
pub struct SaveJob {
    pub job: JobId,
    pub doc: DocId,
    /// The document's revision when the save started (the job locks it against edits).
    pub revision: u64,
    pub path: String,
    /// A copy leaves the document's path and unsaved state alone.
    pub copy: bool,
    /// Whether it writes a PSD's real merged image ([`PhotocraftApp::note_merged_image`]).
    merged_image: bool,
    /// An automation save records without firing user-configured hooks.
    pub automation: bool,
    /// Where an automation save's file is on disk, recorded instead of `path` (its request path,
    /// relative to the write root as it was when the save started; #21863). Resolved then
    /// ([`PhotocraftApp::saved_automation`]): `None` for a user's save, or a file with no location.
    pub location: Option<String>,
    /// The file the save writes, resolved when it started ([`file_written`]): a later save is
    /// compared with this, not with `location` resolved again, which a retargeted link in the write
    /// root's spelling would point elsewhere.
    written: Option<std::path::PathBuf>,
    pub state: Arc<SaveState>,
    /// The job has ended (cancelled, say) but its worker may still be running: kept until it
    /// returns, so quitting and another save to the same file wait for it.
    pub ended: bool,
    /// Started with Save in Background off: the app waits for it under the blocking progress overlay
    /// (see [`foreground_save`]).
    pub foreground: bool,
    /// A Close requested while this save was running, with the active document and tool it found. Only a successful
    /// write resumes it.
    close_when_saved: Option<crate::discard_ui::CloseOrigin>,
}

/// The shell's job bookkeeping.
#[derive(Default)]
pub struct JobsUi {
    /// Background opens, in tab order.
    pub opens: Vec<OpenTab>,
    /// Supplied RAW buffers kept until their background open jobs finish (#12415).
    pub(crate) open_bytes: std::collections::HashMap<JobId, Arc<Vec<u8>>>,
    /// Sets of files opened together that still have members opening (see [`OpenOrder`]).
    pub(crate) batches: Vec<OpenBatch>,
    /// Batch file opens refused at the background job limit, in the order given: started as
    /// running jobs end instead of failing (#23908).
    pub(crate) pending_opens: std::collections::VecDeque<PendingOpen>,
    /// The tabs and the active one as a finished open left them just before its "Open Document" scripts ran
    /// ([`note_open_focus`]), for [`keep_last_active`] to tell the focus a closed tab leaves from a tab a script chose.
    open_focus: Option<OpenFocus>,
    /// The id of the next set.
    next_batch: u64,
    /// Identity of the next per-file failure alert (never a document/save identity).
    next_open_failure: u64,
    /// Background saves.
    pub saves: Vec<SaveJob>,
    /// The window was asked to close while a save was writing: close it once none is left.
    pub close_after_saves: bool,
    /// The open tab shown in the canvas area instead of the active document.
    pub focus: Option<JobId>,
    /// The job the latest [`run`] started (the control channel waits on it).
    pub(crate) last_started: Option<JobId>,
    /// The file being placed in the background, if any. One at a time: files dropped meanwhile
    /// wait in the app's drop queue.
    pub place: Option<PlaceJob>,
    /// Content-Aware Fill settings waiting for their background fill: remembered when it is applied (#14254).
    pub(crate) caf_settings: Vec<(JobId, Value)>,
    /// The Paste dialog's answers waiting for their background smart object paste: remembered when it lands
    /// (`paste_vector_ui::on_job_event`, #11158).
    pub(crate) paste_choices: Vec<(JobId, craft::ui::patterns::form_dialogs::ParamResult)>,
    /// The Preview box of a confirmed Diffuse dialog waiting for its background run: stored when the run is applied (#29475).
    /// Each carries the number of its confirmation (see `diffuse_confirmed`).
    pub(crate) diffuse_previews: Vec<(JobId, bool, u64)>,
    /// How many Diffuse dialogs were confirmed, which numbers each confirmation in the order of the OKs.
    pub(crate) diffuse_confirmed: u64,
    /// The number of the confirmation whose box is stored: an earlier one that ends later does not replace it.
    pub(crate) diffuse_stored: u64,
    /// Ticked "Don't show again" boxes waiting for their background command: the preference is kept when the job is
    /// done, and forgotten when it fails or is cancelled.
    pub(crate) skip_when_done: Vec<(JobId, &'static str)>,
    /// The background copies picked in the app: an empty selected area opens an alert when they end (#29664).
    pub(crate) alerting_copies: Vec<JobId>,
    /// The Data Sets as Files runs waiting for their background exports (#13768), one per job: each asks about a
    /// missing image when its own job ends.
    pub(crate) data_sets: Vec<(JobId, crate::view_cmds::dialogs::DataSetsRun)>,
    /// Channel loads started in the Channels panel: they warn when nothing ends up more than half selected (#29168),
    /// if their document is still the one shown.
    pub(crate) panel_channel_loads: Vec<JobId>,
    /// The Contact Sheet II runs started in its dialog, with the values the dialog keeps once one has succeeded.
    pub(crate) contact_sheets: Vec<(JobId, crate::dialogs::contact_sheet_ui::Kept)>,
    /// Background brush imports (`brush.presets.importAbr`) that started from a file drop: they report in the status
    /// bar but leave the panels alone. Taken when the job ends, however it ends.
    pub(crate) dropped_brush_imports: Vec<JobId>,
    /// Interactive Batch output folders awaiting the jobs that were given those destinations.
    pub(crate) batch_folder_jobs: Vec<(JobId, craft::ui::patterns::form_dialogs::FieldValue)>,
    /// Opened Files can pause for an error decision without creating a worker job.
    pub(crate) opened_batch_folder: Option<craft::ui::patterns::form_dialogs::FieldValue>,
    /// Reveals of what a job added to a document that was not in view when it landed, until that
    /// document is shown (see [`file_unseen`]).
    unseen: Vec<UnseenReveal>,
}

/// What the Layers and History panels scroll to once document `doc` is shown.
struct UnseenReveal {
    doc: photocraft_doc::DocId,
    layer: Option<photocraft_doc::LayerId>,
    history: Option<craft::ui::patterns::panels::HistoryKey>,
}

impl UnseenReveal {
    /// The entry for `doc`, made when there is none.
    fn of(unseen: &mut Vec<UnseenReveal>, doc: photocraft_doc::DocId) -> &mut UnseenReveal {
        let index = unseen.iter().position(|u| u.doc == doc).unwrap_or_else(|| {
            unseen.push(UnseenReveal { doc, layer: None, history: None });
            unseen.len() - 1
        });
        &mut unseen[index]
    }
}

/// A job that ended in a document other than the one in view filed no reveal (both marks describe
/// the active document), and showing the document files none either: keep what the job added
/// for the document until it is shown ([`show_unseen`]).
fn file_unseen(
    app: &mut PhotocraftApp,
    layers: Vec<(photocraft_doc::DocId, photocraft_doc::LayerId)>,
    rows: Vec<(photocraft_doc::DocId, craft::ui::patterns::panels::HistoryKey)>,
) {
    for (doc, layer) in layers {
        UnseenReveal::of(&mut app.jobs.unseen, doc).layer = Some(layer);
    }
    for (doc, key) in rows {
        UnseenReveal::of(&mut app.jobs.unseen, doc).history = Some(key);
    }
}

/// File the reveals kept for the document now in view, as a command that ran in it would have;
/// forget those of documents that are closed.
fn show_unseen(app: &mut PhotocraftApp) {
    if app.jobs.unseen.is_empty() {
        return;
    }
    let open: Vec<_> = app.session.documents().iter().map(|st| st.doc.id).collect();
    app.jobs.unseen.retain(|u| open.contains(&u.doc));
    let Some(shown) = app.session.active().map(|st| st.doc.id) else { return };
    let Some(index) = app.jobs.unseen.iter().position(|u| u.doc == shown) else { return };
    let unseen = app.jobs.unseen.remove(index);
    // A reveal a command filed this frame (a control request runs before the job tick) is the
    // newer one and stays; what was kept may be stale by now (Undo removed the layer or moved
    // the row to redo), and then it is dropped.
    if let Some(layer) = unseen.layer
        && app.pending_reveal.is_none()
        && app.session.active().is_some_and(|st| st.doc.layer(layer).is_some())
    {
        app.pending_reveal = Some((layer, craft::layers::ui::panel::Groups::Open));
    }
    if let Some(key) = unseen.history
        && app.ui.history_reveal.is_none()
        && crate::panels::history::selected_snapshot(app).is_none()
        && crate::panels::history::current_key(app).as_ref() == Some(&key)
    {
        app.ui.history_reveal = Some(key);
    }
}

impl JobsUi {
    /// Forget that job `id` was a brush import started from a file drop; true when it was one.
    pub(crate) fn take_dropped_brush_import(&mut self, id: JobId) -> bool {
        let before = self.dropped_brush_imports.len();
        self.dropped_brush_imports.retain(|job| *job != id);
        self.dropped_brush_imports.len() < before
    }
}

/// A fresh identity for one failed file. Kept with the window's open bookkeeping, not persisted.
pub(crate) fn open_failure_id(app: &mut PhotocraftApp) -> craft::ui::dialog::DialogId {
    let serial = app.jobs.next_open_failure;
    app.jobs.next_open_failure = serial.wrapping_add(1);
    craft::ui::dialog::dialog_id(("file-open-failure", serial))
}

/// Run command `id`: in the background when background jobs are on and the command is a job
/// (the result is then `{"job": id, "pending": true}` and the edit lands when [`tick`] applies
/// it), else synchronously like [`photocraft_engine::Session::execute`].
pub fn run(app: &mut PhotocraftApp, id: &str, params: Value) -> Result<Value, String> {
    run_typed(app, id, params).map_err(|error| error.to_string())
}

pub(crate) fn run_typed(app: &mut PhotocraftApp, id: &str, params: Value) -> photocraft_engine::Result<Value> {
    if app.session.job_conflict_reason(id).is_some() {
        settle_healing(app);
    }
    // Only the person's desktop Batch may park on a failed input and wait for the question:
    // this frame loop answers it. The run's origin disarms it: `engine.execute` and action
    // playback set `programmatic_playback`, a control-channel menu click `control_invoked`,
    // and a dialog answer from the control channel or synthetic input `automation_input`.
    // Those keep Stop For Errors ending at the first failure (#13667).
    if id == "file.automate.batch" {
        app.session.set_batch_failure_questions(app.background_jobs && !app.programmatic_playback && !app.automation_input && !app.control_invoked);
    }
    // A synchronous script calls Session::execute for its nested queries, bypassing the shell's
    // top-level type.info adapter. Carry only this live worker's query target, never its edit target.
    let query_worker = (id == "file.scripts.browse")
        .then(|| crate::type_tool::active_edit(app).filter(|edit| edit.mask).map(|edit| photocraft_doc::LayerId(edit.layer)))
        .flatten();
    // A place is also a job where there are no threads (the web build): the session steps it a
    // slice per frame, and every other command stays synchronous there.
    let place = matches!(id, "file.placeEmbedded" | "file.placeLinked") && place_in_background(app);
    if !app.background_jobs && !place {
        return match query_worker {
            Some(worker) => app.session.with_type_info_target(worker, |session| session.execute(id, params)),
            None => app.session.execute(id, params),
        };
    }
    let started = match query_worker {
        Some(worker) => app.session.with_type_info_target(worker, |session| session.start(id, params)),
        None => app.session.start(id, params),
    };
    // A Batch the engine refused, or ran without a worker, never consumed the opt-in: drop it
    // here so a later Batch from another route cannot park on a question no one answers.
    app.session.set_batch_failure_questions(false);
    match started? {
        Started::Done(v) => Ok(v),
        Started::Job(job) => {
            app.jobs.last_started = Some(job);
            // The status bar's progress readout names the job; clear any old message.
            app.ui.status.clear();
            app.ui.status_error = false;
            Ok(json!({"job": job.0, "pending": true}))
        }
    }
}

/// The background job a command's reply (from [`run`]) says is still running.
pub(crate) fn pending_job(reply: &Value) -> Option<JobId> {
    (reply.get("pending") == Some(&Value::Bool(true))).then(|| reply.get("job").and_then(Value::as_u64).map(JobId)).flatten()
}

/// Is a place a job? With worker threads (`background_jobs`), or where the session has none and
/// steps the place itself a slice per frame (`cooperative_jobs`, the web build). Every other
/// command goes by `background_jobs` alone: threads are what save, print and the rest need.
pub(crate) fn place_in_background(app: &PhotocraftApp) -> bool {
    app.background_jobs || app.session.cooperative_jobs()
}

/// Place a file's bytes in the background (File › Place for a file with no path to read, a dropped
/// file read by the browser): like [`run`] for `file.placeEmbedded`, the result is
/// `{"job": id, "pending": true}` and the layer lands when [`tick`] applies the job. `linked`
/// makes it Place Linked to that path. Hand the result to [`track_place`].
pub(crate) fn start_place_bytes(app: &mut PhotocraftApp, name: &str, bytes: Vec<u8>, linked: Option<String>, params: &Value) -> Result<Value, String> {
    if app.jobs.place.is_some() {
        return Err(tl!("A file is still being placed; try again when it has finished.").into());
    }
    match app.session.start_place_bytes(name, bytes, linked, params.clone()).map_err(|e| e.to_string())? {
        Started::Done(v) => Ok(v),
        Started::Job(job) => {
            app.jobs.last_started = Some(job);
            // The status bar's progress readout names the job; clear any old message.
            app.ui.status.clear();
            app.ui.status_error = false;
            Ok(json!({"job": job.0, "pending": true}))
        }
    }
}

/// Follow the place that `started` (the result of [`run`] or [`start_place_bytes`] for the file
/// `name`) began in the background: when it lands, Free Transform starts on its layer and the
/// next dropped file is placed (see `on_event`). False when it already ran (nothing to follow).
pub(crate) fn track_place(app: &mut PhotocraftApp, name: &str, started: &Value) -> bool {
    let job = started.get("pending").and_then(Value::as_bool).filter(|pending| *pending).and_then(|_| started.get("job")?.as_u64());
    let (Some(job), Some(doc)) = (job, app.session.active().map(|st| st.doc.id)) else {
        return false;
    };
    app.jobs.place = Some(PlaceJob { job: JobId(job), name: crate::file_open::display_name(name), doc });
    true
}

/// A background place ended: start Free Transform on the layer it made, or report why not, then
/// go on with the files dropped meanwhile.
fn finish_place(app: &mut PhotocraftApp, ctx: &egui::Context, place: PlaceJob, outcome: JobOutcome) {
    app.sync_views();
    match outcome {
        JobOutcome::Done(result) => {
            notices::io_result_warnings(app, &result, &place.name);
            // The tab can change while the file is placed: the box opens only on the document it
            // was placed in, and never over another one. An image placed into a frame has none.
            if app.ui.transform.is_none()
                && result.get("frame").and_then(Value::as_u64).is_none()
                && app.session.active().is_some_and(|st| st.doc.id == place.doc)
                && let Err(e) = crate::transform_tool::begin_placed(app, ctx)
            {
                app.ui.status = e;
            }
        }
        JobOutcome::Failed(err) => app.place_failed(&place.name, &err),
        JobOutcome::Cancelled if app.session.documents().iter().any(|st| st.doc.id == place.doc) => {
            app.ui.status = crate::i18n::fmt(tl!("Cancelled placing {name}"), &[("name", &place.name)]);
            app.ui.status_error = false;
        }
        JobOutcome::Cancelled => {}
    }
    app.place_next_dropped(ctx);
}

/// Open a file in the background: a tab appears at once and shows the progress; the document
/// replaces it when decoded. `path` is remembered for File › Save and Open Recent. `slot` (a file
/// dropped on the tabs) and `order` (its place in a set opened together) survive an inline
/// completion, a memory prompt and the open itself, so the tab lands where it belongs either way.
pub fn start_open(
    app: &mut PhotocraftApp,
    name: &str,
    path: Option<String>,
    source: OpenSource,
    slot: Option<usize>,
    order: Option<OpenOrder>,
) -> Result<(), String> {
    start_open_guessed(app, name, path, source, slot, order, None)
}

/// [`start_open`] for a file that was queued behind the job limit: `guess` is the answer already asked for it then,
/// which the open keeps instead of reading the file again.
pub(crate) fn start_open_guessed(
    app: &mut PhotocraftApp,
    name: &str,
    path: Option<String>,
    source: OpenSource,
    slot: Option<usize>,
    order: Option<OpenOrder>,
    guess: Option<RawGuess>,
) -> Result<(), String> {
    let source_name = name;
    let name = &app.open_name(source_name);
    let error_source = (path.is_none() && name.as_str() != source_name).then(|| source_name.to_string());
    app.sync_document_snap();
    app.sync_document_show();
    // Keep the admitted RAW bytes even if the preset changes while the job runs.
    // A supplied path may already name a different photo when the job finishes.
    let bytes_are_raw = matches!(&source, OpenSource::Bytes(b) if photocraft_io::raw::is_raw(b));
    let kept = match &source {
        OpenSource::Bytes(b) if bytes_are_raw => Some(b.clone()),
        _ => None,
    };
    let source_path = match &source {
        OpenSource::Path(p) => Some(p.clone()),
        OpenSource::Bytes(_) => None,
    };
    match app.session.start_open_for_user_with_background(name, source, app.background_jobs).map_err(|e| e.to_string())? {
        // Inline (wasm, or background jobs off): finish now, like a background open that ended at
        // once. A preflight keeps the slot and set order in its memory prompt.
        Started::Done(v) => finish_open_bytes(app, name, path.as_deref(), error_source.as_deref(), slot, order, OpenCompletion { value: &v, bytes: kept }),
        Started::Job(job) => {
            if let Some(kept) = kept {
                app.jobs.open_bytes.insert(job, kept);
            }
            // A path is guessed once the engine took the job, so a refusal at the job limit reads nothing.
            let may_be_raw = match source_path {
                Some(p) => match guess {
                    // The open has its job now: a queued TIFF may be read whole, once a raw waits on the answer.
                    Some(guess) => {
                        guess.start_whole_read();
                        guess
                    }
                    // Read whole only once RAW Develop has a raw waiting (`RawGuess::ask`), so a plain TIFF opened
                    // with nothing on the shelf is not read a second time.
                    None => RawGuess::of_path(&p),
                },
                None if bytes_are_raw => RawGuess::maybe_raw(),
                None => RawGuess::not_raw(),
            };
            track_open(app, OpenTab { job, name: name.to_string(), path, error_source, slot, order, may_be_raw });
            Ok(())
        }
    }
}

/// A file opening in the background gets its tab: focused, with the status line naming it.
fn track_open(app: &mut PhotocraftApp, tab: OpenTab) {
    app.ui.status = crate::i18n::fmt(tl!("Opening {name}…"), &[("name", &tab.name)]);
    app.jobs.focus = Some(tab.job);
    app.jobs.opens.push(tab);
    app.ui.chrome.home = None;
    app.ui.status_error = false;
}

/// File › Open as Smart Object… for one file: `file.openAsSmartObject` as a tracked open job, so
/// the result goes through File › Open's completion ([`finish_open`]: the profile prompt, the
/// Camera Raw open dialog for a raw, the import warnings). The document is untitled, so
/// Open Recent is untouched. Inline (background jobs off, or the web) it finishes at once.
pub(crate) fn start_open_as_smart_object(app: &mut PhotocraftApp, path: &str, order: Option<OpenOrder>) -> Result<(), String> {
    let name = crate::file_open::display_name(path);
    // `confirmDamage`: a damaged PSD waits for the user's answer, as in File › Open.
    let params = json!({"path": path, "confirmDamage": true});
    let started = if app.background_jobs {
        app.session.start("file.openAsSmartObject", params).map_err(|e| e.to_string())?
    } else {
        Started::Done(app.session.execute("file.openAsSmartObject", params).map_err(|e| e.to_string())?)
    };
    match started {
        Started::Done(v) => finish_open(app, &name, None, Some(path), &v, None, order),
        Started::Job(job) => {
            track_open(app, OpenTab { job, name, path: None, error_source: Some(path.to_string()), slot: None, order, may_be_raw: RawGuess::not_raw() });
            Ok(())
        }
    }
}

/// Start a set of files opened together: the `batch` of their [`OpenOrder`]s. Its tabs follow the
/// documents and opens already there. Call [`end_batch`] once every member has been started.
pub(crate) fn begin_batch(app: &mut PhotocraftApp) -> u64 {
    let base = app.session.documents().len() + app.jobs.opens.len();
    let id = app.jobs.next_batch;
    app.jobs.next_batch = app.jobs.next_batch.wrapping_add(1);
    app.jobs.batches.push(OpenBatch { id, base, drop: None, opened: Vec::new(), raw_held: false, failures: Vec::new() });
    id
}

/// Start a set dropped at the tab `slot` that may wait for one or more SVG size dialogs: its tabs go between the
/// neighbours the drop had, however the tabs around them change meanwhile (#8910). Call [`end_batch`] once every
/// member has been started.
pub(crate) fn begin_drop_batch(app: &mut PhotocraftApp, slot: usize) -> u64 {
    let docs = app.session.documents();
    let drop = DropAnchor { left: docs.iter().take(slot).map(|d| d.doc.id).collect(), right: docs.get(slot).map(|d| d.doc.id) };
    let id = begin_batch(app);
    if let Some(batch) = app.jobs.batches.iter_mut().find(|b| b.id == id) {
        batch.drop = Some(drop);
    }
    id
}

/// Forgets every set except the `keep` ones (a cancelled request ends the sets it started, but not those an Open SVG
/// dialog still waits on), dropping their failure messages.
pub(crate) fn keep_batches(app: &mut PhotocraftApp, keep: &[u64]) {
    app.jobs.batches.retain(|b| keep.contains(&b.id));
}

/// Record one member's failure message on its set, for the grouped alert at [`end_batch`].
/// False when the set is no longer tracked (its alert has already shown or needs none).
pub(crate) fn note_batch_failure(app: &mut PhotocraftApp, order: OpenOrder, msg: String) -> bool {
    let Some(batch) = app.jobs.batches.iter_mut().find(|b| b.id == order.batch) else { return false };
    batch.failures.push(msg);
    true
}

/// A member of a set opened at once (not in the background): its document is in place at the
/// end, so later members go after it.
#[cfg(test)]
pub(crate) fn opened_in_order(app: &mut PhotocraftApp, order: OpenOrder, document: DocId) {
    let opening = app.session.tracked(document).map(|st| st.opening);
    if let Some(batch) = app.jobs.batches.iter_mut().find(|b| b.id == order.batch) {
        batch.opened.push(OpenMember { seq: order.seq, document, opening });
    }
}

/// The sets that still have a member opening, waiting on its prompt (memory, profile or damage), waiting for a
/// prompt to clear, or queued behind the background job limit.
fn waiting_batches(app: &PhotocraftApp) -> Vec<u64> {
    let held = app.held_memory_prompts.iter().filter_map(|m| m.order.map(|o| o.batch)).chain(app.held_opens.iter().filter_map(|h| h.order.map(|o| o.batch)));
    let queued = app.jobs.pending_opens.iter().filter_map(|p| p.order.map(|o| o.batch));
    let opening = app.jobs.opens.iter().filter_map(|o| o.order.map(|o| o.batch));
    // An SVG's size being read, or its dialog open, keeps its set too (#8910).
    held.chain(queued).chain(opening).chain(crate::svg_open_ui::waiting_batches(app)).collect()
}

/// Whether a member of `batch` is a raw the open-time Camera Raw dialog still has: on its filmstrip, shown, or
/// being developed by its Open.
fn batch_in_camera_raw(app: &PhotocraftApp, batch: &OpenBatch) -> bool {
    batch.opened.iter().any(|m| crate::camera_raw_ui::holds_open_raw(app, m.document))
}

/// Every member of the set has been started: forget it unless some are still opening, waiting on
/// their prompt (memory, profile or damage), waiting for a prompt to clear, queued behind the
/// background job limit, or a raw Camera Raw's open-time dialog still has: that dialog makes the raw
/// active when it opens and when it finishes, so [`settle_raw_batches`] ends such a set after it. A finished
/// set's failures show as one grouped alert, not one modal per file (#23908).
pub(crate) fn end_batch(app: &mut PhotocraftApp) {
    let waiting = waiting_batches(app);
    let mut batches = std::mem::take(&mut app.jobs.batches);
    for batch in &mut batches {
        batch.raw_held |= batch_in_camera_raw(app, batch);
    }
    let (keep, done): (Vec<OpenBatch>, Vec<OpenBatch>) = batches.into_iter().partition(|b| waiting.contains(&b.id) || batch_in_camera_raw(app, b));
    app.jobs.batches = keep;
    for batch in done {
        app.show_open_failure_alerts(batch.failures);
    }
}

/// Camera Raw's open-time dialog is done with the raws of a set (opened, developed or cancelled): the set's last
/// pick that is still open becomes active again when the dialog moved the focus to one of the set's documents, then
/// the set ends ([`end_batch`]). Called as the dialog's results are taken, every frame.
pub(crate) fn settle_raw_batches(app: &mut PhotocraftApp) {
    if app.jobs.batches.is_empty() {
        return;
    }
    let waiting = waiting_batches(app);
    let ready: Vec<u64> = app.jobs.batches.iter().filter(|b| b.raw_held && !waiting.contains(&b.id) && !batch_in_camera_raw(app, b)).map(|b| b.id).collect();
    if ready.is_empty() {
        return;
    }
    for id in ready {
        restore_last_pick(app, id);
    }
    end_batch(app);
}

/// The tab of a member of a set, while it is still open.
fn member_tab(app: &PhotocraftApp, m: &OpenMember) -> Option<usize> {
    app.session.documents().iter().position(|st| st.doc.id == m.document && Some(st.opening) == m.opening)
}

/// Makes the last pick of set `batch` that is still open the active document, when the active one is another
/// document of the set.
fn restore_last_pick(app: &mut PhotocraftApp, batch: u64) {
    let Some(batch) = app.jobs.batches.iter().find(|b| b.id == batch) else { return };
    let Some(active) = app.session.active_index() else { return };
    let last = batch.opened.iter().filter_map(|m| Some((m.seq, member_tab(app, m)?))).max_by_key(|(seq, _)| *seq);
    let in_set = batch.opened.iter().any(|m| member_tab(app, m) == Some(active));
    if let Some((_, index)) = last
        && in_set
        && index != active
    {
        app.session.set_active(index);
        app.sync_views();
    }
}

/// A member of a set has opened ([`after_open`]): the set's last member still open becomes the active
/// document, so a member that finishes after a later one does not take over from it. Members whose tab has
/// been closed no longer count, whether or not another open has since reused the document's id. A tab the
/// "Open Document" scripts went to stays: focus moves only from the member that just opened or, when its
/// tab is gone, from another member of the set, and only when the focus is where closing that tab alone leaves it
/// ([`note_open_focus`]): a script that closed it and then chose a tab keeps its choice.
pub(crate) fn keep_last_active(app: &mut PhotocraftApp, order: Option<OpenOrder>) {
    let focus = app.jobs.open_focus.take();
    let Some(order) = order else { return };
    let Some(batch) = app.jobs.batches.iter().find(|b| b.id == order.batch) else { return };
    let Some(active) = app.session.active_index() else { return };
    // A member's tab, while it is still open.
    let tab = |m: &OpenMember| app.session.documents().iter().position(|st| st.doc.id == m.document && Some(st.opening) == m.opening);
    let from_the_set = match batch.opened.iter().find(|m| m.seq == order.seq).and_then(tab) {
        Some(own) => own == active,
        None => {
            let documents: Vec<DocId> = app.session.documents().iter().map(|st| st.doc.id).collect();
            let fell_to = focus.and_then(|f| f.after_closing_active(&documents));
            fell_to == documents.get(active).copied() && batch.opened.iter().any(|m| tab(m) == Some(active))
        }
    };
    let last = batch.opened.iter().filter_map(|m| Some((m.seq, tab(m)?))).max_by_key(|(seq, _)| *seq);
    if let Some((_, index)) = last
        && from_the_set
        && index != active
    {
        app.session.set_active(index);
        app.sync_views();
    }
}

/// Remember the tabs and the active one, just before the "Open Document" scripts of a finished open run, for
/// [`keep_last_active`].
pub(crate) fn note_open_focus(app: &mut PhotocraftApp) {
    app.jobs.open_focus = app.session.active_index().map(|active| OpenFocus {
        documents: app.session.documents().iter().map(|st| st.doc.id).collect(),
        active,
        falls_to: app.session.active_after_closing(active),
    });
}

/// The tab position for a member of a set that just opened: next to the nearest member still open (after the one
/// before it, else before the one after it), so the set reads in order whichever order the opens finish in and
/// whichever tabs were closed meanwhile; the set's first tab position when no member is open. The session's
/// opening order gets the set's order too: Ctrl+Tab and the Window menu's numbers follow it (#27775).
fn batch_slot(app: &mut PhotocraftApp, document: DocId, order: OpenOrder) -> Option<usize> {
    let batch = app.jobs.batches.iter_mut().find(|b| b.id == order.batch)?;
    // The tabs as they are now, without the arriving document: closing or moving a tab since the set started has
    // moved the members with it, so the slot is read next to the nearest member still open, after one before it,
    // else before one after it. The set's first tab position holds only while no member is open.
    let tabs: Vec<(DocId, Opening)> = app.session.documents().iter().filter(|st| st.doc.id != document).map(|st| (st.doc.id, st.opening)).collect();
    let at = |document: DocId| tabs.iter().position(|(id, _)| *id == document);
    let tab = |m: &OpenMember| tabs.iter().position(|(id, opening)| *id == m.document && Some(*opening) == m.opening);
    let alive = || batch.opened.iter().filter_map(|m| Some((m.seq, tab(m)?)));
    let slot = alive()
        .filter(|(seq, _)| *seq < order.seq)
        .max_by_key(|(seq, _)| *seq)
        .map(|(_, at)| at + 1)
        .or_else(|| alive().filter(|(seq, _)| *seq > order.seq).min_by_key(|(seq, _)| *seq).map(|(_, at)| at))
        .unwrap_or_else(|| match &batch.drop {
            // A set dropped on the tabs starts after the nearest neighbour left of the drop that is still open.
            Some(drop) => drop.left.iter().rev().find_map(|id| at(*id)).map_or(0, |i| i + 1),
            None => batch.base.min(tabs.len()),
        });
    // And never after the neighbour right of the drop.
    let slot = batch.drop.as_ref().and_then(|drop| drop.right.and_then(at)).map_or(slot, |right| slot.min(right));
    // Next to the nearest member still open: after one before it, else before one after it.
    let openings: std::collections::HashMap<DocId, Opening> = app.session.documents().iter().map(|st| (st.doc.id, st.opening)).collect();
    let places: std::collections::HashMap<Opening, usize> =
        app.session.document_opening_order().iter().filter(|id| **id != document).enumerate().filter_map(|(at, id)| Some((*openings.get(id)?, at))).collect();
    let open = || batch.opened.iter().filter_map(|m| Some((m.seq, *places.get(&m.opening?)?)));
    let before = open().filter(|(seq, _)| *seq < order.seq).max_by_key(|(seq, _)| *seq).map(|(_, at)| at + 1);
    let place = before.or_else(|| open().filter(|(seq, _)| *seq > order.seq).min_by_key(|(seq, _)| *seq).map(|(_, at)| at));
    batch.opened.push(OpenMember { seq: order.seq, document, opening: openings.get(&document).copied() });
    if let Some(place) = place {
        app.session.move_in_opening_order(document, place);
    }
    Some(slot)
}

/// A set's member `previous` was replaced by `document` (a re-developed raw): the members still
/// opening find their place next to the new one, and it still counts for the set's active document.
pub(crate) fn replaced_in_batch(app: &mut PhotocraftApp, previous: DocId, document: DocId) {
    let opening = app.session.tracked(document).map(|st| st.opening);
    for member in app.jobs.batches.iter_mut().flat_map(|b| &mut b.opened) {
        if member.document == previous {
            member.document = document;
            member.opening = opening;
        }
    }
}

/// Where a finished open puts the tab of its `document`: an explicit slot (a file dropped on the tabs) wins;
/// otherwise its place in a set opened together, if that set is still tracked.
pub(crate) fn tab_slot(app: &mut PhotocraftApp, document: DocId, slot: Option<usize>, order: Option<OpenOrder>) -> Option<usize> {
    let in_set = order.and_then(|o| batch_slot(app, document, o));
    slot.or(in_set)
}

/// A background open's result (`{document, warnings, color}`) for `tab`, already taken out of
/// [`JobsUi::opens`]: the document goes to the tab's slot, or to its place in its set. A memory
/// preflight keeps both in its prompt.
pub(crate) fn finish_open_tab(app: &mut PhotocraftApp, tab: &OpenTab, v: &Value) -> Result<(), String> {
    let kept = app.jobs.open_bytes.remove(&tab.job);
    finish_open_tab_with(app, tab, v, kept)
}

/// [`finish_open_tab`] with the tab's kept source bytes already taken out of [`JobsUi::open_bytes`].
fn finish_open_tab_with(app: &mut PhotocraftApp, tab: &OpenTab, v: &Value, kept: Option<Arc<Vec<u8>>>) -> Result<(), String> {
    let r = finish_open_bytes(app, &tab.name, tab.path.as_deref(), tab.error_source.as_deref(), tab.slot, tab.order, OpenCompletion { value: v, bytes: kept });
    end_batch(app);
    r
}

/// Save the active document to `path` in the background: `save` encodes and writes it on a
/// worker while the window keeps drawing and shows the progress dialog. The document is locked
/// until the job ends, which [`tick`] records like a synchronous save. `location`: an automation
/// save's file on disk ([`SaveJob::location`]). `Ok(None)`: started; `Ok(Some(..))`: it ran
/// inline (wasm) and is already recorded.
pub fn start_save(
    app: &mut PhotocraftApp,
    path: String,
    location: Option<String>,
    settings: ExportSettings,
    copy: bool,
    save: SaveFileFn,
    automation: bool,
) -> Result<Option<(String, Vec<String>)>, String> {
    start_save_typed(app, path, location, settings, copy, automation, move |doc, path, settings, ctl| {
        save(doc, path, settings, ctl).map_err(photocraft_engine::EngineError::Other)
    })
    .map_err(|error| error.to_string())
}

pub(crate) fn start_automation_save(
    app: &mut PhotocraftApp,
    path: String,
    location: Option<String>,
    settings: ExportSettings,
    copy: bool,
    save: crate::AutomationSaveFn,
) -> photocraft_engine::Result<Option<(String, Vec<String>)>> {
    start_save_typed(app, path, location, settings, copy, true, move |doc, path, settings, ctl| save(doc, path, settings, ctl))
}

/// The file a save to `path` writes, for [`save_running_to`]: an automation save's `location`, since its request
/// path is relative to the write root and the same text names another file in the working directory; otherwise
/// `path`, which the ambient writer resolves against the working directory. Symlinks, `..` and the working
/// directory are resolved, also for a file not written yet, so another spelling of the folder (a write root that
/// links to the working directory, say) names the same file. `None`: an automation save whose location is unknown.
fn file_written(path: &str, location: Option<&str>, automation: bool) -> Option<std::path::PathBuf> {
    let file = if automation { location? } else { path };
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(identity) = photocraft_engine::file_cmds::destination_identity(std::path::Path::new(file)) {
        return Some(identity);
    }
    Some(crate::file_open::absolute(file).into())
}

/// Why a write to `path` (an automation save's file also by its `location`) must wait: a running save writes
/// the same file. One writer per file, so an older snapshot can't land after a newer one; saves are compared by
/// the file they write, which a document an automation save recorded names by its location (#21863), a running
/// save by the file it resolved when it started. Without a location, the request paths are compared. Inline
/// writes ask too, as a recorded File › Save does while a background save runs.
pub(crate) fn save_running_to(app: &PhotocraftApp, path: &str, location: Option<&str>, automation: bool) -> Option<String> {
    let file = file_written(path, location, automation);
    let same = |s: &SaveJob| match (&file, &s.written) {
        (Some(file), Some(running)) => photocraft_engine::file_cmds::same_kept_destination(file, running),
        _ => s.path == path,
    };
    let name = crate::file_open::display_name(path);
    app.jobs.saves.iter().any(same).then(|| crate::i18n::fmt(tl!("A save to {name} is still running; try again when it finishes"), &[("name", &name)]))
}

fn start_save_typed(
    app: &mut PhotocraftApp,
    path: String,
    location: Option<String>,
    settings: ExportSettings,
    copy: bool,
    automation: bool,
    save: impl FnOnce(&photocraft_engine::doc::Document, &str, &ExportSettings, &SaveCtl) -> photocraft_engine::Result<Vec<String>> + Send + 'static,
) -> photocraft_engine::Result<Option<(String, Vec<String>)>> {
    use photocraft_engine::EngineError;
    use photocraft_engine::error::AutomationErrorCode;
    let st = app.session.active().ok_or_else(|| EngineError::Automation { code: AutomationErrorCode::NoDocument, message: "no document".into() })?;
    if let Some(j) = app.session.job_on(st.doc.id) {
        // The engine's wording for a command refused while a job runs.
        return Err(EngineError::Automation {
            code: AutomationErrorCode::CommandDisabled,
            message: format!("“{}” is still running on this document; wait for it to finish or cancel it (Esc)", j.label),
        });
    }
    crate::app::ensure_memory_to_save(&st.doc, &path, &settings)
        .map_err(|message| EngineError::Automation { code: AutomationErrorCode::BudgetExceeded, message })?;
    let name = crate::file_open::display_name(&path);
    if let Some(message) = save_running_to(app, &path, location.as_deref(), automation) {
        return Err(EngineError::Automation { code: AutomationErrorCode::CommandDisabled, message });
    }
    // The file keeps the Layer Mask Display Options the document shows, also inherited ones.
    app.own_mask_overlay();
    let st = app.session.active().ok_or_else(|| EngineError::Automation { code: AutomationErrorCode::NoDocument, message: "no document".into() })?;
    let (snapshot, doc, revision, previous) = (Arc::clone(&st.doc), st.doc.id, st.revision, st.saved_revision);
    let label = crate::i18n::fmt(tl!("Saving {name}"), &[("name", &name)]);
    let target = path.clone();
    let result_path = path.clone();
    // Judged from the snapshot the worker writes: the live document may change while it runs.
    let merged_image = PhotocraftApp::written_merged_image(&settings, &snapshot);
    let state = Arc::new(SaveState::default());
    let worker = Arc::clone(&state);
    #[cfg(not(target_arch = "wasm32"))]
    let file = location.clone().unwrap_or_else(|| path.clone());
    let started = app.session.start_job(
        SAVE_JOB,
        json!({"path": path}),
        &label,
        true,
        move |ctx| {
            let done = WorkerDone(worker);
            let ctl = SaveCtl { job: ctx.clone() };
            let written = save(&snapshot, &target, &settings, &ctl).map_err(|e| if ctl.check().is_err() { EngineError::Cancelled } else { e })?;
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(version) = crate::doc_watch::version_at(&file) {
                let _ = done.0.version.set(version);
            }
            drop(done);
            Ok(written)
        },
        move |_, warnings: Vec<String>| Ok(json!({"path": result_path, "warnings": warnings})),
    );
    match started? {
        Started::Done(v) => {
            let warnings = warnings_of(&v);
            app.note_merged_image(doc, &path, location.as_deref(), merged_image, copy, automation);
            if automation {
                app.saved_automation(doc, revision, &path, location.as_deref(), &warnings, copy);
            } else {
                app.saved(doc, crate::services::saved_revision_after_write(!app.services.write_unconfirmed, revision, previous), &path, &warnings, copy);
            }
            Ok(Some((path, warnings)))
        }
        Started::Job(job) => {
            // Preferences › File Handling › Save in Background, read when the save starts.
            let foreground = !app.session.prefs().file_handling.save_in_background;
            let written = file_written(&path, location.as_deref(), automation);
            app.jobs.saves.push(SaveJob {
                job,
                doc,
                revision,
                path,
                copy,
                merged_image,
                automation,
                location,
                written,
                state,
                ended: false,
                foreground,
                close_when_saved: None,
            });
            // Control and MCP requests wait on it, as for other jobs.
            app.jobs.last_started = Some(job);
            // The status bar's progress readout names the save; clear any old message.
            app.ui.status.clear();
            app.ui.status_error = false;
            Ok(None)
        }
    }
}

fn warnings_of(v: &Value) -> Vec<String> {
    v.get("warnings").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
}

/// Hold a tab's Close until its in-flight save succeeds. `origin` is what the request found; a Close already held keeps
/// its own.
pub(crate) fn close_when_saved(app: &mut PhotocraftApp, doc: DocId, origin: crate::discard_ui::CloseOrigin) -> bool {
    let Some(save) = app.jobs.saves.iter_mut().find(|s| s.doc == doc && !s.ended) else { return false };
    save.close_when_saved.get_or_insert(origin);
    true
}

/// A background save ended: record it, or report why not. The close prompt waiting on it moves
/// on, or asks again.
fn finish_save(app: &mut PhotocraftApp, ctx: &egui::Context, save: SaveJob, label: &str, outcome: JobOutcome) {
    match outcome {
        JobOutcome::Done(v) => {
            #[cfg(not(target_arch = "wasm32"))]
            app.doc_watch.wrote(save.state.version.get().copied());
            app.note_merged_image(save.doc, &save.path, save.location.as_deref(), save.merged_image, save.copy, save.automation);
            if save.automation {
                // The control session's write root stores the bytes, as for an inline automation save.
                app.saved_automation(save.doc, save.revision, &save.path, save.location.as_deref(), &warnings_of(&v), save.copy);
            } else {
                // A writer that can't confirm the bytes were stored leaves the document unsaved,
                // as an inline save does (#4962).
                let previous = app.session.documents().iter().find(|st| st.doc.id == save.doc).map_or(save.revision, |st| st.saved_revision);
                let revision = crate::services::saved_revision_after_write(!app.services.write_unconfirmed, save.revision, previous);
                app.saved(save.doc, revision, &save.path, &warnings_of(&v), save.copy);
            }
            #[cfg(not(target_arch = "wasm32"))]
            app.doc_watch.wrote(None);
            if !save.copy {
                crate::discard_ui::saved_document(app, ctx, save.doc);
            }
            if let Some(origin) = save.close_when_saved {
                crate::discard_ui::close_saved_document(app, ctx, save.doc, origin);
            }
        }
        JobOutcome::Failed(err) => {
            // Don't close the window over the error.
            app.jobs.close_after_saves = false;
            crate::dialogs::save_all::failed(app, save.doc, &err);
            notices::error(app, crate::i18n::fmt(tl!("Save failed: {error}"), &[("error", &err)]));
        }
        JobOutcome::Cancelled => {
            app.jobs.close_after_saves = false;
            app.ui.status = crate::i18n::fmt(tl!("Canceled {label}"), &[("label", label)]);
            app.ui.status_error = false;
        }
    }
    close_after_saves(app, ctx);
}

/// Forget saves whose job ended and whose worker has returned; repeat a held window close once
/// no save worker is left.
fn close_after_saves(app: &mut PhotocraftApp, ctx: &egui::Context) {
    app.jobs.saves.retain(|s| !(s.ended && s.state.finished()));
    if !app.saving() && !app.printing() && std::mem::take(&mut app.jobs.close_after_saves) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

/// Per frame: apply finished jobs and react to them, the History and Layers panels scrolling to what they changed;
/// keep frames coming while jobs run; Esc cancels the job in view.
pub fn tick(app: &mut PhotocraftApp, ctx: &egui::Context) {
    // The active document can have changed since the frame began. Finished
    // opens inherit its Snap state at the point they attach.
    app.sync_document_snap();
    app.sync_document_show();
    let revealed = crate::layer_reveal::mark(app);
    let history = crate::panels::history::mark(app);
    // A background job is journaled as it ends, after `run` returned: remember its values here (#29517, #27720).
    let journal_from = app.session.journal.len();
    let layers_before = crate::layer_reveal::marks_all(app);
    let rows_before = crate::panels::history::marks_all(app);
    if pressed(ctx) {
        settle_healing(app);
    }
    // An SVG whose file changed under the Open SVG dialog is read again, once the dialog has refused its OK.
    crate::svg_open_ui::remeasure(app);
    let ended = app.session.poll_jobs();
    // A finishing step's script event (Print) may have picked a preset: it applies to the tool active now, before
    // handling the events changes anything.
    app.apply_picked_preset_captures();
    crate::filter_dialog::remember_runs(app, journal_from);
    let any_ended = !ended.is_empty();
    on_events(app, ctx, ended);
    // Only then: filing a layer reveal also uses up a pending Move tool pick.
    if any_ended {
        crate::layer_reveal::file(app, revealed);
        crate::panels::history::file(app, history);
        // A job's document may be another than the one in view (the user switched while it ran).
        let layers = crate::layer_reveal::moved_unseen(app, &layers_before);
        let rows = crate::panels::history::moved_unseen(app, &rows_before);
        file_unseen(app, layers, rows);
    }
    show_unseen(app);
    // Jobs that just ended freed slots: queued batch opens start now (#23908).
    app.drain_pending_opens();
    app.poll_os_clipboard_export(ctx);
    // Quick jobs end before a progress bar is worth a pulse; a Batch shows its documents, not a bar.
    let progress = app.session.jobs().iter().any(|job| job.command != "file.automate.batch" && job.elapsed_ms >= DIALOG_DELAY_MS);
    crate::haptics::on_progress(app, progress);
    // A focused open tab that ended (or was cancelled elsewhere) gives way to the documents.
    if app.jobs.focus.is_some_and(|j| !app.jobs.opens.iter().any(|o| o.job == j)) {
        app.jobs.focus = app.jobs.opens.last().map(|o| o.job);
    }
    close_after_saves(app, ctx);
    if app.saving() || app.printing() {
        // Keep checking on a cancelled save's worker until it returns.
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    }
    if !keep_polling(app, ctx) {
        return;
    }
    let job = job_for_escape(app);
    escape(app, ctx, job);
}

/// The job Esc cancels in the main window: the one whose card says so, else the one in view.
pub(crate) fn job_for_escape(app: &PhotocraftApp) -> Option<JobInfo> {
    contact_sheet_card(app).or_else(|| job_in_view(app))
}

/// Esc in the running window cancels `job`, the one that window shows or whose document it shows. Once per frame: Escape is taken from the frame's input, so a second
/// pass finds none. While the Batch question is open Escape is its prompt's (it answers Stop), so it is left in the input.
pub(crate) fn escape(app: &mut PhotocraftApp, ctx: &egui::Context, job: Option<JobInfo>) {
    if let Some(job) = job
        && !craft::ui::runtime::focus::focused_rec(ctx).is_some_and(|r| r.stop.text)
        && !(job.command == "file.automate.batch" && app.session.batch_interrupt_waiting(job.id))
        && crate::window_keys::take_escape(ctx)
    {
        if job.command == "file.automate.batch" {
            app.session.request_batch_interrupt_job(job.id);
        } else {
            cancel(app, job.id);
        }
    }
}

/// Keep the event loop awake while a background document job exists.
///
/// Jobs can be started by a menu or dialog while the current frame is being drawn, after
/// [`tick`] has already run. Calling this from the shell after drawing avoids leaving such a job
/// unapplied on an otherwise idle event loop (notably Wayland): its document would remain locked,
/// making Undo and Redo appear unavailable.
pub fn keep_polling(app: &PhotocraftApp, ctx: &egui::Context) -> bool {
    if !app.jobs.pending_opens.is_empty() {
        // Queued opens wait for a free job slot; keep checking while they wait (#23908).
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
        return true;
    }
    if !app.session.has_jobs() {
        // A clip converting for the OS clipboard, started after `tick` (an inline Cut), would
        // otherwise wait for the next input to be handed over.
        if app.os_clip_export.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        return false;
    }
    // Animate progress and poll for results at display rate; the UI thread only draws.
    ctx.request_repaint_after(std::time::Duration::from_millis(16));
    true
}

/// The save the app is waiting on, while it runs: one started with Preferences › File Handling ›
/// Save in Background off (#6207). Like Photoshop's foreground save it blocks the app: the modal
/// progress dialog shows at once ([`dialog`]) and no shortcut or tool reaches the documents
/// until the file is written; anything after it (a close prompt, quitting) waits for it.
pub fn foreground_save(app: &PhotocraftApp) -> Option<JobInfo> {
    app.jobs.saves.iter().filter(|s| s.foreground && !s.ended).find_map(|s| app.session.job(s.job))
}

/// The job the user is looking at: a foreground save, the open tab in view, the active
/// document's job, or (for the status bar) the newest running job.
pub fn job_in_view(app: &PhotocraftApp) -> Option<JobInfo> {
    if let Some(j) = foreground_save(app) {
        return Some(j);
    }
    if let Some(j) = app.jobs.focus.and_then(|j| app.session.job(j)) {
        return Some(j);
    }
    app.session.active_job().or_else(|| app.session.jobs().pop())
}

/// Cancel job `id` (the status bar's ×, the dialog's Cancel, Esc, closing an opening tab).
pub fn cancel(app: &mut PhotocraftApp, id: JobId) -> bool {
    try_cancel(app, id).is_ok()
}

/// [`cancel`], saying why a job was left running.
pub fn try_cancel(app: &mut PhotocraftApp, id: JobId) -> Result<(), CancelRefused> {
    let label = app.session.job(id).map(|j| j.label);
    let r = app.session.try_cancel_job(id);
    // A save that has started replacing the file runs to the end: cancelling it now would leave
    // the file written but the document marked unsaved.
    if r == Err(CancelRefused::Committing) {
        app.ui.status = crate::i18n::fmt(tl!("{label} is writing the file and can no longer be canceled"), &[("label", label.as_deref().unwrap_or_default())]);
        app.ui.status_error = false;
    }
    if r.is_ok() {
        // The event (and its status text) arrives with the next poll; say so now as well.
        if let Some(l) = label {
            app.ui.status = crate::i18n::fmt(tl!("Canceled {label}"), &[("label", &l)]);
            app.ui.status_error = false;
        }
    }
    r
}

/// Commands that run as jobs only to keep the window drawing on a large document; they ran on
/// the UI thread before and stayed silent, so Beep When Done doesn't beep for them.
const QUIET_JOBS: &[&str] = &[
    "edit.copy",
    "edit.copyMerged",
    "select.loadSelection",
    "select.loadLuminosity",
    "image.imageSize",
    "image.mode.bits8",
    "image.mode.bits16",
    "image.mode.bits32",
    "image.mode.rgb",
    "image.mode.grayscale",
    "image.mode.cmyk",
    "image.mode.lab",
    "image.mode.indexedColor",
    "image.rotation.arbitrary",
    "image.adjustments.matchColor",
    "image.adjustments.replaceColor",
    "image.adjustments.shadowsHighlights",
    "image.adjustments.hdrToning",
    "image.applyImage",
    "image.calculations",
    "layer.layerStyle.createLayer",
    "paint.healingBrush",
    "paint.spotHealing",
];

/// The healing stroke still being computed for the active document. The stroke stays drawn on the
/// canvas and no window covers it; the next thing the user does waits for it ([`settle_healing`]).
pub(crate) fn healing_job(app: &PhotocraftApp) -> Option<JobId> {
    app.session.active_job().filter(|job| is_healing(&job.command)).map(|job| job.id)
}

fn is_healing(command: &str) -> bool {
    matches!(command, "paint.healingBrush" | "paint.spotHealing")
}

/// Waits for the healing stroke still being computed. People heal many spots in quick succession:
/// a job that refused the next stroke, as other jobs do, would lose it.
pub(crate) fn settle_healing(app: &mut PhotocraftApp) {
    if let Some(job) = healing_job(app) {
        // Its end, also a failure, reaches `on_event` with the next poll.
        let _ = app.session.wait_job(job);
    }
}

/// The healed pixels replace the stroke drawn while they were computed.
fn healing_ended(app: &mut PhotocraftApp, e: &JobEvent) {
    if !is_healing(&e.command) {
        return;
    }
    app.trail = None;
    app.live_stroke = None;
    if let JobOutcome::Done(result) = &e.outcome
        && e.command == "paint.healingBrush"
    {
        crate::retouch_ui::remember_clone_offset(app, result);
    }
}

/// Whether the user pressed something this frame that may act on the document. Escape cancels the job instead.
fn pressed(ctx: &egui::Context) -> bool {
    use egui::Event;
    ctx.input(|i| {
        i.events.iter().any(|e| match e {
            Event::PointerButton { pressed, .. } => *pressed,
            Event::Key { key, pressed, .. } => *pressed && *key != egui::Key::Escape,
            Event::Copy | Event::Cut | Event::Paste(_) => true,
            _ => false,
        })
    })
}

/// The same for the commands on every pixel of a layer or the picture: Image › Adjustments, Auto Tone, Auto Contrast,
/// Auto Color, Flatten Image, Merge Visible and Stamp Visible.
fn quiet_layer_or_adjustment(command: &str) -> bool {
    command.starts_with("image.adjustments.")
        || matches!(command, "image.autoTone" | "image.autoContrast" | "image.autoColor" | "layer.flattenImage" | "layer.mergeVisible" | "layer.stampVisible")
}

/// Whether `e` is a job that reports what it finished when stopped (Batch, Contact Sheet II, RAW Develop's Save Images)
/// ending with that report after a cancel: a stop the user asked for, not a finished operation.
fn stopped_with_report(e: &JobEvent) -> bool {
    matches!(e.command.as_str(), "file.automate.batch" | CONTACT_SHEET | photocraft_engine::file_cmds::RAW_SAVE_IMAGES)
        && matches!(&e.outcome, JobOutcome::Done(result) if result.get("cancelled").and_then(Value::as_bool) == Some(true))
}

/// Tells what the job `command` finished before it was stopped ([`stopped_with_report`]).
fn tell_stopped(app: &mut PhotocraftApp, command: &str, result: &Value) {
    match command {
        "file.automate.batch" => crate::dialogs::batch_result(app, result),
        CONTACT_SHEET => {
            // The sheets made so far are open.
            app.sync_views();
            crate::dialogs::contact_sheet_ui::landed(app, result);
        }
        _ => {}
    }
}

/// The weak-selection warning of a channel load that ran as a job, started by key or in the Channels panel.
fn warn_weak_landed_load(app: &mut PhotocraftApp, command: &str, result: &Value, from_panel: bool) {
    crate::shortcut_dispatch::warn_weak_channel_load(app, command, result);
    if from_panel {
        crate::shortcut_dispatch::warn_weak_load(app, result);
    }
}

/// Handles the job events of one poll. The session has applied all their results already, so a raw replaced by its
/// re-developed document is renamed in its set first: a member of the set that ended in the same poll finds it.
/// Finished RAW open-pipeline jobs also finish their conversions and history consolidation before any event in this
/// poll fires `openDocument` or `saveDocument` scripts that could edit the unlocked RAW.
pub(crate) fn on_events(app: &mut PhotocraftApp, ctx: &egui::Context, events: Vec<JobEvent>) {
    for e in &events {
        if let JobOutcome::Done(v) = &e.outcome {
            let id = |key: &str| v.get(key).and_then(Value::as_u64).map(DocId);
            if let (Some(previous), Some(document)) = (id("previous"), id("docId")) {
                replaced_in_batch(app, previous, document);
            }
        }
    }
    crate::camera_raw_ui::prepare_open_events(app, &events);
    for e in events {
        on_event(app, ctx, e);
    }
}

/// Keeps the values of the Contact Sheet II dialog that started the job of `e`, once it succeeded.
fn end_contact_sheet_job(app: &mut PhotocraftApp, ctx: &egui::Context, e: &JobEvent, stopped: bool) {
    let Some(index) = app.jobs.contact_sheets.iter().position(|(id, _)| *id == e.id) else { return };
    let (_, kept) = app.jobs.contact_sheets.remove(index);
    if matches!(e.outcome, JobOutcome::Done(_)) && !stopped {
        crate::dialogs::contact_sheet_ui::keep(app, ctx, kept);
    }
}

/// Ends a Batch folder job: the output folder of a completed one goes back into the dialog.
fn end_batch_folder_job(app: &mut PhotocraftApp, ctx: &egui::Context, e: &JobEvent) {
    if let Some(index) = app.jobs.batch_folder_jobs.iter().position(|(id, _)| *id == e.id) {
        let (_, output) = app.jobs.batch_folder_jobs.remove(index);
        if let JobOutcome::Done(reply) = &e.outcome
            && crate::filter_dialog::batch_output_completed(reply)
        {
            crate::filter_dialog::restore_batch_output(ctx, Some(output));
        }
    }
}

/// Preferences ▸ General ▸ Beep When Done (off by default): a finished operation beeps, like
/// the reference application's cue. Cancelling is the user's own action and stays silent.
fn beep_when_done(app: &PhotocraftApp, e: &JobEvent, cancelled_batch: bool) {
    if matches!(e.outcome, JobOutcome::Done(_))
        && !cancelled_batch
        && !QUIET_JOBS.contains(&e.command.as_str())
        && !quiet_layer_or_adjustment(&e.command)
        && !e.command.starts_with("channel.load.slot")
        && app.session.prefs().general.beep_when_done
        && let Some(beep) = app.services.beep
    {
        beep();
    }
}

/// The inline run's warning, which a job's immediate reply doesn't carry (`run_command`).
fn job_warnings(app: &mut PhotocraftApp, command: &str, result: &Value) {
    if command == "image.adjustments.gradientMap" {
        crate::notices::io_result_warnings(app, result, tl!("Gradient Map"));
    }
    if command == CONTACT_SHEET {
        crate::filter_dialog::report_file_errors(app, command, result);
        crate::dialogs::contact_sheet_ui::landed(app, result);
    }
}

/// Handles one finished job: optional completion beep, waiting control replies, and the
/// command-specific open, save, transform and recovery paths.
fn on_event(app: &mut PhotocraftApp, ctx: &egui::Context, e: JobEvent) {
    crate::adjust_preview::job_ended(app, e.id);
    let cancelled_batch = stopped_with_report(&e);
    end_batch_folder_job(app, ctx, &e);
    end_contact_sheet_job(app, ctx, &e, cancelled_batch);
    let loads = app.jobs.panel_channel_loads.len();
    app.jobs.panel_channel_loads.retain(|id| *id != e.id);
    let panel_channel_load = app.jobs.panel_channel_loads.len() < loads;
    // Taken however the import ended; only a finished one decides below whether Brushes is shown.
    let dropped_brush_import = app.jobs.take_dropped_brush_import(e.id);
    let copies = app.jobs.alerting_copies.len();
    app.jobs.alerting_copies.retain(|id| *id != e.id);
    let alerting_copy = app.jobs.alerting_copies.len() < copies;
    // Taken however the job ended; kept below only when it is done.
    let skip = app.jobs.skip_when_done.iter().position(|(id, _)| *id == e.id).map(|index| app.jobs.skip_when_done.remove(index).1);
    let skip = skip.filter(|_| matches!(e.outcome, JobOutcome::Done(_)));
    beep_when_done(app, &e, cancelled_batch);
    // Control requests waiting on this job; a cancelled batch reports the files it finished.
    #[cfg(not(target_arch = "wasm32"))]
    {
        use craft::automation::control::result_reply;
        use photocraft_engine::error::AutomationErrorCode;
        let mut reply = match &e.outcome {
            JobOutcome::Done(v) if cancelled_batch => json!({"ok": false, "error": "cancelled", "errorCode": AutomationErrorCode::Cancelled, "result": v}),
            JobOutcome::Done(v) => result_reply(Ok(v.clone())),
            JobOutcome::Failed(err) => json!({"ok": false, "error": err, "errorCode": AutomationErrorCode::InternalError}),
            JobOutcome::Cancelled => json!({"ok": false, "error": "cancelled", "errorCode": AutomationErrorCode::Cancelled}),
        };
        if let Some(error) = &e.error {
            error.insert_automation_fields(&mut reply);
        }
        app.reply_job(e.id, &reply);
    }
    if let JobOutcome::Done(reply) = &e.outcome
        && e.document == app.session.active().map(|st| st.doc.id)
    {
        app.target_added_filter_mask(&e.command, reply);
    }
    // A paced action playback waits for the job that applies the Remove strokes, and goes on after it.
    crate::actions::playback::removal_ended(app, e.id, matches!(e.outcome, JobOutcome::Done(_)));
    // A Free Transform commit's session ends with its job (then reported like any job).
    crate::transform_tool::on_job_event(app, &e);
    // A Vanishing Point commit's session comes back when its job fails or is cancelled.
    crate::vp_ui::on_job_event(app, &e);
    crate::caf_ui::on_job_event(app, &e);
    crate::paste_vector_ui::on_job_event(app, ctx, &e);
    crate::filter_dialog::on_diffuse_job_event(app, &e);
    crate::liquify_ui::on_job_event(app, &e);
    healing_ended(app, &e);
    if ended_elsewhere(app, &e) {
        return;
    }
    // An SVG's size, read before the Open SVG dialog (#8910).
    if crate::svg_open_ui::on_measure_event(app, &e) {
        return;
    }
    if app.jobs.place.as_ref().is_some_and(|p| p.job == e.id)
        && let Some(place) = app.jobs.place.take()
    {
        finish_place(app, ctx, place, e.outcome);
        return;
    }
    if e.command == SAVE_JOB
        && let Some(i) = app.jobs.saves.iter().position(|s| s.job == e.id)
    {
        // A cancelled save's worker may still be running: keep it counted until it returns.
        let save = if app.jobs.saves[i].state.finished() {
            app.jobs.saves.remove(i)
        } else {
            app.jobs.saves[i].ended = true;
            app.jobs.saves[i].clone()
        };
        finish_save(app, ctx, save, &e.label, e.outcome);
        return;
    }
    if e.command == OPEN_JOB || app.jobs.opens.iter().any(|o| o.job == e.id) {
        // Every end of the job frees its kept bytes, even when the tab is already gone (a cancelled
        // open prompt clears the tabs).
        let kept = app.jobs.open_bytes.remove(&e.id);
        let Some(i) = app.jobs.opens.iter().position(|o| o.job == e.id) else {
            return;
        };
        let tab = app.jobs.opens.remove(i);
        let source = tab.path.as_deref().or(tab.error_source.as_deref()).unwrap_or(&tab.name);
        match e.outcome {
            JobOutcome::Done(v) => {
                if let Err(err) = finish_open_tab_with(app, &tab, &v, kept) {
                    app.open_failed_in_batch(source, &err, tab.order);
                }
            }
            JobOutcome::Failed(err) => {
                // A template's worker name is Untitled-N, while its alert names the read source.
                let reason =
                    if tab.name != crate::file_open::display_name(source) { err.strip_prefix(&format!("{}: ", tab.name)).unwrap_or(&err) } else { &err };
                app.open_failed_in_batch(source, reason, tab.order);
            }
            JobOutcome::Cancelled => {
                app.ui.status = crate::i18n::fmt(tl!("Canceled opening {name}"), &[("name", &tab.name)]);
                app.ui.status_error = false;
            }
        }
        end_batch(app);
        return;
    }
    // A removal that wrote its fill to a new layer above a Smart Object explains that layer when the
    // job ends (#12555): the engine's result says which removal it was, which is the only thing the
    // interface can read after a background run.
    let smart_object_edits = matches!(&e.outcome, JobOutcome::Done(v) if e.command == "paint.remove" && crate::retouch_ui::removal_edits_a_smart_object(v));
    match e.outcome {
        JobOutcome::Done(_) if matches!(e.command.as_str(), "edit.copy" | "edit.copyMerged") => {
            // As for an inline copy: the clip is ours now, and goes to the OS clipboard.
            app.clip_external = false;
            app.export_os_clipboard();
            app.ui.status = e.label;
            app.ui.status_error = false;
        }
        JobOutcome::Done(v) if e.command == "brush.presets.importAbr" => {
            app.brush_import_landed(&v);
            let n = v.get("count").and_then(Value::as_u64).unwrap_or(0);
            let group = v.get("group").and_then(Value::as_str).unwrap_or_default();
            let imported = crate::i18n::fmt(
                &crate::i18n::trn(crate::i18n::current(), n, "Imported {n} brush from {group}", "Imported {n} brushes from {group}"),
                &[("group", group)],
            );
            app.ui.status = imported.clone();
            app.ui.status_error = false;
            crate::notices::io_result_warnings(app, &v, &imported);
            // The import's result is in the Brushes panel (unless dropped onto the app).
            let _ = (!dropped_brush_import).then(|| crate::panels::panel_docking::show_panel(app, "brushes", Some(true)));
        }
        JobOutcome::Done(ref result) if matches!(e.command.as_str(), "file.print" | "file.printOneCopy") => {
            app.sync_views();
            crate::file_ui::print_status(app, result);
        }
        JobOutcome::Done(ref result) if e.command == "select.loadSelection" || crate::shortcut_dispatch::loads_channel_by_key(&e.command) => {
            app.sync_views();
            // As for an inline selection command (#5597, #21684): a new selection shows its outline
            // even while View > Extras is off, if its document is still the one shown.
            // Not while an opening tab's progress is shown instead of the documents.
            let shown = e.document.is_some() && e.document == app.session.active().map(|st| st.doc.id) && app.jobs.focus.is_none();
            if shown && result.get("selected") == Some(&Value::Bool(true)) {
                app.reveal_selection_edges();
            }
            app.ui.status = e.label;
            app.ui.status_error = false;
            // The warning names no document, so it is only for the one still shown.
            if shown {
                warn_weak_landed_load(app, &e.command, result, panel_channel_load);
            }
        }
        JobOutcome::Done(ref result) if cancelled_batch => {
            tell_stopped(app, &e.command, result);
            app.ui.status = crate::i18n::fmt(tl!("Canceled {label}"), &[("label", &e.label)]);
            app.ui.status_error = false;
        }
        JobOutcome::Done(ref result) if e.command == "file.automate.batch" => {
            app.sync_views();
            app.ui.status = e.label;
            app.ui.status_error = false;
            crate::dialogs::batch_result(app, result);
        }
        JobOutcome::Done(ref result) => {
            app.sync_views();
            crate::view_cmds::dialogs::photomerge_landed(app, &e.command, result);
            app.ui.status = e.label;
            app.ui.status_error = false;
            job_warnings(app, &e.command, result);
            app.tell_side_results(&e.command, result);
        }
        JobOutcome::Failed(err) => {
            if matches!(e.command.as_str(), "file.print" | "file.printOneCopy") {
                app.jobs.close_after_saves = false;
            }
            app.sync_views();
            tell_failure(app, &e.label, &err, alerting_copy);
        }
        JobOutcome::Cancelled => {
            app.ui.status = crate::i18n::fmt(tl!("Canceled {label}"), &[("label", &e.label)]);
            app.ui.status_error = false;
        }
    }
    // A Remove job whose fill went to a new layer above a Smart Object explains that layer only now:
    // the stroke itself could not, because the job's result is the first thing that says what landed
    // (#12555). A cancelled or failed removal carries no such result and stays quiet.
    if smart_object_edits {
        crate::retouch_ui::notice_edits_layer(app);
    }
    // Last, so a preference that can't be saved says so over the job's own status.
    if let Some(pref) = skip {
        crate::dialogs::alerts::remember_skip(app, pref);
    }
}

/// Tells that the job `label` failed: a Copy of an empty area that was picked in the app with an alert (#29664), any
/// other job with a notice.
fn tell_failure(app: &mut PhotocraftApp, label: &str, err: &str, alerting_copy: bool) {
    match crate::app::empty_area_refusal(err) {
        Some(message) if alerting_copy => {
            app.ui.status = message.clone();
            app.ui.status_error = true;
            crate::dialogs::alerts::alert(app, message);
        }
        // It names the command itself.
        Some(message) => notices::error(app, message),
        None => notices::error(app, format!("{label}: {err}")),
    }
}

/// A job whose end its own feature reports: a recovery save, Camera Raw's open-time re-develop and its final step, and a
/// Data Sets as Files export that may ask about a missing image.
fn ended_elsewhere(app: &mut PhotocraftApp, e: &JobEvent) -> bool {
    // Camera Raw's open-time re-develop and its final step, and RAW Develop's Save Images.
    crate::prefs_ui::on_recovery_event(app, e) || crate::camera_raw_ui::on_job_event(app, e) || crate::view_cmds::dialogs::data_sets_job_ended(app, e)
}

/// What [`crate::PhotocraftApp::open_bytes`] does after decoding, for a background open's result
/// (`{document, docId, warnings, color}` or `{held, …}`). `slot` and `order` are the tab position
/// and set place the file keeps: through a memory prompt, a profile/damage prompt and the final
/// document, so an inline completion lands where a background tab would. It has no source bytes to
/// keep: [`finish_open_bytes`] is the form for a pathless file.
fn finish_open(
    app: &mut PhotocraftApp,
    name: &str,
    path: Option<&str>,
    error_source: Option<&str>,
    v: &Value,
    slot: Option<usize>,
    order: Option<OpenOrder>,
) -> Result<(), String> {
    finish_open_bytes(app, name, path, error_source, slot, order, OpenCompletion { value: v, bytes: None })
}

/// The decode result and any pathless RAW source associated with it.
struct OpenCompletion<'a> {
    value: &'a Value,
    bytes: Option<Arc<Vec<u8>>>,
}

/// [`finish_open`] for a file that came without a path: `bytes` are its contents, kept (only for a
/// raw, which Camera Raw develops again) in the held open and handed to [`after_open`].
fn finish_open_bytes(
    app: &mut PhotocraftApp,
    name: &str,
    path: Option<&str>,
    error_source: Option<&str>,
    slot: Option<usize>,
    order: Option<OpenOrder>,
    OpenCompletion { value: v, bytes }: OpenCompletion<'_>,
) -> Result<(), String> {
    if let Some(preflight_id) = v.get("pendingPreflight").and_then(Value::as_u64) {
        let estimated = v.get("estimated").and_then(Value::as_u64).unwrap_or(0);
        let available = v.get("availableRam").and_then(Value::as_u64);
        let capacity_unknown = v.get("capacityUnknown").and_then(Value::as_bool).unwrap_or(available.is_none());
        let uncertain_capacity_warning = v.get("uncertainCapacityWarning").and_then(Value::as_bool).unwrap_or(false);
        crate::open_prompt::arrive_memory(
            app,
            preflight_id,
            name.to_string(),
            path.map(str::to_string),
            error_source.map(str::to_string),
            slot,
            order,
            estimated,
            available,
            capacity_unknown,
            uncertain_capacity_warning,
        );
        return Ok(());
    }
    let warnings: Vec<String> =
        v.get("warnings").and_then(Value::as_array).map(|a| a.iter().filter_map(|w| w.as_str().map(str::to_string)).collect()).unwrap_or_default();
    // The file the import decoded, read from its own handle: a raw's filmstrip thumbnail reads its stage only from it.
    let file = v.get("sourceFile").and_then(Value::as_u64).and_then(|id| app.session.take_source_file(id));
    let held = |doc, read_only, question, policy_applied, smart_origins| crate::open_prompt::Held {
        file: file.clone(),
        doc,
        read_only,
        damage_pending: v.get("damaged").and_then(Value::as_bool).unwrap_or(false),
        name: name.to_string(),
        path: path.map(str::to_string),
        warnings: warnings.clone(),
        bytes: bytes.clone(),
        slot,
        order,
        question,
        policy_applied,
        smart_object: v.get("smartObject").and_then(Value::as_bool).unwrap_or(false),
        smart_origins,
    };
    // Held back for the profile prompt (Ask When Opening).
    if let Some(id) = v.get("held").and_then(Value::as_u64) {
        let (doc, read_only) = app.session.take_held_open(id).ok_or("the open job's document is gone")?;
        // Only Open as Smart Object records origins before its document is admitted, under a fresh id. Another
        // file can still carry the id of an open document, whose origins stay where they are.
        let smart = v.get("smartObject").and_then(Value::as_bool).unwrap_or(false);
        let origins = if smart { app.session.take_smart_origins(doc.id) } else { Vec::new() };
        crate::open_prompt::arrive(app, held(doc, read_only, v.get("color").filter(|q| !q.is_null()).cloned(), false, origins));
        return Ok(());
    }
    // poll_jobs applies all ready jobs before the shell handles their events. An earlier
    // handler may have moved or closed tabs, so the apply-time index is no longer authority.
    let document = v.get("docId").and_then(Value::as_u64).map(DocId).ok_or("the open job returned no document identity")?;
    let index = app.session.documents().iter().position(|st| st.doc.id == document).ok_or("the open job's document is missing")?;
    // An earlier file is waiting on its prompt: this document waits after it, in order.
    if crate::open_prompt::waiting(app) {
        // Closing the document ends its origins, so they wait with it.
        let origins = app.session.take_smart_origins(document);
        let st = app.session.close(index).ok_or("the open job's document is missing")?;
        let read_only = st.source_read_only;
        let source = st.opening_raw_source.clone();
        let doc = Arc::try_unwrap(st.into_document()).unwrap_or_else(|d| (*d).clone());
        let mut waiting = held(doc, read_only, None, true, origins);
        waiting.bytes = source.or(waiting.bytes);
        crate::open_prompt::arrive(app, waiting);
        return Ok(());
    }
    if let Some(slot) = tab_slot(app, document, slot, order) {
        let _ = app.run("document.move", json!({"document": index, "to": slot}));
    }
    after_open(app, document, name, path, &warnings, bytes.as_ref(), file)?;
    keep_last_active(app, order);
    Ok(())
}

/// What every open does for its admitted document: remember where it came from, say
/// so, show the import warnings (a raw opens in Camera Raw first, developed from `path` or
/// `bytes`) and fire the "Open Document" script events. `file` is the file at `path` as the import read it, when it
/// did (`None`: it read bytes, or the file changed while it was read).
pub(crate) fn after_open(
    app: &mut PhotocraftApp,
    document: DocId,
    name: &str,
    path: Option<&str>,
    warnings: &[String],
    bytes: Option<&Arc<Vec<u8>>>,
    file: Option<photocraft_io::FileIdentity>,
) -> Result<(), String> {
    let index = app.session.documents().iter().position(|st| st.doc.id == document).ok_or("the opened document is missing")?;
    app.session.set_active(index);
    // A browser or host-opened byte document has no filesystem path, but its admitted source
    // filename still guides Save/Save As. Keep this transient and out of document/history data.
    let source_filename = std::path::Path::new(name)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| std::path::Path::new(name).extension().is_some_and(|ext| !ext.is_empty()));
    if path.is_none()
        && !photocraft_engine::file_cmds::is_template(name)
        && let Some(source_filename) = source_filename
        && let Some(st) = app.session.document_mut(document)
        && !st.source_read_only
    {
        st.source_filename = Some(source_filename);
    }
    if let Some(p) = path {
        app.opened_from(p);
    }
    app.sync_views();
    let native_raw = app.session.document_mut(document).and_then(|st| st.opening_raw_source.take());
    let bytes = native_raw.as_ref().or(bytes);
    // Fonts the document's type uses that aren't installed join the import warnings (#4559).
    let warnings = crate::file_open::with_missing_fonts(app, warnings.to_vec());
    let warnings = warnings.as_slice();
    let opened = crate::i18n::fmt(tl!("Opened {name}"), &[("name", name)]);
    app.ui.status = opened.clone();
    app.ui.status_error = false;
    // A raw opens in Camera Raw first; the dialog says how it was developed.
    if crate::camera_raw_ui::wants_open_dialog(app, warnings) {
        crate::camera_raw_ui::queue_open_dialog_with_file(app, document, name, path, bytes, file, warnings)?;
        notices::io_warnings(app, &opened, &crate::camera_raw_ui::without_develop_note(warnings));
    } else {
        notices::io_warnings(app, &opened, warnings);
        // A raw that opened without the dialog is developed by its sidecar / Camera Raw Defaults.
        if let Some(index) = app.session.active_index() {
            crate::camera_raw_ui::opened_without_dialog(app, index, name, path, bytes, warnings);
        }
    }
    // Script events bound to "Open Document".
    note_open_focus(app);
    if let Some(document) = app.session.active().map(|st| st.doc.id) {
        crate::camera_raw_ui::document_ready(app, document);
    }
    app.sync_views();
    Ok(())
}

// ------------------------------------------------------------------------------------- drawing

/// Progress that has been reported, or `None` (indeterminate) while it's still 0.
fn shown_fraction(j: &JobInfo) -> Option<f32> {
    (j.progress > 0.0).then_some(j.progress)
}

fn percent(j: &JobInfo) -> String {
    // Nothing yet reported: the bar is indeterminate, so no number.
    if j.progress > 0.0 { whole_percent(j.progress) } else { String::new() }
}

/// "45%": rounded down, so a job reads 100% only once it's done.
fn whole_percent(fraction: f32) -> String {
    format!("{:.0}%", (fraction.clamp(0.0, 1.0) * 100.0).floor())
}

/// A save's progress as Photoshop words it in the status bar and the tab title: "Saving 45%"
/// (#3389).
fn saving_percent(j: &JobInfo) -> String {
    crate::i18n::fmt(tl!("Saving {percent}"), &[("percent", &whole_percent(j.progress))])
}

/// "Saving 45%" while a save of document `doc` runs, for its tab title; `None` otherwise.
pub fn save_progress(app: &PhotocraftApp, doc: DocId) -> Option<String> {
    let save = app.jobs.saves.iter().find(|s| s.doc == doc && !s.ended)?;
    app.session.job(save.job).map(|j| saving_percent(&j))
}

/// The job the status bar's trailing group shows, and its progress: the job's label, the fraction and a cancel
/// button, "Saving" for a save. A print's cancel is shown refused: the system print queue owns it. `None` when no job
/// runs, and for a healing stroke: a press waits for it ([`settle_healing`]), so a Cancel button could not stop it. Escape does.
pub(crate) fn status_job(app: &PhotocraftApp) -> Option<(JobId, crate::panels::status_bar::Progress)> {
    let j = job_in_view(app)?;
    if j.command == "file.automate.batch" || is_healing(&j.command) {
        return None;
    }
    let saving = app.jobs.saves.iter().any(|s| s.job == j.id);
    let more = app.session.jobs().len().saturating_sub(1);
    // A save's percentage is the component's own.
    let name = if saving { tl!("Saving").to_owned() } else { tl!(&j.label).to_owned() };
    let label = if more > 0 { format!("{name} (+{more})") } else { name };
    // A print has already reached the spool worker; cancellation belongs to the system queue.
    let refused = matches!(j.command.as_str(), "file.print" | "file.printOneCopy").then(|| tl!("Manage submitted jobs in the system print queue").to_owned());
    Some((j.id, crate::panels::status_bar::Progress { label, fraction: shown_fraction(&j), cancel: Some(tl!("Cancel (Esc)").to_owned()), refused }))
}

/// The running Batch job whose worker has published its current input, with that snapshot.
fn shown_batch_preview(app: &PhotocraftApp) -> Option<(JobId, photocraft_engine::jobs::BatchPreview)> {
    app.session
        .jobs()
        .into_iter()
        .filter(|job| job.command == "file.automate.batch")
        .find_map(|job| app.session.batch_preview(job.id).map(|preview| (job.id, preview)))
}

/// What [`batch_preview`] shows, for the document area's version: the job and the snapshot's generation. The worker
/// publishes a new input with no command or input reaching the area.
pub(crate) fn batch_preview_key(app: &PhotocraftApp) -> Option<(JobId, u64)> {
    shown_batch_preview(app).map(|(id, preview)| (id, preview.generation))
}

/// Show the folder Batch worker's immutable current document in the canvas area. The worker
/// publishes snapshots rather than adding them to `Session`, so no edit or Save can target one.
pub(crate) fn batch_preview(app: &mut PhotocraftApp, ui: &mut egui::Ui) -> bool {
    let Some((id, preview)) = shown_batch_preview(app) else {
        return false;
    };
    let name = std::path::Path::new(&preview.path).file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| preview.path.clone());
    Row::new().show(ui, |ui, _| {
        Text::new(name.clone()).role(TypeRole::BodyStrong).show(ui);
        Text::new(tl!("Batch preview").to_owned()).shade(Shade::Faint).show(ui);
    });
    // The store keeps the texture under the job and the snapshot's generation, so it decodes once per input. The
    // thumbnail is flattened onto white, as the canvas shows a transparent document.
    let image = || {
        let thumb = photocraft_compose::thumbnail(&preview.document, 1024);
        let flat: Vec<u8> = thumb
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|px| {
                let alpha = u32::from(px[3]);
                let over_white = |c: u8| ((u32::from(c) * alpha + 255 * (255 - alpha) + 127) / 255) as u8;
                [over_white(px[0]), over_white(px[1]), over_white(px[2]), 255]
            })
            .collect();
        egui::ColorImage::from_rgba_unmultiplied([thumb.width as usize, thumb.height as usize], &flat)
    };
    Picture::new(name, id.0, image).revision(Revision::new(preview.generation)).sizing(Sizing::Fill).show(ui);
    true
}

/// The running Contact Sheet II whose progress [`dialog`] shows: it holds no document, but is shown like a job that does
/// (#30910). The card says that Esc cancels, so it takes the key before a file opening in view.
fn contact_sheet_card(app: &PhotocraftApp) -> Option<JobInfo> {
    if app.session.opened_batch_question().is_some() || foreground_save(app).is_some() || app.session.active_job().is_some() {
        return None;
    }
    let jobs = app.session.jobs();
    if jobs.iter().any(|job| app.session.batch_question(job.id).is_some()) {
        return None;
    }
    jobs.into_iter().find(|job| job.command == CONTACT_SHEET && job.elapsed_ms >= DIALOG_DELAY_MS)
}

/// The modal progress window for a job locking the active document (Photoshop shows one for
/// long filters): title, status, bar, percentage and elapsed time, Cancel. Appears after
/// [`DIALOG_DELAY_MS`]; Esc cancels (see [`tick`]). A save shows it only when it runs in the
/// foreground (Save in Background off), and then at once, so nothing can be clicked meanwhile; a
/// background save shows its progress in the tab and the status bar instead.
pub fn dialog(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    if let Some(BatchQuestion::Failure { input, message }) = app.session.opened_batch_question() {
        ask_batch_failure(app, BatchDecision::OpenedFiles, &input, &message);
        return;
    }
    // One locked look per running Batch: the pause and the question payload come from the same
    // observation, so a `jobs.cancel` waking the worker in between cannot make this pass word a
    // plain Esc question for a failure pause that has already ended (#13667).
    let question = app
        .session
        .jobs()
        .into_iter()
        .filter(|job| job.command == "file.automate.batch")
        .find_map(|job| app.session.batch_question(job.id).map(|question| (job.id, question)));
    if let Some((id, question)) = question {
        match question {
            BatchQuestion::Failure { input, message } => ask_batch_failure(app, BatchDecision::Worker(id), &input, &message),
            BatchQuestion::Esc => ask_batch_interrupt(app, id),
        }
        return;
    }
    dismiss_dead_batch_prompts(app, ui.ctx());
    let j = match foreground_save(app) {
        Some(j) => j,
        None => {
            let Some(j) = app.session.active_job().or_else(|| contact_sheet_card(app)) else {
                return;
            };
            // A save shows its progress in the tab and the status bar; so does a place, which
            // leaves the view free to zoom and pan while the file is decoded.
            let place = place_uses_status_bar(&j.command, crate::panels::status_bar::shown(app) && job_in_view(app).is_some_and(|shown| shown.id == j.id));
            if j.command == "file.automate.batch"
                || j.elapsed_ms < DIALOG_DELAY_MS
                || place
                || is_healing(&j.command)
                || app.jobs.saves.iter().any(|s| s.job == j.id)
            {
                return;
            }
            j
        }
    };
    // Shown every pass the job lasts: the open state is this pass's, so a Cancel (or Escape) reads as a close and a
    // later job opens a fresh card.
    let mut open = true;
    let percent_text = percent(&j);
    let out = BlockingOverlay::new(tl!(&j.label).to_owned()).opened(Bind::bound(&mut open)).card(true).cancel(tl!("Cancel").to_owned()).show(ui, |ui, _| {
        Text::new(tl!(&j.label).to_owned()).role(TypeRole::BodyStrong).show(ui);
        let message = if j.command == CONTACT_SHEET && !j.message.is_empty() {
            crate::i18n::fmt(tl!("Image {position}"), &[("position", &j.message)])
        } else if j.message.is_empty() || j.message == j.label {
            tl!("Working…").to_owned()
        } else {
            j.message.clone()
        };
        Text::new(message).shade(Shade::Muted).show(ui);
        let bar = match shown_fraction(&j) {
            Some(fraction) => Progress::new(fraction),
            None => Progress::indeterminate(),
        };
        bar.label(tl!(&j.label).to_owned()).sizing(Sizing::FillWidth).show(ui);
        Row::new().align(RowAlign::SpaceBetween).fill_width().show(ui, |ui, _| {
            Text::new(percent_text.clone()).shade(Shade::Faint).show(ui);
            Text::new(elapsed(j.elapsed_ms)).shade(Shade::Faint).show(ui);
        });
        Text::new(tl!("Esc to cancel").to_owned()).shade(Shade::Faint).show(ui);
    });
    // A click outside the card does not cancel the work. A second pass in a frame reports no close (the overlay
    // applies only its own input), and `cancel` is idempotent besides.
    if matches!(out.closed, Some(CloseReason::Requested | CloseReason::Escape)) {
        cancel(app, j.id);
    }
}

/// Tag of the Batch question: the job it decides.
struct BatchJob(JobId);

/// Photoshop's question after Esc interrupts one input. The worker is parked before its save;
/// Continue advances the same run to the next input, and Stop returns its partial result. Escape answers Stop.
/// Opened once per question: while it is open, later passes leave it alone.
fn ask_batch_interrupt(app: &mut PhotocraftApp, id: JobId) {
    let prompt = StandardPrompt::custom(tl!("A command was canceled or stopped during batch processing. Continue with the next file or stop?").to_owned())
        .title(tl!("Batch").to_owned())
        .button(PromptChoice::Proceed, tl!("Continue").to_owned())
        .button(PromptChoice::Cancel, tl!("Stop").to_owned())
        .tag(BatchJob(id));
    let _ = app.framework.dialogs.open_unless_open(prompt);
}

/// Both live documents and the folder worker use the same Stop For Errors prompts.
#[derive(Clone, Copy)]
enum BatchDecision {
    Worker(JobId),
    OpenedFiles,
}

impl BatchDecision {
    fn waiting(self, app: &PhotocraftApp) -> bool {
        match self {
            Self::Worker(id) => app.session.batch_question(id).is_some(),
            Self::OpenedFiles => app.session.opened_batch_question().is_some(),
        }
    }

    fn decide(self, app: &mut PhotocraftApp, ctx: &egui::Context, continue_next: bool) {
        match self {
            Self::Worker(id) => {
                app.session.decide_batch_interrupt_job(id, continue_next);
            }
            Self::OpenedFiles => {
                if let Some(result) = app.session.answer_opened_batch(continue_next) {
                    app.sync_views();
                    // Continue can encounter another failure; retain the folder only while this
                    // same Opened Files run still has a question, then consume it once.
                    if app.session.opened_batch_question().is_none() {
                        let output = app.jobs.opened_batch_folder.take();
                        if let (Some(output), Ok(reply)) = (output, &result)
                            && crate::filter_dialog::batch_output_completed(reply)
                        {
                            crate::filter_dialog::restore_batch_output(ctx, Some(output));
                        }
                    }
                    match result {
                        Ok(result) => crate::dialogs::batch_result(app, &result),
                        Err(error) => notices::error(app, error.to_string()),
                    }
                    ctx.request_repaint();
                }
            }
        }
    }
}

struct BatchFailure(BatchDecision);

/// The failing input's file name as the question shows it: the platform's own path rules, so
/// a Unix name that contains a backslash (`set\broken.png`) keeps it whole. Without a file
/// name the input itself is shown.
pub(crate) fn batch_failure_name(input: &str) -> &str {
    std::path::Path::new(input).file_name().and_then(|name| name.to_str()).unwrap_or(input)
}

/// Photoshop's question about a failed input under Stop For Errors: the failing step's error,
/// with the failing file's name under it. The worker is parked like on Esc; Continue (the
/// focused answer) goes on with the next file, Stop asks once more before ending the run.
fn ask_batch_failure(app: &mut PhotocraftApp, target: BatchDecision, input: &str, message: &str) {
    // The engine reports the full input path; the question names the file like the reference does.
    let name = batch_failure_name(input);
    let prompt = StandardPrompt::custom(message.to_owned())
        .title(tl!("Batch").to_owned())
        .paragraph(name.to_owned())
        .button(PromptChoice::Proceed, tl!("Continue").to_owned())
        .button(PromptChoice::Cancel, tl!("Stop").to_owned())
        .tag(BatchFailure(target));
    let _ = app.framework.dialogs.open_unless_open(prompt);
}

/// Tag of the question a Stop answer to the failure question asks before ending the run.
struct BatchStopConfirm(BatchDecision);

/// Close an open Batch question prompt whose job no longer waits (a `jobs.cancel` ended the
/// run while the prompt was on screen): its buttons cannot decide a finished run any more, and
/// its Stop must not open the second question for it (#13667).
fn dismiss_dead_batch_prompts(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if crate::dialogs::alerts::prompt_tag::<BatchFailure>(app).is_some_and(|tag| !tag.0.waiting(app))
        && let Some(prompt) = crate::dialogs::alerts::prompt_tagged::<BatchFailure>(app)
    {
        app.framework.dialogs.cancel_by_id(ctx, prompt);
    }
    if crate::dialogs::alerts::prompt_tag::<BatchStopConfirm>(app).is_some_and(|tag| !tag.0.waiting(app))
        && let Some(prompt) = crate::dialogs::alerts::prompt_tagged::<BatchStopConfirm>(app)
    {
        app.framework.dialogs.cancel_by_id(ctx, prompt);
    }
}

/// The second Stop For Errors question: its Stop is the focused answer (Escape answers it
/// too) and ends the run with its partial result; its Continue goes on with the next file.
fn ask_batch_stop_confirm(app: &mut PhotocraftApp, target: BatchDecision) {
    let prompt = StandardPrompt::custom(tl!("A command was canceled or stopped during batch processing. Continue with the next file or stop?").to_owned())
        .title(tl!("Batch").to_owned())
        .button(PromptChoice::Alternate, tl!("Continue").to_owned())
        .button(PromptChoice::Proceed, tl!("Stop").to_owned())
        .escape(PromptChoice::Proceed)
        .tag(BatchStopConfirm(target));
    let _ = app.framework.dialogs.open_unless_open(prompt);
}

/// The answer to a Batch question (a `PROMPTS` row): Continue goes on to the next input, anything else stops the
/// run. `false` for another prompt's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    if let Some(BatchFailure(target)) = answer.take_tag::<BatchFailure>() {
        if answer.choice == PromptChoice::Proceed {
            target.decide(app, ctx, true);
        } else if target.waiting(app) {
            // A failed input has already ended; this second question decides the remaining ones.
            ask_batch_stop_confirm(app, target);
        }
        return true;
    }
    if let Some(BatchStopConfirm(target)) = answer.take_tag::<BatchStopConfirm>() {
        // There, Stop is the default answer (Proceed) and Continue the Alternate.
        target.decide(app, ctx, answer.choice == PromptChoice::Alternate);
        return true;
    }
    let Some(BatchJob(id)) = answer.take_tag::<BatchJob>() else { return false };
    app.session.decide_batch_interrupt_job(id, answer.choice == PromptChoice::Proceed);
    true
}

fn elapsed(ms: f64) -> String {
    let s = (ms / 1000.0).max(0.0);
    if s < 60.0 { format!("{s:.1} s") } else { format!("{}:{:02}", (s / 60.0).floor() as u64, (s % 60.0).floor() as u64) }
}

/// The canvas area of an opening tab: the file name, the job's message, a progress bar and Cancel, centred in the
/// area. The card's layout (one line for the name, Cancel inside) is `OpeningCard`'s.
pub fn open_card(app: &mut PhotocraftApp, ui: &mut egui::Ui, job: JobId) {
    let Some(tab) = app.jobs.opens.iter().find(|o| o.job == job) else {
        return;
    };
    let Some(j) = app.session.job(job) else {
        return;
    };
    let message = if j.message.is_empty() { tl!("Reading…").to_owned() } else { format!("{}…", j.message) };
    let out = OpeningCard::new(tab.name.clone()).message(message).fraction(shown_fraction(&j)).cancel(tl!("Cancel")).show(ui);
    if out.cancelled {
        cancel(app, job);
    }
}

/// Open tabs for the tab strips: (job, title, progress); `None` shows an indeterminate tab until the job reports.
pub fn open_tabs(app: &PhotocraftApp) -> Vec<(JobId, String, Option<f32>)> {
    app.jobs.opens.iter().map(|o| (o.job, o.name.clone(), app.session.job(o.job).and_then(|j| shown_fraction(&j)))).collect()
}

/// Jobs for `ui.inspect`.
pub fn inspect(app: &PhotocraftApp) -> Value {
    json!({
        "running": app.session.jobs(),
        "opening": app.jobs.opens.iter().map(|o| json!({"job": o.job.0, "name": o.name, "path": o.path})).collect::<Vec<_>>(),
        "saving": app.jobs.saves.iter().map(|s| json!({"job": s.job.0, "path": s.path})).collect::<Vec<_>>(),
        "placing": app.jobs.place.as_ref().map(|p| json!({"job": p.job.0, "name": p.name})),
        "focus": app.jobs.focus.map(|j| j.0),
        "background": app.background_jobs,
    })
}

/// Bytes shared with a background open without copying them again.
pub fn bytes(b: &[u8]) -> OpenSource {
    OpenSource::Bytes(Arc::new(b.to_vec()))
}

#[cfg(test)]
mod tests;

/// Placements keep the canvas accessible when progress and Cancel are visible in the status bar.
/// So does a copy of layers into another document: the reference application copies them at once
/// and leaves every tab free, and the modal over the source blocked going back to its tab.
fn place_uses_status_bar(command: &str, status_bar_visible: bool) -> bool {
    status_bar_visible && matches!(command, "file.placeEmbedded" | "file.placeLinked" | "layer.copyToDocument")
}
