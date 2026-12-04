//! Rolling checkpoints written only by the activated update editor.

use std::{
    collections::HashMap,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

use craft::{behavior::dock::DocumentWindows, ui::contract::Revision};
use photocraft_doc::DocId;

use super::SessionRecoveryWrite;
use crate::{
    PhotocraftApp,
    state::{DocWindow, View},
};

const CHECKPOINT_DELAY: Duration = Duration::from_secs(1);
const QUIET_RETRY: Duration = Duration::from_millis(250);
const FAILURE_RETRY: Duration = Duration::from_secs(5);

struct SessionRevision {
    documents: Vec<Revision>,
    order: u64,
    active: u64,
    preferences: u64,
    commands: u64,
    views: Vec<View>,
    windows: Vec<DocWindow>,
    window_views: HashMap<u64, View>,
    document_windows: DocumentWindows<DocId>,
}

impl SessionRevision {
    fn capture(app: &PhotocraftApp) -> Self {
        Self {
            documents: app.session.documents().iter().map(|document| document.revision()).collect(),
            order: app.session.documents_generation(),
            active: app.session.active_generation(),
            preferences: app.session.prefs.rev(),
            commands: app.commands_run,
            views: app.ui.views.clone(),
            windows: app.ui.windows.clone(),
            window_views: app.ui.window_views.clone(),
            document_windows: app.ui.document_windows.clone(),
        }
    }

    fn is_current(&self, app: &PhotocraftApp) -> bool {
        self.order == app.session.documents_generation()
            && self.active == app.session.active_generation()
            && self.preferences == app.session.prefs.rev()
            && self.commands == app.commands_run
            && self.documents.iter().copied().eq(app.session.documents().iter().map(|document| document.revision()))
            && self.views == app.ui.views
            && self.window_views == app.ui.window_views
            // The OS can move or resize a floating window without changing a
            // camera, document or command revision.
            && self.document_windows == app.ui.document_windows
            && self.windows.iter().map(saved_window).eq(app.ui.windows.iter().map(saved_window))
    }
}

// View commands and pointer gestures can change the camera without a document
// edit. Observe the persisted window state without treating OS focus as an edit.
fn saved_window(window: &DocWindow) -> (u64, usize, &View, bool, bool, Option<[f32; 2]>) {
    (window.id, window.document, &window.view, window.open, window.floating, window.position)
}

struct Capture {
    revision: SessionRevision,
    // Keep the serializer's allocation when sharing an immutable retry with the worker.
    bytes: Arc<Vec<u8>>,
}

pub(crate) struct ActiveSessionRecovery {
    receiver_build: String,
    adoption: String,
    sequence: u64,
    write: SessionRecoveryWrite,
    acknowledged: SessionRevision,
    capture: Option<Capture>,
    receipt: Option<mpsc::Receiver<Result<u64, String>>>,
    due: Option<Instant>,
    last_error: Option<String>,
}

impl ActiveSessionRecovery {
    pub(super) fn new(app: &PhotocraftApp, receiver_build: String, adoption: String, sequence: u64, write: SessionRecoveryWrite) -> Self {
        Self {
            receiver_build,
            adoption,
            sequence,
            write,
            acknowledged: SessionRevision::capture(app),
            capture: None,
            receipt: None,
            due: None,
            last_error: None,
        }
    }

    pub(crate) fn writing(&self) -> bool {
        self.receipt.is_some()
    }

    pub(crate) fn tick(&mut self, app: &PhotocraftApp, now: Instant) {
        if let Some(receipt) = self.receipt.as_ref() {
            let result = match receipt.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => Err("the recovery writer stopped before acknowledging its checkpoint".into()),
            };
            self.receipt = None;
            match result {
                Ok(sequence) if self.sequence.checked_add(1) == Some(sequence) => {
                    let Some(capture) = self.capture.take() else {
                        self.retry(app, now, "the recovery writer acknowledged a missing checkpoint".into());
                        return;
                    };
                    self.sequence = sequence;
                    self.acknowledged = capture.revision;
                    self.last_error = None;
                }
                Ok(_) => {
                    self.retry(app, now, "the recovery writer returned a different sequence".into());
                    return;
                }
                Err(error) => {
                    self.retry(app, now, error);
                    return;
                }
            }
        }
        if self.capture.is_none() && self.acknowledged.is_current(app) {
            self.due = None;
            return;
        }
        let due = *self.due.get_or_insert(now + CHECKPOINT_DELAY);
        if due > now {
            app.ctx().request_repaint_after(due - now);
            return;
        }
        if self.capture.is_none() {
            if app.handoff_idle().is_err() {
                self.due = Some(now + QUIET_RETRY);
                app.ctx().request_repaint_after(QUIET_RETRY);
                return;
            }
            let bytes = match app.export_current_session_recovery(&self.receiver_build, &self.adoption) {
                Ok(bytes) => bytes,
                Err(error) => {
                    self.retry(app, now, error);
                    return;
                }
            };
            self.capture = Some(Capture { revision: SessionRevision::capture(app), bytes: Arc::new(bytes) });
        }
        let Some(capture) = &self.capture else {
            self.retry(app, now, "the recovery checkpoint could not be prepared".into());
            return;
        };
        let bytes = Arc::clone(&capture.bytes);
        let write = self.write.clone();
        let previous = self.sequence;
        let context = app.ctx().clone();
        let (send, receipt) = mpsc::sync_channel(1);
        match std::thread::Builder::new().name("photocraft-update-recovery".into()).spawn(move || {
            let _ = send.send(write(previous, bytes.as_slice()));
            context.request_repaint();
        }) {
            Ok(_) => {
                self.receipt = Some(receipt);
                self.due = None;
            }
            Err(error) => self.retry(app, now, error.to_string()),
        }
    }

    fn retry(&mut self, app: &PhotocraftApp, now: Instant, error: String) {
        if self.last_error.as_deref() != Some(error.as_str()) {
            log::warn!("PhotoCraft could not checkpoint the current update writer: {error}");
        }
        self.last_error = Some(error);
        self.due = Some(now + FAILURE_RETRY);
        app.ctx().request_repaint_after(FAILURE_RETRY);
    }
}
