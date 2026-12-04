//! Route an ordinary New Document dialog to the admitted Windows update editor.

use std::sync::mpsc::{Receiver, Sender, SyncSender, TryRecvError};
use std::time::{Duration, Instant};

use craft::ui::patterns::form_dialogs::HostedNewDocument;

use crate::{
    PhotocraftApp,
    update_receiver::{NewDocumentOutcome, UpdateNewDocumentRequest},
};

const REQUEST_LIMIT: Duration = Duration::from_secs(50);

pub(super) struct NewDocumentRoute {
    version: String,
    send: Option<SyncSender<UpdateNewDocumentRequest>>,
    pending: Option<(Receiver<NewDocumentOutcome>, Instant)>,
    reopen_on_new: bool,
    connecting: bool,
    new_after_reopen: bool,
}

pub(super) struct IncomingNewDocuments {
    requests: Receiver<UpdateNewDocumentRequest>,
    recovery_drained: Option<Sender<()>>,
}

impl NewDocumentRoute {
    pub(super) fn is_live_for(&self, version: &str) -> bool {
        self.send.is_some() && self.version == version
    }

    pub(super) fn connected_version(&self) -> Option<&str> {
        (self.send.is_some() || self.reopen_on_new).then_some(self.version.as_str())
    }

    pub(super) fn unavailable_version(&self) -> Option<&str> {
        self.connected_version().is_none().then_some(self.version.as_str())
    }

    fn unavailable(&mut self) {
        self.send = None;
        self.pending = None;
        self.reopen_on_new = false;
        self.connecting = false;
        self.new_after_reopen = false;
    }

    fn send_new(&mut self, ctx: &egui::Context) -> Result<(), String> {
        let unavailable = || tl!("The updated editor is unavailable for new documents.").to_owned();
        let send = self.send.as_ref().ok_or_else(unavailable)?;
        let deadline = Instant::now() + REQUEST_LIMIT;
        let (request, reply) = UpdateNewDocumentRequest::new(deadline);
        if send.try_send(request).is_err() {
            self.unavailable();
            return Err(unavailable());
        }
        self.pending = Some((reply, deadline));
        ctx.request_repaint_after(REQUEST_LIMIT);
        Ok(())
    }
}

impl PhotocraftApp {
    /// Keep New Document fenced while the recovered child prepares a replacement route.
    pub fn wait_for_recovered_new_document_route(&mut self, version: String) {
        let new_after_reopen = self.updates_rt.new_document_route.as_ref().is_some_and(|route| route.version == version && route.new_after_reopen);
        self.updates_rt.new_document_route =
            Some(NewDocumentRoute { version, send: None, pending: None, reopen_on_new: false, connecting: false, new_after_reopen });
        self.ctx().request_repaint();
    }

    /// Take at most one explicit File > New while reconnecting to a still-running editor.
    pub fn wait_for_live_new_document_route(&mut self, version: String) {
        self.wait_for_recovered_new_document_route(version);
        if let Some(route) = &mut self.updates_rt.new_document_route {
            route.connecting = true;
        }
    }

    /// Keep the selected version through a verified clean close. File > New starts its fresh profile.
    pub fn offer_default_new_document_reopen(&mut self, version: String) {
        self.updates_rt.new_document_route =
            Some(NewDocumentRoute { version, send: None, pending: None, reopen_on_new: true, connecting: false, new_after_reopen: false });
        self.offer_update_reopen(true);
    }

    pub fn abandon_deferred_new_document(&mut self) {
        if let Some(route) = &mut self.updates_rt.new_document_route {
            route.new_after_reopen = false;
        }
    }

    /// Install after the live child confirms the original file Open or its recovered route.
    pub fn bind_update_new_document_route(&mut self, version: String, send: SyncSender<UpdateNewDocumentRequest>) {
        let queued = self.updates_rt.new_document_route.as_ref().is_some_and(|route| route.version == version && route.new_after_reopen);
        let mut route = NewDocumentRoute { version, send: Some(send), pending: None, reopen_on_new: false, connecting: false, new_after_reopen: false };
        let result = if queued { route.send_new(self.ctx()) } else { Ok(()) };
        self.updates_rt.new_document_route = Some(route);
        match result {
            Ok(()) => super::update_status(self, tl!("New documents will open in the updated editor.")),
            Err(error) => crate::notices::error(self, error),
        }
    }

    /// Keep the last assigned destination visible and suppress local creation while recovery is unresolved.
    pub fn update_new_document_route_unavailable(&mut self) {
        if let Some(route) = self.updates_rt.new_document_route.as_mut()
            && (route.send.is_some() || route.connecting)
        {
            route.unavailable();
            crate::notices::error(self, tl!("The updated editor is unavailable for new documents.").to_owned());
        }
    }

    /// Clear the old route after the durable close releases the update scope.
    pub fn clear_update_new_document_route(&mut self) {
        if self.updates_rt.new_document_route.take().is_some() {
            self.ctx().request_repaint();
        }
    }

    pub(crate) fn routed_new_documents_label(&self) -> Option<String> {
        self.updates_rt.new_document_route.as_ref()?;
        self.editor_versions(false).new_document_label()
    }

    pub(crate) fn route_new_document(&mut self) -> Result<bool, String> {
        let Some(route) = self.updates_rt.new_document_route.as_ref() else { return Ok(false) };
        if self.automation_input || self.programmatic_playback || self.session.authorize.is_some() {
            return Err(tl!("Use File > New to open the new document dialog in the updated editor.").into());
        }
        if route.pending.is_some() || route.new_after_reopen {
            return Ok(true);
        }
        if route.connecting {
            if let Some(route) = &mut self.updates_rt.new_document_route {
                route.new_after_reopen = true;
            }
        } else if route.reopen_on_new {
            self.request_default_editor_for_new_document()?;
            if let Some(route) = self.updates_rt.new_document_route.as_mut() {
                route.new_after_reopen = true;
                route.reopen_on_new = false;
            }
        } else {
            let ctx = self.ctx().clone();
            if let Some(route) = self.updates_rt.new_document_route.as_mut() {
                route.send_new(&ctx)?;
            }
        }
        Ok(true)
    }

    /// Accept requests only from the authenticated Windows update routes.
    pub fn receive_update_new_documents(&mut self, requests: Receiver<UpdateNewDocumentRequest>, recovery_drained: Option<Sender<()>>) {
        self.updates_rt.updated_editor_new_requests = Some(IncomingNewDocuments { requests, recovery_drained });
    }

    pub(crate) fn wait_before_serving_new_documents(&mut self, drained: Sender<()>) -> Result<(), String> {
        let inbox = self.updates_rt.updated_editor_new_requests.as_mut().ok_or("the updated editor has no New Document channel")?;
        inbox.recovery_drained = Some(drained);
        Ok(())
    }

    pub(super) fn poll_new_document_route(&mut self) {
        let context = self.ctx().clone();
        if let Some(route) = self.updates_rt.new_document_route.as_mut()
            && let Some((reply, deadline)) = route.pending.as_ref()
        {
            let outcome = match reply.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) if Instant::now() < *deadline => {
                    context.request_repaint_after(deadline.saturating_duration_since(Instant::now()));
                    None
                }
                Err(_) => Some(NewDocumentOutcome::Unavailable(tl!("PhotoCraft could not confirm that the updated editor opened New Document.").into())),
            };
            if let Some(outcome) = outcome {
                route.pending = None;
                match outcome {
                    NewDocumentOutcome::Shown => super::update_status(self, tl!("New Document is open in the updated editor.")),
                    NewDocumentOutcome::Refused(reason) => crate::notices::error(self, reason),
                    NewDocumentOutcome::Unavailable(reason) => {
                        route.unavailable();
                        crate::notices::error(self, reason);
                    }
                }
            }
        }

        let closing = context.input(|input| input.viewport().close_requested()) || self.update_close_is_drained() || self.window_lost();
        let Some(inbox) = &mut self.updates_rt.updated_editor_new_requests else { return };
        if inbox.recovery_drained.is_some() {
            if closing {
                self.updates_rt.updated_editor_new_requests = None;
                return;
            }
            if !self.prefs_rt.update_recovery_idle(self.services.recover.is_some()) || !self.session.update_file_workers_idle() {
                context.request_repaint_after(Duration::from_millis(100));
                return;
            }
            if let Some(ready) = inbox.recovery_drained.take()
                && ready.send(()).is_err()
            {
                self.updates_rt.updated_editor_new_requests = None;
                return;
            }
        }

        match inbox.requests.try_recv() {
            Ok(request) => {
                let open = !request.expired()
                    && self.update_open_completion.is_none()
                    && !self.update_receiver_is_parked()
                    && self.update_file_ownership.as_ref().is_some_and(|owner| owner.is_receiver().unwrap_or(false))
                    && !closing
                    && self.discard.is_none()
                    && !self.file_dialog_open();
                if !open {
                    request.complete(NewDocumentOutcome::Refused(tl!("The updated editor could not open New Document.").into()));
                    return;
                }
                if !self.framework.dialogs.is_open::<HostedNewDocument>() {
                    crate::new_doc_ui::open(self);
                }
                context.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
                request.complete(NewDocumentOutcome::Shown);
            }
            Err(TryRecvError::Disconnected) => self.updates_rt.updated_editor_new_requests = None,
            Err(TryRecvError::Empty) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn file_new_reopens_the_same_default_once_and_waits_for_its_ready_channel() {
        let mut old = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        old.run("file.new", serde_json::json!({"width": 8, "height": 8})).unwrap();
        let tab = old.session.active().unwrap().open_tab_id();
        let context = old.ctx().clone();
        old.offer_default_new_document_reopen("99.0.1".into());
        assert_eq!(old.editor_versions(true).new_documents, Some("99.0.1"));
        assert!(!old.take_update_reopen_request());
        for _ in 0..2 {
            crate::menus::invoke(&mut old, &context, "file.new", serde_json::Value::Null).unwrap();
        }
        assert!(old.take_update_reopen_request());
        assert!(!old.take_update_reopen_request());
        assert!(!old.framework.dialogs.is_open::<HostedNewDocument>());
        old.wait_for_recovered_new_document_route("99.0.1".into());
        assert!(old.route_new_document().unwrap(), "the existing request is still waiting");
        let (send, requests) = mpsc::sync_channel(1);
        old.bind_update_new_document_route("99.0.1".into(), send);
        requests.try_recv().unwrap().complete(NewDocumentOutcome::Shown);
        assert_eq!(requests.try_recv().err(), Some(TryRecvError::Empty));
        old.poll_new_document_route();
        assert_eq!(old.session.active().unwrap().open_tab_id(), tab);

        old.offer_default_new_document_reopen("99.0.1".into());
        assert!(old.route_new_document().unwrap() && old.take_update_reopen_request());
        old.abandon_deferred_new_document();
        let (send, requests) = mpsc::sync_channel(1);
        old.bind_update_new_document_route("99.0.1".into(), send);
        assert_eq!(requests.try_recv().err(), Some(TryRecvError::Empty));
    }

    #[test]
    fn file_new_waits_for_the_running_editor_once_after_reconnecting() {
        let mut old = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let ctx = old.ctx().clone();
        old.wait_for_live_new_document_route("99.0.1".into());
        for _ in 0..2 {
            crate::menus::invoke(&mut old, &ctx, "file.new", serde_json::Value::Null).unwrap();
        }
        assert!(!old.take_update_reopen_request(), "the selected editor is already running");
        assert!(!old.framework.dialogs.is_open::<HostedNewDocument>());
        let (send, requests) = mpsc::sync_channel(1);
        old.bind_update_new_document_route("99.0.1".into(), send);
        requests.try_recv().unwrap().complete(NewDocumentOutcome::Shown);
        assert!(requests.try_recv().is_err());
        old.poll_new_document_route();

        old.wait_for_live_new_document_route("99.0.1".into());
        assert!(old.route_new_document().unwrap());
        old.update_new_document_route_unavailable();
        let (send, requests) = mpsc::sync_channel(1);
        old.bind_update_new_document_route("99.0.1".into(), send);
        assert!(requests.try_recv().is_err(), "a connection failure abandons the pending request");
    }

    #[test]
    fn file_new_uses_the_admitted_editors_hosted_dialog_and_fences_lost_replies() {
        let local = || PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let mut a = local();
        a.enable_explicit_update_open(|_, _| panic!("routing New Document starts no new update"));
        a.run("file.new", serde_json::json!({"width": 8, "height": 8})).unwrap();
        let retained = a.session.active().unwrap().open_tab_id();

        let files = tempfile::tempdir().unwrap();
        let registry = tempfile::tempdir().unwrap();
        let path = files.path().join("admitted.pcraft");
        std::fs::write(&path, b"ordinary fixture for the file claim").unwrap();
        let owner = crate::update_file_ownership::UpdateFileOwnership::new(registry.path()).unwrap();
        let admitted = owner.claim_document(path.to_str().unwrap()).unwrap();
        admitted.restrict_receiver(admitted.handoff_reservation(), "13".repeat(32)).unwrap();
        let mut b = local();
        let _ = b.enable_update_file_protection(owner);

        let (send, requests) = mpsc::sync_channel(1);
        a.bind_update_new_document_route("99.0.1".into(), send);
        b.receive_update_new_documents(requests, None);
        assert_eq!(a.editor_versions(true).new_documents, Some("99.0.1"));
        let context = a.ctx().clone();
        crate::menus::invoke(&mut a, &context, "file.new", serde_json::Value::Null).unwrap();
        assert!(!a.framework.dialogs.is_open::<HostedNewDocument>());
        assert!(!b.framework.dialogs.is_open::<HostedNewDocument>());
        b.poll_new_document_route();
        assert!(b.framework.dialogs.is_open::<HostedNewDocument>());
        a.poll_new_document_route();
        assert_eq!(a.ui.status, "New Document is open in the updated editor.");
        assert_eq!(a.session.active().unwrap().open_tab_id(), retained);
        assert!(b.session.documents().is_empty(), "B can only create after the user's dialog answer");

        let (old_wire, requests) = mpsc::sync_channel(1);
        a.bind_update_new_document_route("99.0.1".into(), old_wire);
        assert!(crate::new_doc_ui::request(&mut a).unwrap().is_none());
        assert!(crate::new_doc_ui::request(&mut a).unwrap().is_none());
        let abandoned = requests.try_recv().unwrap();
        assert_eq!(requests.try_recv().err(), Some(TryRecvError::Empty));
        drop(abandoned);
        a.poll_new_document_route();
        assert_eq!(a.editor_versions(true).new_documents, None);
        assert_eq!(a.editor_versions(true).unavailable_new_documents, Some("99.0.1"));
        assert!(crate::new_doc_ui::request(&mut a).is_err());
        assert!(!a.framework.dialogs.is_open::<HostedNewDocument>());
        assert_eq!(a.session.active().unwrap().open_tab_id(), retained);

        a.wait_for_recovered_new_document_route("99.0.1".into());
        assert!(crate::new_doc_ui::request(&mut a).is_err());
        assert_eq!(a.editor_versions(true).unavailable_new_documents, Some("99.0.1"));
        let (recovered_send, recovered_requests) = mpsc::sync_channel(1);
        a.bind_update_new_document_route("99.0.1".into(), recovered_send);
        assert!(crate::new_doc_ui::request(&mut a).unwrap().is_none());
        recovered_requests.try_recv().unwrap().complete(NewDocumentOutcome::Shown);
        a.poll_new_document_route();
        assert_eq!(a.editor_versions(true).new_documents, Some("99.0.1"));
        assert_eq!(a.session.active().unwrap().open_tab_id(), retained);

        a.clear_update_new_document_route();
        assert!(crate::new_doc_ui::request(&mut a).unwrap().is_some());
        assert!(a.framework.dialogs.is_open::<HostedNewDocument>());
    }
}
