//! Window › Timelapse: records a painting session as numbered JPEG frames and renders them into
//! a video with ffmpeg.
//!
//! - A frame is written for every committed document revision (a stroke, a filter, an undo, a
//!   layer edit): `tick` polls `DocState::revision` once per UI frame. With the debounce at 0
//!   (the default) that is one frame per revision. A debounce > 0 waits for that many quiet
//!   seconds before capturing, so a burst coalesces to its last revision ("when I rest"). At
//!   debounce 0 every observed revision is queued and up to four encoder threads write frames in
//!   commit order. A worker renders a copy of the document with every layer or group whose name
//!   starts with the reference prefix (default `REF_`) hidden, so references
//!   never appear in the video and the real document, its history and its saved state are left
//!   alone.
//! - Frames are flattened and shrunk to the video's size (at most [`VIDEO_MAX_SIDE`] on the long
//!   side) before they're saved, so a long session stays small: about 0.2–0.5 MB a frame.
//! - Frames and `session.json` live in `<document folder>/<document name>_timelapse/`, beside the
//!   document, so a session resumes across launches.
//! - Export runs ffmpeg from `PATH` in the background: `full_timelapse.mp4` (every frame at the
//!   playback FPS) and a sped clip fitted to the target length. The workbench settings (resolution,
//!   length, playback FPS, final-frame hold, finished-frame preview, quality, auto-clean) live in
//!   `session.json`; resolution caps the short side and never changes the artboard's ratio.
//!
//! The recorder lives in [`crate::state::UiState::timelapse`]; everything else is in this module.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use craft::behavior::IconId;
use craft::theme::variant::Tone;
use craft::ui::contract::{Bind, Entry, Props as _, Show as _};
use craft::ui::display::Icon;
use craft::ui::pickers::Select;
use craft::ui::primitives::IconSpec;
use egui::RichText;
use egui::{DragValue, TextEdit, Window};
use photocraft_doc::{DocId, Document, Layer, LayerContent};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::theme::Tokens;

mod encode;
mod export;
mod session;
mod ui;
use encode::{EncodedFrame, QueuedFrame};
use export::{ExportOptions, clip_seconds, effective_target, ffmpeg_jobs, primary_video, run_ffmpeg, video_size};
use session::{
    Attached, CleanError, SessionFile, SessionLock, alternate_folder, clean_frames, clear_spool, default_hold_seconds, default_length_mode,
    default_output_mode, default_playback_fps, default_preview_seconds, default_quality, default_resolution, default_tag, default_target_seconds,
    folder_owned_by, folder_owned_by_other, frame_name, frame_number, frames_bytes, frames_contiguous, highest_frame, jpeg_dimensions, recover_staged_frames,
    session_folder, suffixed_folder, write_session,
};
use ui::WorkbenchSettings;
pub use ui::{overlay_windows, panel};

const MENU_ID: &str = "window.timelapse";
/// Longest side of a stored frame, large enough for the 1440p short-side preset on a 16:9 artboard.
const VIDEO_MAX_SIDE: u32 = 2560;
/// Frames are re-encoded once more by ffmpeg, so 85 loses nothing visible and is about half of 95.
const FRAME_JPEG_QUALITY: u8 = 85;

/// Export progress: message, finished, video succeeded, cleanup succeeded.
type ExportStatus = Arc<Mutex<(String, bool, bool, bool)>>;

/// The exact export whose frames may be cleaned, so switching documents can't clean the wrong folder.
#[derive(Clone)]
struct ExportCleanup {
    /// Session folder holding the captured frames (not the timestamped export folder).
    source: PathBuf,
    up_to: u32,
    doc: DocId,
}

struct Recorder {
    open: bool,
    workbench_open: bool,
    /// Editable export settings, owned by the workbench rather than re-read each frame.
    wb: WorkbenchSettings,
    /// The document whose saved session we last checked for the opt-in auto-start setting.
    auto_start_checked: Option<(Option<DocId>, Option<String>)>,
    recording: bool,
    auto_start_setting: bool,
    session: Option<Attached>,
    /// Exclusive writer lock for the attached session folder.
    session_lock: Option<SessionLock>,
    /// Last revision submitted for capture (advanced only when a frame succeeds).
    last_revision: u64,
    /// Last revision enqueued for capture.
    last_observed: u64,
    /// Last revision seen on the document, so a quiet-period debounce isn't restarted every poll.
    last_seen: u64,
    /// Committed revisions waiting for an encoder thread, in commit order.
    pending: VecDeque<QueuedFrame>,
    /// Next sequence assigned to a committed revision and the next one to commit.
    next_seq: u64,
    next_commit: u64,
    /// Encoder threads running and their finished JPEGs waiting for their turn.
    encoding: usize,
    ready: BTreeMap<u64, EncodedFrame>,
    skipped: BTreeSet<u64>,
    done_tx: Sender<Result<EncodedFrame, (QueuedFrame, String)>>,
    done_rx: Receiver<Result<EncodedFrame, (QueuedFrame, String)>>,
    /// Hash of the last committed frame's JPEG, to skip visually unchanged revisions.
    last_hash: Option<u64>,
    /// Start of the quiet period for the current unrecorded revision; `None` once captured.
    last_capture: Option<Instant>,
    /// Newest snapshot of the attached document, kept so a close or Save As can flush the last
    /// delay-coalesced revision after the document is gone or its path changes.
    last_snapshot: Option<(u64, Arc<Document>)>,
    /// An ffmpeg export in progress: message, finished, video and cleanup results.
    export: Option<ExportStatus>,
    /// Cleanup target captured when the export was started, not whatever session is attached later.
    cleanup: Option<ExportCleanup>,
    /// The most recent export's primary video, for Watch.
    last_export_video: Option<PathBuf>,
    /// A finished export has already been announced (and maybe opened) this session.
    export_notified: bool,
    /// A failed export has already been posted as a notice.
    export_failed_notified: bool,
    /// The exporting document's "open video after export" choice, captured at export start.
    export_open_video: bool,
    /// Settings being edited in the panel (applied to the session on change).
    interval_edit: u32,
    tag_edit: String,
    /// Which document a pre-session draft belongs to, so an opt-in cannot migrate.
    draft_owner: Option<(DocId, Option<String>)>,
    /// Documents whose auto-start already fired while they stayed open across tab switches.
    auto_started: std::collections::HashSet<DocId>,
    /// Bumped whenever something the docked panel shows changes, so `MemoView` replays its body.
    ui_rev: u64,
    ui_sig: String,
}

impl Default for Recorder {
    fn default() -> Self {
        let (done_tx, done_rx) = channel();
        Self {
            tag_edit: default_tag(),
            wb: WorkbenchSettings::default(),
            open: false,
            workbench_open: false,
            auto_start_checked: None,
            recording: false,
            auto_start_setting: false,
            session: None,
            session_lock: None,
            last_revision: 0,
            last_observed: 0,
            last_seen: 0,
            pending: VecDeque::new(),
            next_seq: 1,
            next_commit: 1,
            encoding: 0,
            ready: BTreeMap::new(),
            skipped: BTreeSet::new(),
            done_tx,
            done_rx,
            last_hash: None,
            last_capture: None,
            last_snapshot: None,
            export: None,
            cleanup: None,
            last_export_video: None,
            export_notified: false,
            export_failed_notified: false,
            export_open_video: false,
            interval_edit: 0,
            draft_owner: None,
            auto_started: std::collections::HashSet::new(),
            ui_rev: 0,
            ui_sig: String::new(),
        }
    }
}

/// The app's recorder: shared by clones of the UI state, never saved with it, and equal to any
/// other (it's not part of the state that's compared or restored).
#[derive(Clone, Default)]
pub struct Timelapse(Arc<Mutex<Recorder>>);

impl Timelapse {
    fn handle(app: &PhotocraftApp) -> Arc<Mutex<Recorder>> {
        app.ui.timelapse.0.clone()
    }
}

impl std::fmt::Debug for Timelapse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Timelapse")
    }
}

impl PartialEq for Timelapse {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

fn lock_status(s: &Mutex<(String, bool, bool, bool)>) -> std::sync::MutexGuard<'_, (String, bool, bool, bool)> {
    s.lock().unwrap_or_else(PoisonError::into_inner)
}

fn lock(r: &Mutex<Recorder>) -> std::sync::MutexGuard<'_, Recorder> {
    r.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Recorder {
    /// Open the workbench, seeded from the session only once, at open time.
    fn seed_workbench(&mut self, state: &SessionFile) {
        self.wb = WorkbenchSettings {
            resolution: state.export_resolution.clone(),
            length_mode: state.length_mode.clone(),
            target: state.target_seconds,
            fps: state.playback_fps,
            hold: state.hold_seconds,
            preview: state.preview_seconds,
            quality: state.quality.clone(),
            auto_clean: state.auto_clean,
            open_after_export: state.open_after_export,
            output_mode: state.output_mode.clone(),
        };
    }

    fn open_workbench(&mut self) {
        if let Some(state) = self.session.as_ref().map(|s| s.state.clone()) {
            self.seed_workbench(&state);
        }
        self.workbench_open = true;
    }

    /// Every stop path goes through here so recording state stays consistent.
    fn stop_recording(&mut self) {
        self.recording = false;
        self.last_snapshot = None;
    }

    /// Drop a half-staged attachment so the next Start/Export runs `attach` and recovers.
    fn detach_broken(&mut self) {
        self.stop_recording();
        self.session = None;
        self.session_lock = None;
        self.last_capture = None;
        self.last_hash = None;
        self.clear_pending();
    }

    fn reset_draft(&mut self) {
        self.interval_edit = 0;
        self.tag_edit = default_tag();
        self.auto_start_setting = false;
        self.wb = WorkbenchSettings::default();
        self.draft_owner = None;
    }

    /// Clear a draft that belonged to another document, keeping only edits already made for `doc`.
    fn reset_draft_unless(&mut self, doc: DocId, path: Option<&str>) {
        let keep = self.draft_owner.as_ref().is_some_and(|(owner, owner_path)| *owner == doc && owner_path.as_deref() == path);
        if !keep {
            self.reset_draft();
        }
    }

    /// Apply the export result once: announce it, optionally open the video, and reset the session
    /// only when both the video and its optional cleanup succeeded.
    fn finish_export(&mut self, app: &mut PhotocraftApp) {
        let Some(status) = self.export.as_ref() else { return };
        let (done, video_ok, message) = {
            let s = lock_status(status);
            (s.1, s.2, s.0.clone())
        };
        if !done {
            return;
        }
        if !video_ok {
            self.cleanup = None;
            if !self.export_failed_notified {
                self.export_failed_notified = true;
                crate::notices::error(app, message);
            }
            return;
        }
        if video_ok && !self.export_notified {
            self.export_notified = true;
            if self.export_open_video
                && let Some(video) = &self.last_export_video
                && let Some(open_url) = &app.services.open_url
                && let Err(e) = open_url(&video.to_string_lossy())
            {
                crate::notices::error(app, crate::i18n::fmt(tl!("Could not open the video: {error}"), &[("error", &e)]));
            }
        }
        if video_ok && let Some(cleanup) = self.cleanup.take() {
            // Auto-clean only when nothing new has been added since the export started. Otherwise
            // the remaining high-numbered frames would leave a gap and break the next export.
            let safe = !self.has_pending_work()
                && self.session.as_ref().is_some_and(|s| s.doc == cleanup.doc && s.folder == cleanup.source && s.state.frame_count <= cleanup.up_to);
            if !safe {
                crate::notices::error(app, tl!("New frames were captured during export; auto-clean was skipped.").to_string());
            } else {
                match clean_frames(&cleanup.source, Some(cleanup.up_to)) {
                    Ok(failed) => {
                        if failed > 0 {
                            crate::notices::error(
                                app,
                                crate::i18n::fmt(
                                    tl!("Cleanup could not delete {count} frame file(s); they will be retried next time."),
                                    &[("count", &failed.to_string())],
                                ),
                            );
                        }
                        if self.session.as_ref().is_some_and(|s| s.doc == cleanup.doc && s.folder == cleanup.source)
                            && let Some(s) = &mut self.session
                        {
                            s.state.frame_count = 0;
                            s.state.frame_width = 0;
                            s.state.frame_height = 0;
                            s.bytes = 0;
                            self.last_hash = None;
                            if let Err(e) = self.save() {
                                crate::notices::error(app, e);
                            }
                        }
                    }
                    Err(CleanError::Failed(e)) => crate::notices::error(app, e),
                    Err(CleanError::RollbackFailed(e)) => {
                        self.detach_broken();
                        crate::notices::error(app, e);
                    }
                }
            }
        }
    }

    /// Delete captured frames and reset the session so the next recording starts at frame 1.
    /// The session stays attached, so the folder button keeps working and `session.json` is rewritten.
    fn clear_frames(&mut self) -> Result<u32, String> {
        if self.has_pending_work() || self.export.as_ref().is_some_and(|e| !lock_status(e).1) {
            return Err(tl!("Wait for the current capture or export to finish before cleaning.").to_string());
        }
        let folder = self.session.as_ref().map(|s| s.folder.clone()).ok_or_else(|| tl!("No session to clean.").to_string())?;
        let failed = match clean_frames(&folder, None) {
            Ok(failed) => failed,
            Err(CleanError::Failed(e)) => return Err(e),
            Err(CleanError::RollbackFailed(e)) => {
                self.detach_broken();
                return Err(e);
            }
        };
        clear_spool(&folder);
        self.clear_pending();
        if let Some(s) = &mut self.session {
            s.state.frame_count = 0;
            s.state.frame_width = 0;
            s.state.frame_height = 0;
            s.bytes = 0;
        }
        self.last_hash = None;
        self.save()?;
        Ok(failed)
    }

    /// Attach to the active document, loading or starting its session folder.
    fn attach(&mut self, app: &PhotocraftApp) -> Result<(), String> {
        let st = app.session.active().ok_or_else(|| tl!("No document is open.").to_string())?;
        let previous = self.session.as_ref().map(|s| (s.doc, s.path.clone()));
        if previous.as_ref().is_some_and(|(doc, path)| *doc == st.doc.id && Some(path.as_str()) == st.path.as_deref()) {
            return Ok(());
        }
        let previous_doc = previous.as_ref().map(|(doc, _)| *doc);
        if self.has_pending_work() {
            return Err(tl!("Wait for the queued frames before switching documents.").to_string());
        }
        if previous.is_some() && self.export.as_ref().is_some_and(|e| !lock_status(e).1) {
            return Err(tl!("Wait for the export to finish before switching documents.").to_string());
        }
        if previous_doc.is_some_and(|doc| doc != st.doc.id) {
            self.stop_recording();
            self.reset_draft_unless(st.doc.id, st.path.as_deref());
        }
        let path = st.path.as_deref().ok_or_else(|| tl!("Save the document first: frames are stored next to its file.").to_string())?;
        if !Path::new(path).is_absolute() {
            return Err(tl!("Save the document with an absolute path before recording.").to_string());
        }
        let (_, name) = session_folder(Path::new(path)).ok_or_else(|| tl!("Could not work out a folder next to the document.").to_string())?;
        // Prefer an existing folder this document owns, then an unused one; never reuse a folder
        // whose session.json names another document (piece.psd vs piece.png), and never claim a
        // populated folder with no owner: those frames belong to someone else.
        let mut folder = owned_session_folder(Path::new(path))?;
        if let Some(owned) = &folder
            && !folder_owned_by(owned, path)
            && folder_has_frames(owned)
        {
            folder = None;
        }
        if folder.is_none() {
            folder = session_candidates(Path::new(path)).into_iter().find(|candidate| !folder_owned_by_other(candidate, path) && !folder_has_frames(candidate));
        }
        if folder.is_none() {
            folder = (100..1000)
                .map(|n| suffixed_folder(Path::new(path), n))
                .find(|candidate| !folder_owned_by_other(candidate, path) && !folder_has_frames(candidate));
        }
        let folder = folder.ok_or_else(|| tl!("Could not find an unused session folder next to the document.").to_string())?;
        std::fs::create_dir_all(&folder).map_err(|e| {
            crate::i18n::fmt(tl!("Could not create {folder}: {error}"), &[("folder", &folder.display().to_string()), ("error", &e.to_string())])
        })?;
        // Re-attaching the same folder for a new document id must reuse its own lock, not fight it.
        let lock =
            if self.session.as_ref().is_some_and(|s| s.folder == folder) && self.session_lock.is_some() { None } else { Some(SessionLock::acquire(&folder)?) };
        // The folder was chosen before the lock. Re-read its owner now that we hold the lock:
        // another instance may have claimed it in the gap, and adopting its frames would mix
        // two documents.
        if folder_owned_by_other(&folder, path) || (!folder_owned_by(&folder, path) && folder_has_frames(&folder)) {
            return Err(tl!("The session folder was claimed by another document; start recording again.").to_string());
        }
        clear_spool(&folder);
        let file = folder.join("session.json");
        let (mut state, fresh) = match std::fs::read_to_string(&file) {
            Ok(text) => (
                serde_json::from_str::<SessionFile>(&text)
                    .map_err(|e| crate::i18n::fmt(tl!("session.json is unreadable ({error}); move it aside to start over."), &[("error", &e.to_string())]))?,
                false,
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (SessionFile::fresh(), true),
            Err(e) => {
                return Err(crate::i18n::fmt(
                    tl!("session.json could not be read ({error}); leave it in place and fix the file."),
                    &[("error", &e.to_string())],
                ));
            }
        };
        if fresh {
            // Drafts edited before a session existed must survive the first attach, but the
            // opt-in to start recording is per document and must not leak from the previous one.
            if self.draft_owner.as_ref().is_some_and(|(doc, path)| *doc != st.doc.id || path.as_deref().is_some_and(|p| Some(p) != st.path.as_deref())) {
                self.auto_start_setting = false;
                self.wb.auto_clean = false;
            }
            if previous_doc.is_some() {
                state.auto_start = false;
                self.auto_start_setting = false;
                // Deleting frames is never inherited by another document.
                state.auto_clean = false;
                self.wb.auto_clean = false;
            }
            state.interval_seconds = self.interval_edit.min(3600);
            state.reference_tag = self.tag_edit.clone();
            state.auto_start = self.auto_start_setting;
            state.export_resolution = self.wb.resolution.clone();
            state.length_mode = self.wb.length_mode.clone();
            state.target_seconds = self.wb.target;
            state.playback_fps = self.wb.fps;
            state.hold_seconds = self.wb.hold;
            state.preview_seconds = self.wb.preview;
            state.quality = self.wb.quality.clone();
            state.auto_clean = self.wb.auto_clean;
            state.open_after_export = self.wb.open_after_export;
            state.output_mode = self.wb.output_mode.clone();
        }
        state.doc_path = Some(path.to_string());
        // Undo a cleanup that died before deleting its staged frames.
        recover_staged_frames(&folder)?;
        // Trust the files, not a count that a failed cleanup or a partial delete left behind.
        let highest = highest_frame(&folder)?;
        if highest > 0 && !frames_contiguous(&folder, highest) {
            return Err(tl!("The frame files are not contiguous; move the session folder aside before recording again.").to_string());
        }
        state.frame_count = highest;
        // Older sessions may carry a size from another document or another recording. The
        // first saved JPEG is the authoritative canvas; an empty session has no canvas yet.
        if highest == 0 {
            state.frame_width = 0;
            state.frame_height = 0;
        } else if let Some((w, h)) = jpeg_dimensions(&folder.join(frame_name(1))) {
            state.frame_width = w;
            state.frame_height = h;
        }
        let resumed = state.frame_count;
        // Persist before installing the attachment, so a failed write leaves no half-loaded session.
        let text = serde_json::to_string_pretty(&state).map_err(|e| e.to_string())?;
        write_session(&file, &text).map_err(|e| crate::i18n::fmt(tl!("Could not write session.json: {error}"), &[("error", &e)]))?;
        self.interval_edit = state.interval_seconds;
        self.tag_edit = state.reference_tag.clone();
        self.auto_start_setting = state.auto_start;
        self.seed_workbench(&state);
        let bytes = frames_bytes(&folder);
        self.session = Some(Attached { doc: st.doc.id, path: path.to_string(), name, folder, state, bytes, fresh });
        if let Some(lock) = lock {
            self.session_lock = Some(lock);
        }
        self.last_revision = st.revision;
        self.last_observed = st.revision;
        self.last_seen = st.revision;
        self.clear_pending();
        self.last_hash = None;
        self.last_capture = None;
        self.last_snapshot = None;
        log::info!(
            "{}",
            if resumed > 0 {
                crate::i18n::fmt(tl!("Resumed session: {count} frame(s) already captured."), &[("count", &resumed.to_string())])
            } else {
                tl!("Started a new timelapse session.").to_string()
            }
        );
        Ok(())
    }

    fn save(&self) -> Result<(), String> {
        let Some(s) = &self.session else { return Ok(()) };
        let text = serde_json::to_string_pretty(&s.state).map_err(|e| e.to_string())?;
        write_session(&s.folder.join("session.json"), &text).map_err(|e| crate::i18n::fmt(tl!("Could not write session.json: {error}"), &[("error", &e)]))
    }

    fn set_recording(&mut self, app: &mut PhotocraftApp, on: bool) -> Result<(), String> {
        if on == self.recording {
            return Ok(());
        }
        if on {
            // Observe completion once: the same observation decides finalization and clearing.
            let export_done = self.export.as_ref().is_none_or(|e| lock_status(e).1);
            self.finish_export(app);
            // Watch reverts to Export, but a running worker keeps its handle and cleanup target.
            if export_done {
                self.export = None;
                self.export_notified = false;
                self.export_failed_notified = false;
            }
            if let Err(e) = self.attach(app) {
                let msg = crate::i18n::fmt(tl!("Cannot start: {error}"), &[("error", &e)]);
                return Err(msg);
            }
            self.recording = true;
            self.last_snapshot = None;
            let zero_debounce = self.session.as_ref().is_some_and(|s| s.state.interval_seconds == 0);
            if zero_debounce && !photocraft_raster::spill::enabled() {
                crate::notices::post(
                    app,
                    tl!("Timelapse"),
                    vec![
                        tl!(
                            "The scratch disk is off, so a long recording can use a lot of memory. Enable a scratch disk in Preferences for disk-backed frames."
                        )
                        .to_string(),
                    ],
                    crate::notices::Tone::Warn,
                    None,
                );
            }
            app.session.set_pixel_commits_enabled(zero_debounce);
            if let Some(st) = app.session.active() {
                self.auto_started.insert(st.doc.id);
                self.enqueue_frame(st.revision, st.doc.clone(), true);
                self.last_observed = st.revision;
            }
            log::info!("{}", tl!("Recording started."));
        } else {
            // Commit-time notifications first, so Stop cannot put the final state ahead of them.
            // Drain the attached document even when another tab is active: disabling the
            // observer below clears the queue regardless.
            let doc = self.session.as_ref().filter(|s| s.state.interval_seconds == 0).map(|s| s.doc);
            if let Some(doc) = doc {
                for commit in app.session.take_pixel_commits() {
                    if commit.doc == doc && commit.revision > self.last_observed {
                        self.enqueue_frame(commit.revision, commit.document, false);
                        self.last_observed = commit.revision;
                        self.last_seen = commit.revision;
                    }
                }
            }
            // Flush a revision still waiting in the debounce so Stop ends on the final artwork.
            // Find the attached document even when another tab is active.
            let attached = self.session.as_ref().map(|s| (s.doc, s.path.clone()));
            if let Some((doc, path)) = attached
                && let Some(st) = app.session.documents().iter().find(|d| d.doc.id == doc)
                && st.path.as_deref() == Some(path.as_str())
                && st.revision > self.last_observed
            {
                self.enqueue_frame(st.revision, st.doc.clone(), false);
                self.last_observed = st.revision;
                self.last_seen = st.revision;
            }
            app.session.set_pixel_commits_enabled(false);
            self.stop_recording();
            log::info!("{}", tl!("Recording stopped."));
        }
        Ok(())
    }

    /// Collect a finished frame, then record the latest revision when its quiet period is over.
    fn tick(&mut self, app: &mut PhotocraftApp, ctx: &egui::Context) {
        self.drain_encoded(app);
        self.commit_ready(app);
        // Queue every observed revision at zero debounce, even while a frame is rendering.
        if let Some((session_doc, session_path, interval_seconds)) = self.session.as_ref().map(|s| (s.doc, s.path.clone(), s.state.interval_seconds)) {
            let (active_revision, active_doc, active_path) = app
                .session
                .documents()
                .iter()
                .find(|d| d.doc.id == session_doc)
                .map_or((None, None, None), |st| (Some(st.revision), Some(st.doc.clone()), Some(st.path.clone())));
            let same_path = active_path.as_ref().and_then(|p| p.as_deref()) == Some(session_path.as_str());
            // Keep the newest snapshot alive so a close or Save As can still flush the last
            // delay-coalesced revision after the document is gone or its path changes.
            if self.recording
                && let (Some(revision), Some(doc)) = (active_revision, active_doc.as_ref())
                && self.last_snapshot.as_ref().is_none_or(|(seen, _)| revision > *seen)
            {
                self.last_snapshot = Some((revision, doc.clone()));
            }
            let leaving = self.recording && (!same_path || active_revision.is_none());
            if leaving {
                // Disabling the observer clears its queue, so take the saved commits first: they
                // hold the final edits from a document that is closing or moving.
                for commit in app.session.take_pixel_commits() {
                    if commit.doc == session_doc && commit.revision > self.last_observed {
                        self.enqueue_frame(commit.revision, commit.document, false);
                        self.last_observed = commit.revision;
                        self.last_seen = commit.revision;
                    }
                }
                if let Some((revision, doc)) = self.last_snapshot.take()
                    && revision > self.last_observed
                {
                    self.enqueue_frame(revision, doc, false);
                    self.last_observed = revision;
                    self.last_seen = revision;
                }
                self.stop_recording();
                if active_revision.is_none() {
                    log::info!("{}", tl!("The recorded document was closed; recording stopped."));
                }
            }
            let observe = self.recording && same_path && interval_seconds == 0;
            // Drain again before toggling the observer: disabling clears any commits still queued.
            // Only a still-attached recording may enqueue them; a stop or detach has already taken
            // the final commits in the `leaving` branch and must discard anything after it.
            if self.recording && same_path {
                for commit in app.session.take_pixel_commits() {
                    if commit.doc == session_doc && commit.revision > self.last_observed {
                        self.enqueue_frame(commit.revision, commit.document, false);
                        self.last_observed = commit.revision;
                        self.last_seen = commit.revision;
                    }
                }
            } else {
                app.session.take_pixel_commits();
            }
            app.session.set_pixel_commits_enabled(observe);
            if let (Some(revision), Some(doc)) = (active_revision, active_doc)
                && same_path
            {
                if interval_seconds == 0 {
                    if self.recording && revision > self.last_observed {
                        self.last_observed = revision;
                        self.last_seen = revision;
                        self.enqueue_frame(revision, doc, false);
                    }
                } else if self.recording {
                    if revision != self.last_seen {
                        self.last_seen = revision;
                        // A committed edit: (re)start the quiet timer. Bursts coalesce to the last one.
                        self.last_capture = Some(Instant::now());
                    }
                    let debounce = Duration::from_secs(u64::from(interval_seconds));
                    if let Some(changed_at) = self.last_capture {
                        if changed_at.elapsed() >= debounce {
                            if revision > self.last_observed {
                                self.last_observed = revision;
                                self.enqueue_frame(revision, doc, false);
                            }
                            self.last_capture = None;
                        } else {
                            ctx.request_repaint_after(debounce.saturating_sub(changed_at.elapsed()));
                        }
                    }
                }
            }
        }
        self.dispatch_encoders(app);
    }

    fn start_export(&mut self, app: &mut PhotocraftApp) -> Result<(), String> {
        let export_done = self.export.as_ref().is_none_or(|e| lock_status(e).1);
        if !export_done {
            return Err(tl!("An export is already running.").to_string());
        }
        self.finish_export(app);
        if self.has_pending_work() {
            return Err(tl!("Wait for the queued frames before exporting.").to_string());
        }
        let Some(s) = &self.session else {
            let msg = tl!("Start or resume a session first.").to_string();
            return Err(msg);
        };
        let frames = s.state.frame_count;
        if frames < 2 {
            let msg = tl!("Capture at least two frames before exporting.").to_string();
            return Err(msg);
        }
        if !frames_contiguous(&s.folder, frames) {
            return Err(tl!("Frame files are missing; repair or remove the session folder before exporting.").to_string());
        }
        let stored = (s.state.frame_width, s.state.frame_height);
        let size = if stored.0 > 0 && stored.1 > 0 {
            Some(stored)
        } else {
            // Legacy sessions stored no frame size; the first saved JPEG is the real canvas even
            // if the document has been resized since. Fall back to the open document only when
            // that frame cannot be read.
            jpeg_dimensions(&s.folder.join(frame_name(1)))
                .or_else(|| app.session.documents().iter().find(|d| d.doc.id == s.doc).map(|d| d.doc.bounds()).map(|b| (b.width().max(1), b.height().max(1))))
        };
        let state = &s.state;
        let (w, h) = video_size(size.unwrap_or((VIDEO_MAX_SIDE, VIDEO_MAX_SIDE)), &state.export_resolution);
        let opts = ExportOptions {
            frames,
            width: w,
            height: h,
            playback_fps: state.playback_fps.max(1),
            // Natural mode plays each frame once at the playback FPS — no duplicated frames.
            target_seconds: effective_target(state, frames),
            hold_seconds: state.hold_seconds.max(0.0),
            preview_seconds: state.preview_seconds.max(0.0),
            crf: if state.quality == "high" { 18 } else { 23 },
        };
        let folder = s.folder.clone();
        let auto_clean = state.auto_clean;
        let open_after = state.open_after_export;
        let output_mode = state.output_mode.clone();
        // Each export gets its own folder so re-exporting never overwrites the previous videos.
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
        let export_folder = reserve_export_folder(&folder.join("exports"), stamp)
            .map_err(|e| crate::i18n::fmt(tl!("Could not create the export folder: {error}"), &[("error", &e)]))?;
        let sped_name = opts.sped_name();
        let outputs = match output_mode.as_str() {
            "sped" => sped_name.clone(),
            "full" => "full_timelapse.mp4".to_string(),
            _ => crate::i18n::fmt(tl!("full_timelapse.mp4 and {sped}"), &[("sped", &sped_name)]),
        };
        let primary = primary_video(&output_mode, &sped_name);
        let thread_folder = export_folder.clone();
        let source_folder = folder.clone();
        let status: ExportStatus = Arc::new(Mutex::new((tl!("Rendering the video…").to_string(), false, false, false)));
        let shared = status.clone();
        let repaint = app.ctx().clone();
        let lang = crate::i18n::current();
        let spawned = std::thread::Builder::new().name("timelapse-export".into()).spawn(move || {
            crate::i18n::with_language(lang, || {
                let set = |msg: String, done: bool, video_ok: bool, cleanup_ok: bool| {
                    *shared.lock().unwrap_or_else(PoisonError::into_inner) = (msg, done, video_ok, cleanup_ok);
                    repaint.request_repaint();
                };
                for (out, args) in ffmpeg_jobs(opts, &thread_folder, &output_mode) {
                    set(crate::i18n::fmt(tl!("Rendering {out}…"), &[("out", &out)]), false, false, false);
                    if let Err(e) = run_ffmpeg(&folder, &args) {
                        set(crate::i18n::fmt(tl!("{out}: {error}"), &[("out", &out), ("error", &e)]), true, false, false);
                        return;
                    }
                }
                let folder_display = thread_folder.display().to_string();
                set(crate::i18n::fmt(tl!("Export complete · {outputs} in {folder}"), &[("outputs", &outputs), ("folder", &folder_display)]), true, true, true);
            });
        });
        match spawned {
            Ok(_) => {
                self.cleanup = auto_clean.then_some(ExportCleanup { source: source_folder, up_to: frames, doc: s.doc });
                self.export_open_video = open_after;
                self.export_notified = false;
                self.export_failed_notified = false;
                self.last_export_video = Some(export_folder.join(primary));
                log::info!(
                    "{}",
                    crate::i18n::fmt(
                        tl!("Exporting {frames} frames at {width}×{height}."),
                        &[("frames", &frames.to_string()), ("width", &w.to_string()), ("height", &h.to_string())],
                    )
                );
                self.export = Some(status);
            }
            Err(e) => {
                let _ = std::fs::remove_dir(&export_folder);
                let msg = crate::i18n::fmt(tl!("Could not start the export: {error}"), &[("error", &e.to_string())]);
                return Err(msg);
            }
        }
        Ok(())
    }
}

/// Every session folder a document may own: primary, extension fallback, then numbered fallbacks.
fn session_candidates(path: &Path) -> Vec<PathBuf> {
    let Some((primary, _)) = session_folder(path) else { return Vec::new() };
    let mut candidates = vec![primary, alternate_folder(path)];
    for n in 2..=99 {
        candidates.push(suffixed_folder(path, n));
    }
    candidates
}

/// Whether `folder` contains frame files. A missing folder is empty; an unreadable one counts as
/// populated, so a new recording cannot claim a folder it cannot inspect.
fn folder_has_frames(folder: &Path) -> bool {
    match std::fs::read_dir(folder) {
        Ok(entries) => {
            for entry in entries {
                let Ok(entry) = entry else { return true };
                match entry.file_type() {
                    Ok(kind) if kind.is_dir() => continue,
                    Ok(_) => {}
                    Err(_) => return true,
                }
                let name = entry.file_name();
                let Some(name) = name.to_str() else { continue };
                // Live, partial and staged frame files all belong to some recording.
                if frame_number(name).is_some() {
                    return true;
                }
            }
            false
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => true,
    }
}

/// The existing session folder this document owns, including numbered fallbacks past the
/// allocatable range. Ownerless folders are never resumed: a populated one may belong to another
/// document, and an empty one is allocated only when the user starts recording.
fn owned_session_folder(path: &Path) -> Result<Option<PathBuf>, String> {
    let owner = path.to_string_lossy();
    let candidates = session_candidates(path);
    if let Some(folder) = candidates.iter().find(|candidate| folder_owned_by(candidate, &owner)) {
        return Ok(Some(folder.clone()));
    }
    let stem = path.file_stem().ok_or_else(|| tl!("Could not work out a folder next to the document.").to_string())?.to_string_lossy();
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("doc");
    let prefix = format!("{stem}_{ext}_");
    let parent = path.parent().ok_or_else(|| tl!("Could not work out a folder next to the document.").to_string())?;
    let entries = std::fs::read_dir(parent).map_err(|e| e.to_string())?;
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(&prefix) && name.ends_with("_timelapse") && folder_owned_by(&entry.path(), &owner) {
            return Ok(Some(entry.path()));
        }
    }
    Ok(None)
}

/// Reserve a fresh timestamped export folder. `create_dir` is exclusive, so a repeated
/// millisecond stamp gets a numeric suffix instead of reusing an earlier export.
pub(super) fn reserve_export_folder(exports: &Path, stamp: u128) -> Result<PathBuf, String> {
    std::fs::create_dir_all(exports).map_err(|e| e.to_string())?;
    let base = stamp.to_string();
    for suffix in 0..1000 {
        let candidate = if suffix == 0 { exports.join(&base) } else { exports.join(format!("{base}_{suffix}")) };
        match std::fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Err(tl!("Could not find an unused export folder.").to_string())
}

/// `bytes` for people: "840 KB", "148 MB", "2.4 GB".
fn human_size(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1e9 {
        format!("{:.1} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.0} MB", b / 1e6)
    } else {
        format!("{:.0} KB", b / 1e3)
    }
}

/// Ids this module owns.
pub fn handles(id: &str) -> bool {
    matches!(id, MENU_ID | "timelapse.exportWorkbench")
}

/// Window › Timelapse toggles the panel. Native dispatch parameters: `{"record": bool}` starts
/// or stops recording, `{"capture": true}` takes a frame now, `{"export": true}` starts the video
/// export and `{"clean": true}` deletes captured frames. These ids are denied to automation; the
/// export's progress shows in the panel.
pub fn menu(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if !handles(id) {
        return None;
    }
    let handle = Timelapse::handle(app);
    if id == "timelapse.exportWorkbench" {
        lock(&handle).open_workbench();
        return Some(Ok(json!({"open": true})));
    }
    let mut r = lock(&handle);
    if let Some(on) = params.get("record").and_then(Value::as_bool) {
        r.open = true;
        if let Err(e) = r.set_recording(app, on) {
            crate::notices::error(app, e.clone());
            return Some(Err(e));
        }
    } else if params.get("capture").and_then(Value::as_bool) == Some(true) {
        if let Err(e) = r.attach(app) {
            crate::notices::error(app, e.clone());
            return Some(Err(e));
        }
        if let Some((doc, revision, snapshot)) = app.session.active().map(|st| (st.doc.id, st.revision, st.doc.clone())) {
            // Capture Frame Now runs before the recorder tick. Drain only earlier revisions:
            // the current one is the forced frame below, and enqueuing it twice would write a
            // duplicate because a forced frame bypasses hash deduplication.
            if r.recording {
                for commit in app.session.take_pixel_commits() {
                    if commit.doc == doc && commit.revision > r.last_observed && commit.revision < revision {
                        r.enqueue_frame(commit.revision, commit.document, false);
                        r.last_observed = commit.revision;
                        r.last_seen = commit.revision;
                    }
                }
            } else {
                app.session.take_pixel_commits();
            }
            r.enqueue_frame(revision, snapshot, true);
            r.last_observed = revision;
            r.last_seen = revision;
        }
    } else if params.get("export").and_then(Value::as_bool) == Some(true) {
        r.finish_export(app);
        if let Err(e) = r.attach(app) {
            crate::notices::error(app, e.clone());
            return Some(Err(e));
        }
        r.open = true;
        if let Err(e) = r.start_export(app) {
            crate::notices::error(app, e.clone());
            return Some(Err(e));
        }
    } else if params.get("clean").and_then(Value::as_bool) == Some(true) {
        match r.clear_frames() {
            Ok(failed) if failed > 0 => crate::notices::error(
                app,
                crate::i18n::fmt(tl!("Cleanup could not delete {count} frame file(s); they will be retried next time."), &[("count", &failed.to_string())]),
            ),
            Ok(_) => {}
            Err(e) => {
                crate::notices::error(app, e.clone());
                return Some(Err(e));
            }
        }
    } else {
        // The panel is docked now: the shell's Window › Timelapse row uses `window.panel.timelapse`;
        // `show` is the native panel visibility parameter.
        let show = params.get("show").and_then(Value::as_bool);
        let shown = crate::panel_docking::show_panel(app, "timelapse", show).unwrap_or(false);
        r.open = shown;
    }
    let frames = r.session.as_ref().map_or(0, |s| s.state.frame_count);
    Some(Ok(json!({"open": r.open, "recording": r.recording, "frames": frames})))
}

// ------------------------------------------------------------------ panel

/// Enqueue a requested frame and give the queue a chance to start.
fn take_pending(r: &mut Recorder, app: &mut PhotocraftApp, ctx: &egui::Context) {
    r.tick(app, ctx);
}

/// Runs the recorder every frame, whether or not its panel is showing.
pub fn tick(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let handle = Timelapse::handle(app);
    let mut r = lock(&handle);
    // Collect a finished frame first: a tab switch must not hide a worker result that arrived
    // on this same frame.
    r.tick(app, ctx);
    // Read completion once: the same observation decides finalization and detachment.
    let export_done = r.export.as_ref().is_none_or(|e| lock_status(e).1);
    // `finish_export` can detach a broken session; remember what was attached so a stale
    // document's export state is still cleared even after that session is gone.
    let before_finish = r.session.as_ref().map(|s| (s.doc, s.path.clone()));
    // Finish an export before any document-switch detach can drop its cleanup/open state.
    r.finish_export(app);
    let active = app.session.active();
    let active_id = active.as_ref().map(|st| st.doc.id);
    let active_path = active.as_ref().and_then(|st| st.path.clone());
    // Auto-start is remembered for as long as the document stays open, not just its tab.
    r.auto_started.retain(|id| app.session.documents().iter().any(|d| d.doc.id == *id));
    // A draft typed for an unattached document must not follow the user to another one.
    if r.session.is_none()
        && r.draft_owner.as_ref().is_some_and(|(doc, path)| Some(*doc) != active_id || path.as_deref().is_some_and(|p| Some(p) != active_path.as_deref()))
    {
        r.reset_draft();
    }
    // A frame worker may still be writing to the old document's folder; defer the switch.
    let stale = before_finish.as_ref().is_some_and(|(doc, path)| Some(*doc) != active_id || path.as_str() != active_path.as_deref().unwrap_or_default())
        || r.session.as_ref().is_some_and(|s| Some(s.doc) != active_id || s.path.as_str() != active_path.as_deref().unwrap_or_default());
    if stale && r.recording {
        let attached = r.session.as_ref().map(|s| (s.doc, s.path.clone()));
        if let Some((doc, path)) = attached {
            if let Some(st) = app.session.documents().iter().find(|d| d.doc.id == doc && d.path.as_deref() == Some(path.as_str()))
                && r.last_capture.is_some()
                && st.revision > r.last_observed
            {
                r.enqueue_frame(st.revision, st.doc.clone(), false);
                r.last_observed = st.revision;
                r.last_seen = st.revision;
                r.last_capture = None;
            }
            r.stop_recording();
        }
    }
    let switching = stale && (r.has_pending_work() || !export_done);
    if stale && !switching {
        r.stop_recording();
        r.session = None;
        r.session_lock = None;
        r.last_capture = None;
        r.last_hash = None;
        r.clear_pending();
        // Every draft setting belongs to the document it was enabled for.
        if let Some(id) = active_id {
            r.reset_draft_unless(id, active_path.as_deref());
        } else {
            r.reset_draft();
        }
        r.export = None;
        r.export_notified = false;
        r.export_failed_notified = false;
        r.last_export_video = None;
        r.cleanup = None;
        r.auto_start_checked = None;
    }
    let auto_key = (active_id, active_path.clone());
    if !switching && r.auto_start_checked.as_ref() != Some(&auto_key) {
        r.auto_start_checked = Some(auto_key);
        // Reopening a saved document must load its session even when auto-start is off: otherwise
        // the panel shows "no session" and Clean frames stays disabled until Start is pressed.
        let saved = active
            .as_ref()
            .and_then(|st| st.path.as_deref())
            .is_some_and(|path| Path::new(path).is_absolute() && owned_session_folder(Path::new(path)).is_ok_and(|folder| folder.is_some()));
        if saved && let Err(e) = r.attach(app) {
            log::info!("{}", e);
        }
        let auto_start = r.session.as_ref().is_some_and(|s| s.state.auto_start);
        if auto_start
            && let Some(id) = active_id
            && !r.auto_started.contains(&id)
            && let Err(e) = r.set_recording(app, true)
        {
            crate::notices::error(app, e);
        }
    }
    if !r.recording && r.session.is_none() {
        app.session.set_pixel_commits_enabled(false);
    }
    take_pending(&mut r, app, ctx);
    // A capture or export in flight changes the panel's status without any stroke.
    if r.export.as_ref().is_some_and(|e| !lock_status(e).1) || r.has_pending_work() {
        ctx.request_repaint_after(Duration::from_millis(250));
    }
    let backlog = r.pending.len() + r.encoding + r.ready.len();
    let sig = format!(
        "{}|{}|{}|{}|{}|{}|{}",
        r.recording,
        r.session.as_ref().map_or(0, |s| s.state.frame_count),
        r.session.as_ref().map_or_else(String::new, |s| format!("{}:{:?}", s.name, s.state)),
        r.export.as_ref().map_or_else(String::new, |e| lock_status(e).0.clone()),
        r.export_notified,
        if backlog >= 8 { backlog } else { 0 },
        r.has_pending_work()
    );
    if sig != r.ui_sig {
        r.ui_sig = sig;
        r.ui_rev = r.ui_rev.wrapping_add(1);
    }
}

/// The recorder's dock-body version: changes only when the panel has something new to show.
pub fn ui_rev(app: &PhotocraftApp) -> u64 {
    lock(&Timelapse::handle(app)).ui_rev
}

#[cfg(test)]
mod tests;
