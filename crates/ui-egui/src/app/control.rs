//! The control channel's UI-thread side (desktop only, as craft-automation's channel is):
//! craft-automation's `ControlChannel` hands each request to PhotoCraft's method table
//! (`crate::control::handle`) and settles its reply now, after the queued synthetic input, after a
//! job, or through its screenshot queue.

use std::sync::mpsc::Receiver;

use craft::automation::control::{ControlChannel, ControlRequest, ControlResponse};
use craft::automation::screenshot::{DocumentId, Finished, screenshot_reply, settle_ms};
use craft::ui::runtime::motion;
use craft::ui::runtime::windows::WindowHost;
use photocraft_engine::error::AutomationErrorCode;

use super::PhotocraftApp;

impl PhotocraftApp {
    /// Attach a control channel (requests arrive from a transport thread: TCP, stdin, tests).
    pub fn with_control(mut self: Box<Self>, rx: Receiver<ControlRequest>) -> Box<Self> {
        self.control = Some(ControlChannel::new(rx));
        self
    }

    /// Logic phase: finish or expire outstanding captures first, so a request admitted here sees
    /// their released budget, then run the queued requests.
    pub(crate) fn drain_control(&mut self, ctx: &egui::Context) {
        let Some(mut channel) = self.control.take() else { return };
        let document = self.document_identity();
        // begin_pass supplied the new RawInput before App::logic: observe every window's geometry
        // before any completed callback is collected.
        channel.captures.note_windows(&WindowHost::of(ctx), document);
        let finished = channel.captures.drain(motion::now(), document);
        self.finish_captures(finished, None);
        let settle = settle_ms(ctx.global_style().animation_time);
        while let Some(req) = channel.next_request() {
            // A Color panel preference an earlier request changed reaches the panel before this one edits it.
            crate::color_panel_ui::adopt_outside_change(self);
            let command = |key| req.params.get(key).and_then(serde_json::Value::as_str);
            let waits_for_full_screen = matches!(req.method.as_str(), "engine.execute" | "ui.menu.invoke")
                && command("command").or_else(|| command("id")) == Some("view.screenMode.fullScreen")
                && req.params.get("wait").and_then(serde_json::Value::as_bool).unwrap_or(true);
            let refusal = refused_during_stroke(self, &req).or_else(|| refused_during_report(self, &req));
            if waits_for_full_screen && refusal.is_none() {
                self.full_screen_wait_reply = Some(req.reply.clone());
            }
            let reply = match refusal {
                Some(refusal) => craft::automation::Reply::from_result(Err(refusal)),
                None => crate::control::handle(self, ctx, &req),
            };
            let waits_on_notice = waits_for_full_screen && self.full_screen_wait_reply.is_none();
            self.full_screen_wait_reply = None;
            if !waits_on_notice {
                channel.settle(req, reply, self.document_identity(), settle);
            }
            // `ui.set` may have changed the edit target: the next request sees its colours.
            self.sync_mask_targets();
            // A request that switched the document ended the comparison, also when the next one switches back.
            crate::canvas::compare_split::settle(self);
            // No frame runs between two requests: a pattern this one replaced on the Brush is noted before the next.
            crate::paint_mouse::forget_replaced_reset_pattern(self);
        }
        self.control = Some(channel);
    }

    /// UI phase of a real pass (not a hidden logic tick): record the capture geometry, the
    /// document identity included, and count one settling pass.
    pub(super) fn note_capture_pass(&mut self, ctx: &egui::Context) {
        let document = self.document_identity();
        if let Some(channel) = self.control.as_mut() {
            channel.captures.note_windows(&WindowHost::of(ctx), document);
            channel.captures.note_pass();
        }
    }

    /// Issue due screenshot requests, at the end of a UI pass whose state will be present: a
    /// discarded pass (popup sizing, `request_discard`) is re-run, so it captures nothing.
    pub(super) fn issue_captures(&mut self, ctx: &egui::Context) {
        if ctx.will_discard() {
            return;
        }
        let document = self.document_identity();
        let Some(mut channel) = self.control.take() else { return };
        let finished = channel.captures.issue(&WindowHost::of(ctx), motion::now(), document);
        self.finish_captures(finished, None);
        self.control = Some(channel);
    }

    /// Logic phase: poll while a capture is pending (the transport wakes the UI on arrival, so
    /// nothing else polls; polling every 50 ms made idle apps render at 20 fps). True while a
    /// capture waits to be issued: a hidden host runs no UI pass, so the caller asks for one.
    pub(super) fn poll_captures(&self, ctx: &egui::Context) -> bool {
        let Some(captures) = self.control.as_ref().map(|channel| &channel.captures) else { return false };
        if captures.any_pending() {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
        captures.any_unissued()
    }

    /// Reply to finished screenshots; a PNG with a path goes through the automation write
    /// authority.
    fn finish_captures(&mut self, finished: Vec<Finished>, failure_code: Option<AutomationErrorCode>) {
        for capture in finished {
            let mut write_error = None;
            let mut reply = match capture.result {
                Ok(image) => {
                    screenshot_reply(capture.token, image, capture.region, capture.geometry, capture.path.as_deref(), capture.form, &mut |path, bytes| {
                        self.services
                            .automation_write
                            .as_mut()
                            .ok_or_else(|| photocraft_engine::EngineError::Automation {
                                code: AutomationErrorCode::PathNotAuthorized,
                                message: "automation write authority is not configured".into(),
                            })
                            .and_then(|write| write(path, bytes))
                            .map_err(|error| {
                                let message = error.to_string();
                                write_error = Some(error);
                                message
                            })
                    })
                }
                Err(error) => {
                    let mut reply = serde_json::json!({"ok": false, "error": error});
                    if let Some(code) = failure_code {
                        reply["errorCode"] = serde_json::json!(code);
                    }
                    reply
                }
            };
            if let Some(error) = write_error {
                error.insert_automation_fields(&mut reply);
            }
            if let Some(tx) = capture.reply {
                let _ = tx.send(reply);
            }
        }
    }

    /// Answers the replies waiting on injected input once the window host has run it, or fails
    /// them when it withdrew the input.
    pub(crate) fn poll_input(&mut self, ctx: &egui::Context) {
        if let Some(channel) = self.control.as_mut() {
            channel.poll_input(&WindowHost::of(ctx));
        }
    }

    /// The active document injected input is queued for now.
    pub(crate) fn input_target(&self) -> crate::InputTarget {
        crate::InputTarget { document: self.session.active().map(|_| self.session.active_generation()) }
    }

    /// Before the frame's input: injected input queued for another active document (a switch away
    /// and back included) is withdrawn, so it cannot land in the wrong document; the window host
    /// withdraws it itself when the focus changed.
    pub(crate) fn withdraw_stale_input(&mut self, ctx: &egui::Context) {
        let Some(queued) = self.input_queued_for else { return };
        let host = WindowHost::of(ctx);
        if host.injected_idle() {
            self.input_queued_for = None;
        } else if queued != self.input_target() {
            host.withdraw_injected(egui::ViewportId::ROOT);
            self.input_queued_for = None;
        }
    }

    /// Job `job` ended: `reply` answers the requests waiting on it.
    pub(crate) fn reply_job(&mut self, job: photocraft_engine::jobs::JobId, reply: &ControlResponse) {
        if let Some(channel) = self.control.as_mut() {
            channel.job_finished(job.0, reply);
        }
    }

    /// The app is closing: release pending screenshots' image budget and answer their requests;
    /// a late callback is inert (it holds only a weak slot).
    pub(super) fn close_control(&mut self) {
        let Some(mut channel) = self.control.take() else { return };
        let finished = channel.captures.cancel_all("the application is closing");
        self.finish_captures(finished, Some(AutomationErrorCode::Cancelled));
    }

    /// The active document's identity at admission: a queued capture never applies to another
    /// document, and the revision makes a saved image attributable to a known state.
    pub(crate) fn document_identity(&self) -> Option<DocumentId> {
        self.session.active().map(|st| DocumentId::new(self.session.active_generation(), st.revision))
    }
}

/// The control methods that cannot land in a painting stroke: they answer while the person holds one. They read, or
/// (`jobs.cancel`) only stop a job that would change the document, or (`host.events`) only take the host menu's choices.
const READS: &[&str] = &["engine.commands", "host.events", "jobs.cancel", "jobs.list", "ui.inspect", "ui.menu.list", "ui.screenshot"];

/// The id prefixes of the UI commands from the menu catalog (`window.panel.info`) and of the host menu's rows, whose
/// ids the host chooses (`host.menu.publish.list`): they are not engine queries even when the id ends in a query word,
/// so `engine.execute` does not run them while the person holds a stroke.
const NOT_QUERIES: &[&str] = &["window.", crate::menus::host_menu::PREFIX];

/// The last part of the ids of the engine's query commands (`document.inspect`, `path.info`, `notes.list`,
/// `actions.get`): `engine.execute` runs them while the person holds a painting stroke.
const QUERY_VERBS: &[&str] = &["inspect", "info", "list", "get"];

/// Why `req` is refused now: while the person holds a painting stroke, a request that could change the document or
/// drive the pointer would land in the middle of it (a selection erased the stroke, a layer change moved it, an
/// injected pointer took it over: #17589, #17590, #17593). Reads still answer, and a stroke automation drives itself
/// is not gated.
fn refused_during_stroke(app: &PhotocraftApp, req: &ControlRequest) -> Option<String> {
    if !app.canvas_tools.person_stroking() || only_reads(req) {
        return None;
    }
    let what = command_of(req).unwrap_or(&req.method);
    Some(format!("{what} is refused while a painting stroke is held: retry after the stroke ends"))
}

/// Why `req` is refused while the performance report times the window: the active document is its test document, so
/// an edit or a save meant for the client's own would land there. The report's own command and quitting still work.
fn refused_during_report(app: &PhotocraftApp, req: &ControlRequest) -> Option<String> {
    let command = command_of(req);
    if !crate::perf_report::times_window(app) || only_reads(req) || req.method == "app.quit" || command == Some(crate::perf_report::COMMAND) {
        return None;
    }
    let what = command.unwrap_or(&req.method);
    Some(format!("{what} is refused while the performance report times the window: retry after it ends"))
}

/// The command `req` names: by `command` or, failing that, by `id` (`execute_command`).
fn command_of(req: &ControlRequest) -> Option<&str> {
    let named = |key: &str| req.params.get(key).and_then(serde_json::Value::as_str);
    named("command").or_else(|| named("id"))
}

/// Whether `req` changes no document and drives no pointer.
fn only_reads(req: &ControlRequest) -> bool {
    let is_query = |id: &str| !NOT_QUERIES.iter().any(|prefix| id.starts_with(prefix)) && id.rsplit('.').next().is_some_and(|verb| QUERY_VERBS.contains(&verb));
    READS.contains(&req.method.as_str()) || (req.method == "engine.execute" && command_of(req).is_some_and(is_query))
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft::automation::screenshot::{CaptureGeometry, ScreenshotRequest};

    /// The host chooses the ids of its rows: one that ends in a query word is still a choice, not a read.
    #[test]
    fn a_host_row_is_no_read_whatever_its_id_ends_in() {
        let reads = |id: &str| only_reads(&ControlRequest::new("engine.execute", serde_json::json!({"command": id})).0);
        for verb in QUERY_VERBS {
            assert!(!reads(&format!("{}publish.{verb}", crate::menus::host_menu::PREFIX)), "{verb}");
            assert!(reads(&format!("document.{verb}")), "{verb}: an engine query still reads");
        }
    }

    #[test]
    fn closing_control_replies_to_a_pending_capture_as_cancelled() {
        let (_requests, rx) = std::sync::mpsc::channel();
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default()).with_control(rx);
        let captures = &mut app.control.as_mut().unwrap().captures;
        let viewport = egui::ViewportId::ROOT;
        captures.note_geometry(viewport, CaptureGeometry::new([320.0, 240.0], 8192));
        let (tx, reply) = std::sync::mpsc::channel();
        captures.admit(ScreenshotRequest::new(1, viewport, tx), motion::now()).unwrap();

        app.close_control();
        assert_eq!(
            reply.try_recv().unwrap(),
            serde_json::json!({"ok": false, "error": "screenshot 1 cancelled: the application is closing", "errorCode": "cancelled"})
        );
        assert!(app.control.is_none());
    }
}
