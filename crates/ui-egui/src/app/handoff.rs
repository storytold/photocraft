//! Read-only update checkpoint capture and compatibility rehearsal for Windows.
//! The verified update coordinator owns process identity, writer transfer and activation.

use std::collections::HashSet;
use std::io::{self, Write};
use std::path::PathBuf;
use std::time::SystemTime;

use base64::{Engine as _, display::Base64Display, engine::general_purpose::STANDARD};
use craft::behavior::dock::{NamedWorkspace, WorkspaceSet};
use craft::ui::canvas::ToolHost;
use craft::ui::contract::Tracked;
use photocraft_doc::DocId;
use photocraft_engine::handoff::{ReplayReport, Transfer};
use serde::{
    Deserialize, Serialize,
    de::{DeserializeOwned, IgnoredAny, MapAccess, Visitor},
};
use serde_json::Value;

use crate::handoff::UiHandoff;
use crate::{FileStamp, PhotocraftApp};

const VERSION: u32 = 1;
const RECOVERY_VERSION: u32 = 1;
/// Maximum size of one complete desktop checkpoint, including the encoded engine state.
pub const MAX_SESSION_HANDOFF_BYTES: usize = 64 * 1024 * 1024;
const ENVELOPE_TOO_LARGE: &str = "app handoff: complete envelope exceeds private 64MiB bound";
const MAX_APP_BYTES: usize = 2 * 1024 * 1024;
const MAX_DOCUMENTS: usize = 32;
const MAX_PATH_BYTES: usize = 4096;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope<Payload = String> {
    version: u32,
    transfer: Payload,
    transfer_digest: String,
    ui: UiHandoff,
    app: AppSidecars,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RecoveryEnvelope<Payload = String> {
    version: u32,
    receiver_build: String,
    adoption_revision: String,
    session: Payload,
    ui: UiHandoff,
    app: AppSidecars,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AppSidecars {
    last_stroke_end: Option<(DocId, [f64; 3])>,
    save_dirs: Vec<(DocId, PathBuf)>,
    disk_stamps: Vec<(DocId, String, Stamp)>,
    workspaces: WorkspaceSidecar,
    tiff: TiffRemembered,
    nudge_serial: u64,
    data_set_preview_remembered: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
    windows_file_id: Option<(u64, u64)>,
}

/// WorkspaceSet deliberately skips builtins in settings serde. They are part of this complete
/// continuation, so retain them explicitly and verify the whole native round trip at export.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkspaceSidecar {
    stored: WorkspaceSet<String>,
    builtin: Vec<NamedWorkspace<String>>,
}

impl WorkspaceSidecar {
    fn restore(&self) -> crate::workspace_ui::Workspaces {
        let mut set = self.stored.clone();
        set.builtin = self.builtin.clone();
        crate::workspace_ui::Workspaces { set }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum TiffCompression {
    None,
    Lzw,
    Deflate,
    PackBits,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TiffRemembered {
    compression: TiffCompression,
    pyramid: bool,
}

impl TiffRemembered {
    fn capture(value: crate::tiff_options_ui::Remembered) -> Self {
        use photocraft_codecs::TiffCompression as Native;
        Self {
            compression: match value.compression {
                Native::None => TiffCompression::None,
                Native::Lzw => TiffCompression::Lzw,
                Native::Deflate => TiffCompression::Deflate,
                Native::PackBits => TiffCompression::PackBits,
            },
            pyramid: value.pyramid,
        }
    }
    fn restore(&self) -> crate::tiff_options_ui::Remembered {
        use photocraft_codecs::TiffCompression as Native;
        crate::tiff_options_ui::Remembered {
            compression: match self.compression {
                TiffCompression::None => Native::None,
                TiffCompression::Lzw => Native::Lzw,
                TiffCompression::Deflate => Native::Deflate,
                TiffCompression::PackBits => Native::PackBits,
            },
            pyramid: self.pyramid,
        }
    }
}

/// Compatibility result for these exact desktop and engine checkpoint bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionHandoffVerification {
    /// BLAKE3 of the complete envelope, including app and UI context.
    pub envelope_revision: String,
    /// Result of executing the editing operations in this target editor.
    pub replay: ReplayReport,
}

/// The validated continuation and the exact evidence from replay on a separate session.
pub struct PreparedSessionHandoff {
    state: Box<PreparedSessionState>,
    verification: SessionHandoffVerification,
}

struct PreparedSessionState {
    native: photocraft_engine::CoreSession,
    ui: crate::UiState,
    app: AppSidecars,
}

impl PreparedSessionHandoff {
    pub fn verification(&self) -> &SessionHandoffVerification {
        &self.verification
    }
}

/// Rehearse the recorded operations and retain the complete prepared continuation
/// without touching the receiving editor's live UI or services.
pub fn prepare_session_handoff(bytes: &[u8], source: &str, target: &str, cancelled: impl FnMut() -> bool) -> Result<PreparedSessionHandoff, String> {
    let (native, ui, app, replay) = prepare_checkpoint(bytes, source, target, cancelled)?;
    let verification = SessionHandoffVerification { envelope_revision: blake3::hash(bytes).to_hex().to_string(), replay };
    Ok(PreparedSessionHandoff { state: Box::new(PreparedSessionState { native, ui, app }), verification })
}

/// Verify a session in the isolated target editor without touching its live UI or services.
pub fn verify_session_handoff(bytes: &[u8], source: &str, target: &str, cancelled: impl FnMut() -> bool) -> Result<SessionHandoffVerification, String> {
    Ok(prepare_session_handoff(bytes, source, target, cancelled)?.verification)
}

fn prepare_checkpoint(
    bytes: &[u8],
    source: &str,
    target: &str,
    cancelled: impl FnMut() -> bool,
) -> Result<(photocraft_engine::CoreSession, crate::UiState, AppSidecars, ReplayReport), String> {
    let (ui, app, transfer) = decode_transfer(bytes, source, target)?;
    let ui = crate::handoff::import(ui)?;
    // Replay and recorded-history restoration operate on separate engine sessions.
    let (native, replay) = transfer.prepare(cancelled).map_err(|error| error.to_string())?;
    crate::handoff::validate_session(&ui, &native)?;
    app.validate(&native)?;
    Ok((native, ui, app, replay))
}

pub(crate) struct SourceFence {
    revision: String,
    publication_started: bool,
    retirement_approved: bool,
    problem: Option<String>,
}

impl PhotocraftApp {
    /// Attach the already prepared session inside an empty update receiver. Both
    /// the envelope and its exact replay evidence must match the desktop
    /// coordinator's decision. The receiver remains fenced, including after success.
    pub fn stage_prepared_session_handoff(&mut self, prepared: PreparedSessionHandoff, expected: &SessionHandoffVerification) -> Result<(), String> {
        if prepared.verification() != expected {
            return Err("the prepared session does not match the writer decision".into());
        }
        let owner = self.require_waiting_session_receiver()?;
        let PreparedSessionState { native, ui, app } = *prepared.state;
        self.attach_staged_handoff(native, ui, app, &expected.envelope_revision, owner)
    }

    /// Encode the fenced B editor's own initial recovery state. The desktop host
    /// publishes this under the committed receiver's durable recovery binding.
    pub fn export_staged_session_recovery(&self, receiver_build: &str) -> Result<Vec<u8>, String> {
        let adoption = self.staged_session_handoff_revision().ok_or("there is no staged session to recover")?;
        self.prefs_rt.validate_handoff_receiver()?;
        self.export_current_session_recovery(receiver_build, adoption)
    }

    pub(crate) fn export_current_session_recovery(&self, receiver_build: &str, adoption: &str) -> Result<Vec<u8>, String> {
        validate_recovery_binding(receiver_build, adoption)?;
        let (ui, app) = self.capture_handoff_sidecars()?;
        let session = self.session.export_handoff_recovery().map_err(|error| error.to_string())?;
        encode_envelope(&RecoveryEnvelope {
            version: RECOVERY_VERSION,
            receiver_build: receiver_build.into(),
            adoption_revision: adoption.into(),
            session: Base64Payload::new(&session)?,
            ui,
            app,
        })
    }

    /// Restore a receiver-owned recovery snapshot after the host has checked its
    /// writer lease and durable binding. The restored editor stays fenced.
    pub fn restore_staged_session_recovery(&mut self, bytes: &[u8], receiver_build: &str, adoption: &str) -> Result<(), String> {
        let owner = self.require_waiting_session_receiver()?;
        validate_recovery_binding(receiver_build, adoption)?;
        let envelope: RecoveryEnvelope = decode_envelope(bytes, "session", |envelope: &mut RecoveryEnvelope| &mut envelope.session)?;
        if envelope.version != RECOVERY_VERSION || envelope.receiver_build != receiver_build || envelope.adoption_revision != adoption {
            return Err("the recovery belongs to a different staged editor or writer decision".into());
        }
        let native = decode_recovery_documents(&envelope)?;
        let ui = crate::handoff::import(envelope.ui)?;
        crate::handoff::validate_session(&ui, &native)?;
        envelope.app.validate(&native)?;
        self.attach_staged_handoff(native, ui, envelope.app, adoption, owner)
    }

    pub(crate) fn stage_clean_session_reopen(&mut self, receiver_build: &str, adoption: &str) -> Result<(), String> {
        let owner = self.require_waiting_session_receiver()?;
        validate_recovery_binding(receiver_build, adoption)?;
        self.park_staged_session(adoption, owner);
        Ok(())
    }

    fn require_waiting_session_receiver(&self) -> Result<crate::update_file_ownership::UpdateFileOwnership, String> {
        let Some(crate::update_receiver::ReceiverState::Waiting { owner, .. }) = &self.update_receiver else {
            return Err("the selected update receiver is no longer waiting for a session".into());
        };
        if self.source_handoff_is_fenced() || self.ctx.input(|input| input.viewport().close_requested()) {
            return Err("the selected update receiver is no longer waiting for a session".into());
        }
        self.session.validate_handoff_receiver().map_err(|error| error.to_string())?;
        self.prefs_rt.validate_handoff_receiver()?;
        Ok(owner.clone())
    }

    /// Recover the verified pre-decision source into its ordinary profile.
    /// The Windows host has checked the exact image and holds both update leases.
    pub fn restore_precommit_session(&mut self, bytes: &[u8], source: &str, target: &str) -> Result<(), String> {
        if self.source_handoff_is_fenced() || self.update_receiver.is_some() || self.update_file_ownership.is_some() {
            return Err("the old editor is already participating in an update".into());
        }
        self.session.validate_handoff_receiver().map_err(|error| error.to_string())?;
        self.prefs_rt.validate_handoff_receiver()?;
        let (ui, app, transfer) = decode_transfer(bytes, source, target)?;
        let ui = crate::handoff::import(ui)?;
        let native = transfer.restore_source_checkpoint().map_err(|error| error.to_string())?;
        crate::handoff::validate_session(&ui, &native)?;
        app.validate(&native)?;
        self.install_handoff_state(native, ui, app)?;
        // This full session supersedes partial startup recovery for this launch.
        // Preserve the ordinary recovery files, including unrelated sessions.
        if self.services.recover.is_some() && self.session.prefs().file_handling.recover_on_launch {
            crate::notices::post(
                self,
                tl!("Editing session recovered before the update"),
                vec![tl!("Other recovery files remain available the next time PhotoCraft starts.").into()],
                craft::theme::variant::Tone::Neutral,
                None,
            );
        }
        self.prefs_rt.defer_other_recovery_for_restored_session();
        Ok(())
    }

    fn attach_staged_handoff(
        &mut self,
        native: photocraft_engine::CoreSession,
        ui: crate::UiState,
        app: AppSidecars,
        revision: &str,
        owner: crate::update_file_ownership::UpdateFileOwnership,
    ) -> Result<(), String> {
        self.install_handoff_state(native, ui, app)?;
        self.park_staged_session(revision, owner);
        Ok(())
    }

    fn install_handoff_state(&mut self, native: photocraft_engine::CoreSession, ui: crate::UiState, app: AppSidecars) -> Result<(), String> {
        self.framework.handoff_rebind()?;
        let journal_len = native.journal.len();
        let max_reference = crate::handoff::max_session_reference_id(&ui);
        self.session.install_prepared_handoff(native).map_err(|error| error.to_string())?;
        photocraft_doc::ensure_ids_above(max_reference);
        self.prefs_rt.handoff_rebind(ui.extras.rulers, journal_len);
        self.ui = ui;
        self.last_stroke_end = app.last_stroke_end;
        self.save_dirs = app.save_dirs.into_iter().collect();
        self.disk_stamps = app
            .disk_stamps
            .into_iter()
            .map(|(id, path, stamp)| (id, (path, FileStamp { len: stamp.len, modified: stamp.modified, windows_file_id: stamp.windows_file_id })))
            .collect();
        self.workspaces = Tracked::new(app.workspaces.restore());
        self.tiff_remembered = app.tiff.restore();
        self.nudge_bundle = crate::nudge_bundle::NudgeBundle::from_handoff_serial(app.nudge_serial);
        self.data_set_preview = crate::panels::apply_data_set_ui::PreviewState::from_handoff(app.data_set_preview_remembered);
        self.rebind_prepared_session_views();
        Ok(())
    }

    fn park_staged_session(&mut self, revision: &str, owner: crate::update_file_ownership::UpdateFileOwnership) {
        self.update_receiver = Some(crate::update_receiver::ReceiverState::StagedSession { revision: revision.to_owned(), owner });
        self.ctx.request_repaint();
    }

    fn rebind_prepared_session_views(&mut self) {
        // Recreate the receiver's derived caches, which might use the same IDs.
        self.canvases.clear();
        self.raster_logs.clear();
        self.navigator_textures.clear();
        self.display_memo.clear();
        self.navigator_gpu.clear();
        self.navigator_plain.clear();
        self.streams.clear();
        self.info_samplers = None;
        self.bounds_cache.clear();
        self.proxy = None;
        self.proxy_uploaded = None;
        self.tone_hist = None;
        self.doc_hist = None;
        self.doc_hist_preview = None;
        self.hist_uncached = None;
        self.hist_sel_key = None;
        self.type_layout = None;
        self.clone_preview = None;
        self.info_sample = None;
        self.info_cmyk_sample = None;
        self.brush_tip = None;
        self.snap_cache = Default::default();
        self.doc_queries = Default::default();
        self.menu_model = None;
        self.toolbar_slots = Default::default();
        self.dock_model = Default::default();
        self.preset_art = Default::default();
        self.canvas_tools = Default::default();
        self.autosave = craft::platform::autosave::Autosave::new(None);
        self.commands_run = self.commands_run.wrapping_add(1);
        // Otherwise the first view sync interprets imported tabs as new tabs and
        // clears valid continuation fields such as the selected Path.
        self.view_docs = self.session.documents().iter().map(|state| state.doc.id).collect();
        self.path_document = self.session.active().map(|state| (state.doc.id, state.revision, std::sync::Arc::downgrade(&state.doc)));
        self.sync_views();
    }

    /// Seal the source against further input on the same UI turn as the final
    /// comparison. A late edit or presentation change leaves the source live.
    pub fn freeze_handoff_source(&mut self, source: &str, target: &str, revision: &str, operations: usize) -> Result<bool, String> {
        if self.source_handoff_is_fenced() {
            return Err("the source editor already has a handoff fence".into());
        }
        let current = self.export_handoff_checkpoint(source, target)?;
        if self.session.handoff_recorded_operations() != Some(operations) || blake3::hash(&current).to_hex().as_str() != revision {
            return Ok(false);
        }
        self.source_handoff_fence = Some(SourceFence { revision: revision.to_owned(), publication_started: false, retirement_approved: false, problem: None });
        self.ctx.request_repaint();
        Ok(true)
    }

    /// The coordinator calls this immediately before writing any decision
    /// that could give the target authority. A failed or lost write reply is
    /// treated as indeterminate, so ordinary cancellation can no longer thaw A.
    pub fn begin_handoff_source_publication(&mut self, revision: &str) -> Result<(), String> {
        let fence = self.source_handoff_fence.as_mut().ok_or("the source editor is not fenced")?;
        if fence.revision != revision || fence.publication_started {
            return Err("the writer decision does not match the pending source fence".into());
        }
        fence.publication_started = true;
        self.end_session_update_cancellation();
        Ok(())
    }

    /// Release a fence before ownership publication has been attempted.
    pub fn cancel_handoff_source_before_publication(&mut self, revision: &str) -> bool {
        if self.source_handoff_fence.as_ref().is_none_or(|fence| fence.revision != revision || fence.publication_started) {
            return false;
        }
        self.source_handoff_fence = None;
        self.ctx.request_repaint();
        true
    }

    /// Desktop admission uses this before capturing or comparing a checkpoint.
    pub fn session_handoff_ready(&self) -> Result<(), String> {
        self.handoff_idle()
    }

    pub(crate) fn source_handoff_can_cancel(&self) -> bool {
        self.source_handoff_fence.as_ref().is_some_and(|fence| !fence.publication_started)
    }

    /// Only call while the desktop holds both the source registration and the
    /// idle target lease and has verified that no writer grant exists.
    pub fn release_unpublished_handoff_source(&mut self, revision: &str) -> bool {
        if self.source_handoff_fence.as_ref().is_none_or(|fence| fence.revision != revision || !fence.publication_started || fence.retirement_approved) {
            return false;
        }
        self.source_handoff_fence = None;
        self.ctx.request_repaint();
        true
    }

    /// The desktop supplies the exact revision after B acknowledges activation.
    pub fn retire_handoff_source(&mut self, revision: &str) -> bool {
        if !self.source_handoff_work_drained() {
            return false;
        }
        let Some(fence) = self.source_handoff_fence.as_mut() else { return false };
        if fence.revision != revision || !fence.publication_started {
            return false;
        }
        fence.retirement_approved = true;
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        true
    }

    pub fn mark_handoff_source_problem(&mut self, revision: &str, error: String) {
        if let Some(fence) = &mut self.source_handoff_fence
            && fence.revision == revision
        {
            fence.problem = Some(error);
            self.ctx.request_repaint();
        }
    }

    pub(crate) fn source_handoff_may_close(&self) -> bool {
        self.source_handoff_fence.as_ref().is_some_and(|fence| fence.retirement_approved) && self.source_handoff_work_drained()
    }

    fn source_handoff_work_drained(&self) -> bool {
        // Freeze already checked editing gestures, dialogs and continuations.
        // Raw buttons and modifiers can no longer start work and therefore
        // cannot hold the old editor open after the exact activation.
        !self.window_lost()
            && !self.saving()
            && !self.printing()
            && self.session.update_file_workers_idle()
            && self.prefs_rt.handoff_quiescent(self.services.recover.is_some())
    }

    pub(crate) fn show_source_handoff_status(&mut self, ui: &mut egui::Ui) {
        let Some(fence) = &self.source_handoff_fence else { return };
        if let Some(error) = &fence.problem {
            ui.label(error);
        }
        if self.session_update_can_cancel() && ui.button(tl!("Cancel update")).clicked() {
            self.cancel_session_update();
        }
    }

    pub(crate) fn source_handoff_is_fenced(&self) -> bool {
        self.source_handoff_fence.is_some()
    }

    pub(crate) fn update_input_refusal(&self) -> Option<&'static str> {
        if self.source_handoff_is_fenced() {
            Some(tl!("Waiting for the updated editor to accept this session."))
        } else {
            self.update_receiver_is_parked().then(crate::update_receiver::waiting_message)
        }
    }

    /// Read-only admission; no implicit finish/cancel, frame pump, file IO or worker drain.
    /// Unsupported pending semantics retain the entire source session in A.
    pub(crate) fn handoff_idle(&self) -> Result<(), String> {
        if self.update_receiver_is_parked()
            || self.update_open_completion.is_some()
            || !self.unconfirmed_update_saves.is_empty()
            || self.update_save_as_destination.is_some()
        {
            return Err("app handoff: an update file transition is still open".into());
        }
        if self.session.documents().len() > MAX_DOCUMENTS
            || self.ui.windows.len() > 256
            || self.ui.document_windows.docked.len() + self.ui.document_windows.floating.len() > 256
        {
            return Err("app handoff: document or canvas count exceeds finite admission bound".into());
        }
        if self.dialog_open()
            || self.file_dialog.is_some()
            || self.discard.is_some()
            || self.parked_save.is_some()
            || !self.held_opens.is_empty()
            || !self.held_memory_prompts.is_empty()
            || !self.prompt_order.is_empty()
            || self.held_record_again.is_some()
            || self.held_insert_menu.is_some()
            || self.allow_close
            || !self.paused_playbacks.handoff_quiescent()
            || !self.framework.handoff_quiescent()
            || !self.prefs_rt.handoff_quiescent(self.services.recover.is_some())
            || !self.smart_svg.handoff_quiescent()
        {
            return Err("app handoff: dialog, recovery discovery, pending settings or continuation is not quiescent".into());
        }
        if self.run_depth != 0
            || self.programmatic_playback
            || !self.session.update_file_workers_idle()
            || self.window_lost
            || self.window_recovery_retry.is_some()
            || !self.jobs.opens.is_empty()
            || !self.jobs.saves.is_empty()
            || !self.jobs.batches.is_empty()
            || self.jobs.place.is_some()
            || self.jobs.focus.is_some()
            || self.jobs.close_after_saves
            || !self.jobs.caf_settings.is_empty()
            || !self.redraws.is_empty()
            || self.hist_job.is_some()
            || self.streams.values().any(|stream| stream.busy())
            || !self.raw_redevelop.is_empty()
        {
            return Err("app handoff: command, worker, recovery or job is still active".into());
        }
        if self.filter_preview_worker.busy() || self.input_queued_for.is_some() || !self.handoff_control_quiescent() {
            return Err("app handoff: preview worker, injected input or control continuation is pending".into());
        }
        if self.ctx.input(|input| input.pointer.any_down() || !input.keys_down.is_empty() || !input.modifiers.is_none())
            || self.held_erase
            || self.brush_resize.active()
            || self.move_mods.is_active()
            || self.opacity_keys != craft::behavior::DigitKeys::default()
            || self.stylus.tool_before_eraser.is_some()
            || self.canvas_tools.paint.stroke.is_some()
            || self.canvas_tools.mover.dragging()
            || self.canvas_tools.selection.outline_open()
            || self.canvas_tools.selection.drag_offset().is_some()
            || self.canvas_tools.retouch.press().is_some()
            || self.canvas_tools.retouch.drag_offset().is_some()
            || crate::gradient_ui::editing(self)
            || self.distort.active()
        {
            return Err("app handoff: active gesture, temporary tool or partial opacity key sequence is unsupported".into());
        }
        // A gesture can live in another canvas, not only the currently active primary view.
        let windows = self
            .ui
            .windows
            .iter()
            .map(|window| window.id)
            .chain(self.ui.document_windows.docked.iter().map(|group| group.id))
            .chain(self.ui.document_windows.floating.iter().map(|(group, _)| group.id))
            .collect::<HashSet<_>>();
        for idx in 0..self.session.documents().len() {
            let main = crate::canvas::document_display::CanvasHost::main(idx);
            if ToolHost::in_gesture(&self.ctx, main.canvas_id())
                || windows.iter().any(|id| ToolHost::in_gesture(&self.ctx, crate::canvas::document_display::CanvasHost { idx, window: Some(*id) }.canvas_id()))
            {
                return Err("app handoff: a document canvas still owns a gesture".into());
            }
        }
        if self.live_stroke.is_some()
            || self.trail.is_some()
            || !self.remove_pending.is_empty()
            || self.remove_pending_target.is_some()
            || self.remove_trail.is_some()
            || self.move_preview.is_some()
            || self.blend_preview.is_some()
            || self.reorder_preview.is_some()
            || self.patch_preview.is_some()
            || self.cam_preview.is_some()
            || self.live_adjust.is_some()
            || self.frame_preview.is_some()
            || !self.drop_places.is_empty()
            || self.guide_edit.is_some()
            || self.filter_preview.is_some()
            || self.adjust_open.is_some()
            || self.adjust_session.is_some()
            || self.dialog_dropper.is_some()
            || self.layer_style_child.is_some()
            || !self.color_targets.is_empty()
            || !self.color_answers.is_empty()
            || self.screen_pick.busy()
            || self.caf.is_some()
            || self.liquify.is_some()
            || self.gallery.is_some()
            || self.vanishing.is_some()
            || self.layer_style_target.is_some()
            || self.select_mask_target.is_some()
            || self.guide_layout_doc.is_some()
            || self.export_open.is_some()
            || self.pattern_fill.session.is_some()
            || self.color_range.is_some()
            || self.adjust_preview.is_some()
            || self.live_adjust_preview.is_some()
            || self.transform_preview.is_some()
            || self.transform_area.is_some()
            || self.transform_preparing.is_some()
            || self.text_style_preview.is_some()
            || self.style_preview.is_some()
            || self.solid_fill_preview.is_some()
            || self.shape_fill_preview.is_some()
            || self.raw.is_some()
            || self.raw_reply.is_some()
            || !self.raw_shelf.is_empty()
            || self.wide_angle.is_some()
            || !self.color_picker_live.is_empty()
            || self.after_transform_commit.is_some()
            || self.layer_box.is_some()
            || !self.finished_pens.is_empty()
            || self.type_box_preview.is_some()
            || self.type_font_preview.is_some()
            || self.type_transform_preview.is_some()
            || self.color_picker_preview.is_some()
        {
            return Err("app handoff: uncommitted preview, operation or canvas continuation is unsupported".into());
        }
        if self.move_pick.is_some()
            || self.pending_reveal.is_some()
            || self.layers_rename.is_some()
            || self.find_layers_focus
            || !self.smart_filter_picks.is_empty()
            || self.os_clip_sig.is_some()
            || self.os_clip_svg.is_some()
            || self.clip_external
            || self.clip_read_for_paste
            || !self.clip_unmirrored
        {
            return Err("app handoff: pending layer action or OS clipboard relationship is unsupported".into());
        }
        Ok(())
    }

    /// Export while A is idle, without freezing it. The coordinator must freeze/re-export and
    /// compare the exact OUTER payload revision before commit to include edits made during B startup.
    pub fn export_handoff_checkpoint(&self, source: &str, target: &str) -> Result<Vec<u8>, String> {
        self.handoff_idle()?;
        let (ui, app) = self.capture_handoff_sidecars()?;
        let transfer = self.session.export_handoff_transfer(source.into(), target.into()).map_err(|error| error.to_string())?;
        let envelope =
            Envelope { version: VERSION, transfer_digest: blake3::hash(&transfer).to_hex().to_string(), transfer: Base64Payload::new(&transfer)?, ui, app };
        encode_envelope(&envelope)
    }

    fn capture_handoff_sidecars(&self) -> Result<(UiHandoff, AppSidecars), String> {
        let ui = crate::handoff::export(&self.ui)?;
        crate::handoff::validate_session(&self.ui, &self.session)?;
        Ok((ui, AppSidecars::capture(self)?))
    }
}

/// Read document copies from the independently validated payload. This never attaches the
/// session to an editor, adopts a writer grant, or returns its original save destinations.
pub fn session_recovery_document_copies(bytes: &[u8]) -> Result<Vec<std::sync::Arc<photocraft_doc::Document>>, String> {
    let envelope: RecoveryEnvelope = decode_envelope(bytes, "session", |envelope: &mut RecoveryEnvelope| &mut envelope.session)?;
    if envelope.version != RECOVERY_VERSION {
        return Err("the recovery snapshot uses an unsupported editing session format".into());
    }
    validate_recovery_binding(&envelope.receiver_build, &envelope.adoption_revision)?;
    let native = decode_recovery_documents(&envelope)?;
    Ok(native.documents().iter().map(|state| state.doc.clone()).collect())
}

fn decode_recovery_documents(envelope: &RecoveryEnvelope) -> Result<photocraft_engine::CoreSession, String> {
    let bytes = STANDARD.decode(&envelope.session).map_err(|error| error.to_string())?;
    photocraft_engine::install().map_err(|error| error.to_string())?;
    photocraft_engine::CoreSession::import_handoff_recovery(&bytes).map_err(|error| error.to_string())
}

fn validate_recovery_binding(receiver_build: &str, adoption: &str) -> Result<(), String> {
    if [receiver_build, adoption].iter().any(|digest| digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)))
    {
        return Err("the receiver recovery binding must use exact build and adoption digests".into());
    }
    Ok(())
}

/// Serialize the ordinary padded base64 JSON string in chunks from the native bytes.
struct Base64Payload<'a>(&'a [u8]);

impl<'a> Base64Payload<'a> {
    fn new(bytes: &'a [u8]) -> Result<Self, String> {
        // The other envelope fields need space too.
        if base64::encoded_len(bytes.len(), true).is_none_or(|length| length >= MAX_SESSION_HANDOFF_BYTES) {
            return Err(ENVELOPE_TOO_LARGE.into());
        }
        Ok(Self(bytes))
    }
}

impl Serialize for Base64Payload<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&Base64Display::new(self.0, &STANDARD))
    }
}

struct EnvelopeBuffer {
    bytes: Vec<u8>,
    limit: usize,
}

impl Write for EnvelopeBuffer {
    fn write(&mut self, chunk: &[u8]) -> io::Result<usize> {
        let len = self.bytes.len();
        if chunk.len() > self.limit - len {
            return Err(io::Error::other(ENVELOPE_TOO_LARGE));
        }
        let needed = len + chunk.len();
        let capacity = self.bytes.capacity();
        if needed > capacity {
            let next = capacity.saturating_mul(2).max(needed).min(self.limit);
            self.bytes.try_reserve_exact(next - len).map_err(io::Error::other)?;
        }
        self.bytes.extend_from_slice(chunk);
        Ok(chunk.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn encode_envelope(envelope: &impl Serialize) -> Result<Vec<u8>, String> {
    encode_envelope_with_limit(envelope, MAX_SESSION_HANDOFF_BYTES)
}

fn encode_envelope_with_limit(envelope: &impl Serialize, limit: usize) -> Result<Vec<u8>, String> {
    let mut output = EnvelopeBuffer { bytes: Vec::new(), limit };
    serde_json::to_writer(&mut output, envelope).map_err(|error| error.to_string())?;
    Ok(output.bytes)
}

impl AppSidecars {
    fn capture(app: &PhotocraftApp) -> Result<Self, String> {
        let mut save_dirs = app.save_dirs.iter().map(|(id, path)| (*id, path.clone())).collect::<Vec<_>>();
        let mut disk_stamps = app
            .disk_stamps
            .iter()
            .map(|(id, (path, stamp))| (*id, path.clone(), Stamp { len: stamp.len, modified: stamp.modified, windows_file_id: stamp.windows_file_id }))
            .collect::<Vec<_>>();
        save_dirs.sort_unstable_by_key(|(id, _)| id.0);
        disk_stamps.sort_unstable_by_key(|(id, ..)| id.0);
        let sidecars = Self {
            last_stroke_end: app.last_stroke_end,
            save_dirs,
            disk_stamps,
            workspaces: WorkspaceSidecar { stored: app.workspaces.set.clone(), builtin: app.workspaces.set.builtin.clone() },
            tiff: TiffRemembered::capture(app.tiff_remembered),
            nudge_serial: app.nudge_bundle.handoff_serial(app.ctx().input(|input| input.time), crate::nudge_bundle::pause(app))?,
            data_set_preview_remembered: app.data_set_preview.export_handoff()?,
        };
        let bytes = serde_json::to_vec(&sidecars).map_err(|error| error.to_string())?;
        if bytes.len() > MAX_APP_BYTES {
            return Err("app handoff: app sidecars exceed metadata bound".into());
        }
        let decoded: Self = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
        if decoded.workspaces.restore() != *app.workspaces {
            return Err("app handoff: workspace codec omits unsupported native meaning".into());
        }
        decoded.validate(&app.session)?;
        Ok(decoded)
    }

    fn validate(&self, session: &photocraft_engine::CoreSession) -> Result<(), String> {
        if serde_json::to_vec(self).map_err(|error| error.to_string())?.len() > MAX_APP_BYTES
            || self.save_dirs.len() > MAX_DOCUMENTS
            || self.disk_stamps.len() > MAX_DOCUMENTS
        {
            return Err("app handoff: app metadata exceeds bound".into());
        }
        let exists = |id: DocId| session.documents().iter().any(|state| state.doc.id == id);
        if self.last_stroke_end.is_some_and(|(id, point)| !exists(id) || point.iter().any(|value| !value.is_finite()) || !(0.0..=1.0).contains(&point[2])) {
            return Err("app handoff: invalid Shift-stroke endpoint".into());
        }
        let mut seen = HashSet::new();
        for (id, path) in &self.save_dirs {
            let path = path.to_str().ok_or("app handoff: non-Unicode Save As directory unsupported")?;
            if !exists(*id) || !seen.insert(*id) || path.is_empty() || path.len() > MAX_PATH_BYTES || path.contains('\0') {
                return Err("app handoff: invalid or duplicate Save As directory context".into());
            }
        }
        seen.clear();
        for (id, path, _) in &self.disk_stamps {
            if !exists(*id) || !seen.insert(*id) || path.is_empty() || path.len() > MAX_PATH_BYTES || path.contains('\0') {
                return Err("app handoff: invalid or duplicate file-change stamp context".into());
            }
        }
        if self.nudge_serial == u64::MAX {
            return Err("app handoff: exhausted nudge history serial".into());
        }
        // These paths and stamps are semantic metadata only. No path is read/written here;
        // B's original service authorization still gates every later Save/Export operation.
        Ok(())
    }
}

/// Build the comparison value without decoding a second copy of the payload string.
struct EnvelopeMetadata(&'static str);

impl<'de> Visitor<'de> for EnvelopeMetadata {
    type Value = Value;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a session handoff envelope")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut fields = serde_json::Map::new();
        while let Some(name) = map.next_key::<String>()? {
            let value = if name == self.0 {
                map.next_value::<IgnoredAny>()?;
                Value::String(String::new())
            } else {
                map.next_value()?
            };
            fields.insert(name, value);
        }
        Ok(Value::Object(fields))
    }
}

fn decode_envelope<T: DeserializeOwned + Serialize>(bytes: &[u8], payload_field: &'static str, payload: impl Fn(&mut T) -> &mut String) -> Result<T, String> {
    if bytes.len() > MAX_SESSION_HANDOFF_BYTES {
        return Err(ENVELOPE_TOO_LARGE.into());
    }
    // Strict typed decoding still validates the payload's type, required presence
    // and uniqueness. An owned String round-trips exactly through JSON.
    let mut envelope: T = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    let mut decoder = serde_json::Deserializer::from_slice(bytes);
    let mut given = serde::Deserializer::deserialize_map(&mut decoder, EnvelopeMetadata(payload_field)).map_err(|error| error.to_string())?;
    decoder.end().map_err(|error| error.to_string())?;

    let original_payload = std::mem::take(payload(&mut envelope));
    // Compare wire numbers on both sides: to_value(f32) widens its binary value to f64,
    // unlike the JSON writer's shortest f32 decimal, and can reject an unchanged camera.
    let mut encoded: Value = serde_json::from_slice(&serde_json::to_vec(&envelope).map_err(|error| error.to_string())?).map_err(|error| error.to_string())?;
    for value in [&mut given, &mut encoded] {
        if let Some(ui) = value.get_mut("ui") {
            crate::handoff::canonical(ui);
        }
    }
    if encoded != given {
        return Err("app handoff: envelope fields were omitted, defaulted or changed during decoding".into());
    }
    *payload(&mut envelope) = original_payload;
    Ok(envelope)
}

fn decode_transfer(bytes: &[u8], source: &str, target: &str) -> Result<(UiHandoff, AppSidecars, Transfer), String> {
    let envelope: Envelope = decode_envelope(bytes, "transfer", |envelope: &mut Envelope| &mut envelope.transfer)?;
    if envelope.version != VERSION {
        return Err("app handoff: unsupported envelope version".into());
    }
    let transfer_bytes = STANDARD.decode(envelope.transfer).map_err(|error| error.to_string())?;
    if blake3::hash(&transfer_bytes).to_hex().as_str() != envelope.transfer_digest {
        return Err("app handoff: transfer bytes do not match envelope digest".into());
    }
    photocraft_engine::install().map_err(|error| error.to_string())?;
    let transfer = Transfer::decode(&transfer_bytes, source, target).map_err(|error| error.to_string())?;
    Ok((envelope.ui, envelope.app, transfer))
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_engine::handoff::ReplayStatus;
    use serde_json::json;

    fn recorded_app() -> Box<PhotocraftApp> {
        let mut session = photocraft_engine::Session::new();
        session.execute("file.new", json!({"name":"Synthetic handoff", "width":16, "height":16, "background":"transparent"})).unwrap();
        let mut app = PhotocraftApp::new(session, crate::Services::default());
        app.sync_views();
        let ctx = app.ctx().clone();
        crate::prefs_ui::tick(&mut app, &ctx, std::time::Instant::now());
        app.session.begin_handoff_recording().unwrap();
        app.session.execute("paint.bucket", json!({"x":2, "y":2, "color":"#a04340", "antiAlias":false})).unwrap();
        app.session.execute("edit.undo", json!({})).unwrap();
        app
    }

    #[test]
    fn recovery_document_copies_read_content_without_restoring_the_session() {
        let app = recorded_app();
        let original = app.session.active().unwrap().doc.clone();
        let bytes = app.export_current_session_recovery(&"a".repeat(64), &"b".repeat(64)).unwrap();

        let copies = session_recovery_document_copies(&bytes).unwrap();
        assert_eq!(copies.len(), 1);
        assert_eq!(copies[0].name, original.name);
        assert_eq!(copies[0].size, original.size);
        assert!(session_recovery_document_copies(&bytes[..bytes.len() - 1]).is_err());
    }

    #[test]
    fn target_rehearses_recorded_history_and_retains_desktop_context() {
        let mut source = recorded_app();
        let original = source.session.active().unwrap().doc.clone();
        let doc_id = original.id;
        source.last_stroke_end = Some((doc_id, [3.0, 4.0, 0.75]));
        source.save_dirs.insert(doc_id, PathBuf::from("synthetic-save-directory"));
        source.ui.selected_path = Some("Synthetic remembered path".into());
        source.ui.views[0].zoom = 2.25;
        source.ui.views[0].center = [3.0, 4.0];
        source.ui.views[0].clear_pending();
        let bytes = source.export_handoff_checkpoint("fixture-A", "fixture-B").unwrap();
        assert_eq!(bytes, source.export_handoff_checkpoint("fixture-A", "fixture-B").unwrap());

        let (mut native, ui, app, replay) = prepare_checkpoint(&bytes, "fixture-A", "fixture-B", || false).unwrap();
        assert_eq!(replay.status, ReplayStatus::UnchangedUnderChecks);
        assert_eq!(replay.completed_operations, 2);
        assert_eq!(ui.selected_path, source.ui.selected_path);
        assert_eq!(ui.views[0].zoom, 2.25);
        assert_eq!(ui.views[0].center, source.ui.views[0].center);
        assert_eq!(app.last_stroke_end, source.last_stroke_end);
        assert_eq!(app.save_dirs, vec![(doc_id, PathBuf::from("synthetic-save-directory"))]);
        assert_eq!(*source.workspaces, app.workspaces.restore());
        let before_redo = native.active().unwrap().doc.clone();
        native.execute("edit.redo", json!({})).unwrap();
        assert!(!std::sync::Arc::ptr_eq(&before_redo, &native.active().unwrap().doc));
        assert!(std::sync::Arc::ptr_eq(&original, &source.session.active().unwrap().doc));
        assert_eq!(bytes, source.export_handoff_checkpoint("fixture-A", "fixture-B").unwrap());
    }

    #[test]
    fn restored_target_session_keeps_its_history_and_stays_parked() {
        let mut source = recorded_app();
        let original = source.session.active().unwrap().doc.clone();
        source.ui.selected_path = Some("Retained path panel choice".into());
        source
            .disk_stamps
            .insert(original.id, ("synthetic.pcraft".into(), FileStamp { len: 128, modified: Some(SystemTime::UNIX_EPOCH), windows_file_id: Some((21, 42)) }));
        source.ui.views[0].zoom = 2.5;
        source.ui.views[0].clear_pending();
        let bytes = source.export_handoff_checkpoint("fixture-A", "fixture-B").unwrap();

        let folder = tempfile::tempdir().unwrap();
        let owner = crate::update_file_ownership::UpdateFileOwnership::new(folder.path()).unwrap();
        let mut receiver = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let (_send, offers) = std::sync::mpsc::sync_channel(1);
        receiver.wait_for_explicit_update(owner, offers).unwrap();

        let rejected = prepare_session_handoff(&bytes, "fixture-A", "fixture-B", || false).unwrap();
        let mut wrong = rejected.verification().clone();
        wrong.replay.revision = "45".repeat(32);
        assert!(receiver.stage_prepared_session_handoff(rejected, &wrong).is_err());
        assert!(receiver.session.documents().is_empty());
        assert!(receiver.update_receiver_is_waiting());

        let prepared = prepare_session_handoff(&bytes, "fixture-A", "fixture-B", || false).unwrap();
        let verified = prepared.verification().clone();
        receiver.stage_prepared_session_handoff(prepared, &verified).unwrap();
        assert_eq!(receiver.staged_session_handoff_revision(), Some(verified.envelope_revision.as_str()));
        let restored = receiver.session.active().unwrap();
        assert_eq!(restored.doc.id, original.id);
        assert_eq!(restored.history.past_len(), source.session.active().unwrap().history.past_len());
        assert!(restored.history.can_redo());
        assert_eq!(receiver.ui.selected_path, source.ui.selected_path);
        assert_eq!(receiver.ui.views[0].zoom, 2.5);
        assert_eq!(receiver.disk_stamps, source.disk_stamps);
        assert!(receiver.run("edit.redo", json!({})).is_err());
        assert!(receiver.open_path("synthetic-no-read.pcraft").is_err());
        assert!(receiver.reserve_update_save("synthetic-no-write.pcraft", false).is_err());
        assert!(matches!(crate::discard_ui::close_decision(&mut receiver), craft::ui::shell::embed::CloseDecision::Hold));
        assert!(std::sync::Arc::ptr_eq(&original, &source.session.active().unwrap().doc));
    }

    #[test]
    fn streamed_envelope_matches_the_existing_wire_and_refuses_at_the_limit() {
        // More than one base64 chunk, with a short tail that requires padding.
        let plain = vec![0xad; 8194];
        let previous = serde_json::to_vec(&(STANDARD.encode(&plain), "camera")).unwrap();
        let streamed = (Base64Payload::new(&plain).unwrap(), "camera");
        assert_eq!(encode_envelope_with_limit(&streamed, previous.len()).unwrap(), previous);
        assert!(encode_envelope_with_limit(&streamed, previous.len() - 1).unwrap_err().contains(ENVELOPE_TOO_LARGE));

        // Refuse while streaming the payload too, before the closing quote or sidecars.
        let encoded_length = base64::encoded_len(plain.len(), true).unwrap();
        assert!(encode_envelope_with_limit(&streamed, encoded_length / 2).unwrap_err().contains(ENVELOPE_TOO_LARGE));
    }

    #[test]
    fn comparing_envelope_metadata_keeps_strict_payload_and_wire_validation() {
        #[derive(Deserialize, Serialize)]
        #[serde(deny_unknown_fields)]
        struct Fixture {
            payload: String,
            optional: Option<String>,
            zoom: f32,
        }

        let decode = |bytes: &[u8]| decode_envelope(bytes, "payload", |fixture: &mut Fixture| &mut fixture.payload);
        let accepted = decode(br#"{"payload":"Y\u0051==","optional":null,"zoom":0.1}"#).unwrap();
        assert_eq!(accepted.payload, "YQ==");
        assert_eq!(accepted.zoom, 0.1);
        for invalid in [
            br#"{"payload":"YQ==","zoom":0.1}"#.as_slice(),
            br#"{"payload":"YQ==","payload":"Yg==","optional":null,"zoom":0.1}"#,
            br#"{"payload":1,"optional":null,"zoom":0.1}"#,
            br#"{"optional":null,"zoom":0.1}"#,
            br#"{"payload":"YQ==","optional":null,"zoom":0.1,"unknown":true}"#,
            br#"{"payload":"YQ==","optional":null,"zoom":0.1} null"#,
        ] {
            assert!(decode(invalid).is_err(), "{}", String::from_utf8_lossy(invalid));
        }
    }

    fn settle_recovery_write(recovery: &mut crate::update_receiver::recovery::ActiveSessionRecovery, app: &PhotocraftApp, time: std::time::Instant) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while recovery.writing() && std::time::Instant::now() < deadline {
            recovery.tick(app, time);
            std::thread::yield_now();
        }
        assert!(!recovery.writing());
    }

    #[test]
    fn staged_receiver_recovery_is_bound_to_the_target_and_exact_adoption() {
        let mut source = recorded_app();
        let receiver_build = "67".repeat(32);
        source.ui.selected_path = Some("Remembered target path context".into());
        let document = source.session.active().unwrap().doc.id;
        let original_rect = egui::Rect::from_min_size(egui::pos2(40.0, 80.0), egui::vec2(500.0, 350.0));
        source.ui.document_windows.new_window_for(&document, original_rect);
        let bytes = source.export_handoff_checkpoint("fixture-A", &receiver_build).unwrap();
        let prepared = prepare_session_handoff(&bytes, "fixture-A", &receiver_build, || false).unwrap();
        let verification = prepared.verification().clone();

        let folder = tempfile::tempdir().unwrap();
        let owner = crate::update_file_ownership::UpdateFileOwnership::new(folder.path()).unwrap();
        let mut target = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let (_send, offers) = std::sync::mpsc::sync_channel(1);
        target.wait_for_explicit_update(owner.clone(), offers).unwrap();
        target.stage_prepared_session_handoff(prepared, &verification).unwrap();
        let baseline = target.export_staged_session_recovery(&receiver_build).unwrap();
        drop(target);

        let mut restarted = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let (_send, offers) = std::sync::mpsc::sync_channel(1);
        restarted.wait_for_explicit_update(owner, offers).unwrap();
        let revision = &verification.envelope_revision;
        assert!(restarted.restore_staged_session_recovery(&baseline, &"89".repeat(32), revision).is_err());
        assert!(restarted.restore_staged_session_recovery(&baseline, &receiver_build, &"12".repeat(32)).is_err());
        assert!(restarted.session.documents().is_empty());
        let (request, sessions) = std::sync::mpsc::sync_channel(1);
        let (reply, result) = std::sync::mpsc::channel();
        restarted.receive_update_session(sessions).unwrap();
        request
            .try_send(crate::update_receiver::UpdateSessionRequest::Recover {
                checkpoint: Some(baseline),
                receiver_build: receiver_build.clone(),
                adoption_revision: revision.clone(),
                reply,
            })
            .unwrap_or_else(|_| panic!("receiver lost its recovery request"));
        let context = restarted.ctx().clone();
        restarted.poll_update_receiver(&context);
        result.try_recv().unwrap().unwrap();
        assert_eq!(restarted.staged_session_handoff_revision(), Some(revision.as_str()));
        assert_eq!(restarted.ui.selected_path, source.ui.selected_path);
        assert!(restarted.session.active().unwrap().history.can_redo());
        assert_eq!(restarted.session.handoff_recorded_operations(), Some(2));
        assert!(restarted.run("edit.redo", json!({})).is_err());

        let (writes, observed) = std::sync::mpsc::channel();
        let attempts = std::sync::atomic::AtomicUsize::new(0);
        let writer: crate::update_receiver::SessionRecoveryWrite = std::sync::Arc::new(move |previous, bytes| {
            writes.send((previous, bytes.to_vec())).map_err(|error| error.to_string())?;
            let attempt = attempts.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if attempt == 0 { Err("synthetic ambiguous flush".into()) } else { Ok(previous + 1) }
        });
        let activate = |app: &mut PhotocraftApp, adoption_revision| {
            let (reply, result) = std::sync::mpsc::channel();
            request
                .try_send(crate::update_receiver::UpdateSessionRequest::Activate {
                    receiver_build: receiver_build.clone(),
                    adoption_revision,
                    sequence: 7,
                    write: writer.clone(),
                    os_events: None,
                    reply,
                })
                .unwrap_or_else(|_| panic!("receiver lost its activation request"));
            app.poll_update_receiver(&context);
            result.try_recv().unwrap()
        };
        assert!(activate(&mut restarted, "ab".repeat(32)).is_err());
        assert!(restarted.run("edit.redo", json!({})).is_err());
        activate(&mut restarted, revision.clone()).unwrap();
        assert!(!restarted.update_receiver_is_parked());
        assert!(restarted.update_file_ownership.is_some());
        let versions = restarted.editor_versions(true);
        assert_eq!(versions.editing, Some(photocraft_engine::build_info::VERSION));
        assert_eq!(versions.new_documents, versions.editing);
        let mut recovery = restarted.active_session_recovery.take().unwrap();
        let now = std::time::Instant::now();
        recovery.tick(&restarted, now);
        assert!(observed.try_recv().is_err());
        restarted.run("edit.redo", json!({})).unwrap();
        assert!(!restarted.session.active().unwrap().history.can_redo());
        let tick = |recovery: &mut crate::update_receiver::recovery::ActiveSessionRecovery, app: &PhotocraftApp, sec| {
            recovery.tick(app, now + std::time::Duration::from_secs(sec));
        };
        tick(&mut recovery, &restarted, 1);
        tick(&mut recovery, &restarted, 2);
        let first = observed.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        assert_eq!(first.0, 7);
        restarted.run("edit.undo", json!({})).unwrap();
        assert!(restarted.session.active().unwrap().history.can_redo());
        // The worker sends its observation before publishing the result. Allow
        // time for that acknowledgement, then drive the delayed retry.
        settle_recovery_write(&mut recovery, &restarted, now + std::time::Duration::from_secs(3));
        tick(&mut recovery, &restarted, 8);
        let retry = observed.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        assert_eq!(retry, first);
        settle_recovery_write(&mut recovery, &restarted, now + std::time::Duration::from_secs(9));
        tick(&mut recovery, &restarted, 10);
        let newest = observed.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        assert_eq!(newest.0, 8);
        let mut reopened = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let (_send, offers) = std::sync::mpsc::sync_channel(1);
        reopened.wait_for_explicit_update(crate::update_file_ownership::UpdateFileOwnership::new(folder.path()).unwrap(), offers).unwrap();
        reopened.restore_staged_session_recovery(&newest.1, &receiver_build, revision).unwrap();
        assert!(reopened.session.active().unwrap().history.can_redo());

        settle_recovery_write(&mut recovery, &restarted, now + std::time::Duration::from_secs(11));
        assert!(observed.try_recv().is_err());

        assert_camera_and_floating_layout_recover(folder.path(), &mut restarted, &mut recovery, &observed, (&receiver_build, revision), now, original_rect);
    }

    fn assert_camera_and_floating_layout_recover(
        folder: &std::path::Path,
        restarted: &mut PhotocraftApp,
        recovery: &mut crate::update_receiver::recovery::ActiveSessionRecovery,
        observed: &std::sync::mpsc::Receiver<(u64, Vec<u8>)>,
        target: (&str, &str),
        now: std::time::Instant,
        original_rect: egui::Rect,
    ) {
        let (receiver_build, revision) = target;
        // Canvas gestures can set these camera values without a document or command revision.
        let commands = restarted.commands_run;
        let edit = restarted.session.active().unwrap().revision;
        restarted.ui.views[0].zoom = 3.25;
        restarted.ui.views[0].center = [3.0, 7.0];
        restarted.ui.views[0].rotation = 17.0;
        recovery.tick(restarted, now + std::time::Duration::from_secs(12));
        recovery.tick(restarted, now + std::time::Duration::from_secs(13));
        let view_checkpoint = observed.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        assert_eq!(view_checkpoint.0, 9);
        assert_eq!(restarted.commands_run, commands);
        assert_eq!(restarted.session.active().unwrap().revision, edit);

        let mut view_reopened = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let (_send, offers) = std::sync::mpsc::channel();
        view_reopened.wait_for_explicit_update(crate::update_file_ownership::UpdateFileOwnership::new(folder).unwrap(), offers).unwrap();
        view_reopened.restore_staged_session_recovery(&view_checkpoint.1, receiver_build, revision).unwrap();
        assert_eq!(view_reopened.ui.views[0], restarted.ui.views[0]);
        assert_eq!(view_reopened.ui.document_windows.floating[0].1, original_rect);
        assert!(view_reopened.session.active().unwrap().history.can_redo());

        settle_recovery_write(recovery, restarted, now + std::time::Duration::from_secs(14));
        assert!(observed.try_recv().is_err());

        // Following a native floating window updates only the group rect.
        let moved = egui::Rect::from_min_size(egui::pos2(110.0, 150.0), egui::vec2(540.0, 410.0));
        restarted.ui.document_windows.floating[0].1 = moved;
        recovery.tick(restarted, now + std::time::Duration::from_secs(15));
        recovery.tick(restarted, now + std::time::Duration::from_secs(16));
        let layout_checkpoint = observed.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        assert_eq!(layout_checkpoint.0, 10);
        assert_eq!(restarted.commands_run, commands);
        assert_eq!(restarted.session.active().unwrap().revision, edit);

        let mut layout_reopened = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let (_send, offers) = std::sync::mpsc::sync_channel(1);
        layout_reopened.wait_for_explicit_update(crate::update_file_ownership::UpdateFileOwnership::new(folder).unwrap(), offers).unwrap();
        layout_reopened.restore_staged_session_recovery(&layout_checkpoint.1, receiver_build, revision).unwrap();
        assert_eq!(layout_reopened.ui.views[0], view_reopened.ui.views[0]);
        assert_eq!(layout_reopened.ui.document_windows.floating[0].1, moved);
        assert!(layout_reopened.session.active().unwrap().history.can_redo());
    }

    #[test]
    fn publishing_a_writer_decision_keeps_source_input_and_close_fenced() {
        let mut source = recorded_app();
        let bytes = source.export_handoff_checkpoint("fixture-A", "fixture-B").unwrap();
        let revision = blake3::hash(&bytes).to_hex().to_string();

        assert!(source.freeze_handoff_source("fixture-A", "fixture-B", &revision, 2).unwrap());
        assert!(source.begin_handoff_source_publication("wrong revision").is_err());
        assert!(source.cancel_handoff_source_before_publication(&revision));
        assert!(source.freeze_handoff_source("fixture-A", "fixture-B", &revision, 2).unwrap());
        let stop = std::sync::Arc::new(craft::update::Stop::default());
        source.observe_session_update(stop.clone(), |_| true);
        assert!(source.session_update_can_cancel());
        source.begin_handoff_source_publication(&revision).unwrap();
        assert!(!source.session_update_can_cancel());
        source.cancel_session_update();
        assert!(stop.check().is_ok());
        assert!(!source.cancel_handoff_source_before_publication(&revision));

        let active = source.session.active().unwrap().doc.clone();
        assert!(source.run("edit.redo", json!({})).is_err());
        assert!(source.open_path("synthetic-never-read.pcraft").is_err());
        assert!(source.reserve_update_save("synthetic-never-written.pcraft", false).is_err());
        assert!(std::sync::Arc::ptr_eq(&active, &source.session.active().unwrap().doc));

        let context = source.ctx().clone();
        let mut input = egui::RawInput { events: vec![egui::Event::Text("ignored while fenced".into())], ..Default::default() };
        eframe::App::raw_input_hook(&mut *source, &context, &mut input);
        assert!(input.events.is_empty());
        assert!(matches!(crate::discard_ui::close_decision(&mut source), craft::ui::shell::embed::CloseDecision::Hold));

        assert!(!source.retire_handoff_source("wrong revision"));
        assert!(matches!(crate::discard_ui::close_decision(&mut source), craft::ui::shell::embed::CloseDecision::Hold));
        assert_source_drains_printing_before_close(&mut source, &revision);
        assert!(source.run("edit.redo", json!({})).is_err());
        assert!(std::sync::Arc::ptr_eq(&active, &source.session.active().unwrap().doc));
    }

    fn assert_source_drains_printing_before_close(source: &mut PhotocraftApp, revision: &str) {
        let (finish, worker) = std::sync::mpsc::channel();
        let printing = source
            .session
            .start_job(
                "file.print",
                json!({}),
                "Print",
                false,
                move |_| {
                    let _ = worker.recv();
                    Ok(json!({}))
                },
                |_, result| Ok(result),
            )
            .unwrap();
        assert!(matches!(printing, photocraft_engine::jobs::Started::Job(_)));
        assert!(!source.retire_handoff_source(revision));
        assert!(matches!(crate::discard_ui::close_decision(source), craft::ui::shell::embed::CloseDecision::Hold));
        finish.send(()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while source.printing() {
            assert!(std::time::Instant::now() < deadline, "the print worker did not drain");
            source.session.poll_jobs();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(source.retire_handoff_source(revision));
        assert!(matches!(crate::discard_ui::close_decision(source), craft::ui::shell::embed::CloseDecision::Close));
    }

    #[test]
    fn checkpoint_refuses_partial_input_wrong_target_and_cancellation() {
        let mut source = recorded_app();
        let original = source.session.active().unwrap().doc.clone();
        let _ = source.opacity_keys.press(4, false, 1.0);
        assert!(source.export_handoff_checkpoint("fixture-A", "fixture-B").is_err());
        source.opacity_keys = Default::default();
        let bytes = source.export_handoff_checkpoint("fixture-A", "fixture-B").unwrap();
        assert!(verify_session_handoff(&bytes, "fixture-A", "unexpected-B", || false).is_err());
        assert!(verify_session_handoff(&bytes, "fixture-A", "fixture-B", || true).is_err());
        let report = verify_session_handoff(&bytes, "fixture-A", "fixture-B", || false).unwrap();
        assert_eq!(report.envelope_revision, blake3::hash(&bytes).to_hex().as_str());
        assert!(std::sync::Arc::ptr_eq(&original, &source.session.active().unwrap().doc));
    }
}
