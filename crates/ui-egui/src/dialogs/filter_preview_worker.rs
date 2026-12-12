//! One native preview at a time. The canvas submits the current request again after an old
//! job finishes, so slider drags cannot queue copies of every intermediate document. While a
//! slider moves, the running preview finishes, so the canvas keeps updating during the drag;
//! once the dialog's values have settled, a preview still running for older ones is cancelled
//! ([`Worker::supersede`]) so a slow one (Gaussian Blur at 1000 px) doesn't hold up the last.

use std::sync::mpsc::{Receiver, TryRecvError};

use photocraft_engine::jobs::JobCtx;

use crate::filter_dialog::{FilterPreviewKey, PreparedPreview};

pub(crate) struct Computed {
    pub result: Option<PreparedPreview>,
    pub ms: f64,
}

/// How long the dialog's values must stay unchanged before a stale preview is cancelled. Shorter
/// than a pause in a drag is long; cancelling on every slider step meant no preview finished
/// until the slider stopped.
pub(crate) const SETTLE_MS: f64 = 150.0;

/// The preview being computed: its request, its result channel and its cancellation.
struct Running {
    key: FilterPreviewKey,
    rx: Receiver<Result<Computed, String>>,
    job: JobCtx,
}

#[derive(Default)]
pub(crate) struct Worker {
    running: Option<Running>,
    /// The dialog's latest request and when it was first seen (ms).
    latest: Option<(FilterPreviewKey, f64)>,
}

impl Worker {
    pub fn busy(&self) -> bool {
        self.running.is_some()
    }

    /// Never wait for a previous computation and never spawn a second concurrent preview.
    /// `compute` gets the preview's cancellation context ([`Worker::supersede`]).
    pub fn start(&mut self, key: FilterPreviewKey, ctx: egui::Context, compute: impl FnOnce(&JobCtx) -> Computed + Send + 'static) -> Result<bool, String> {
        if self.busy() {
            return Ok(false);
        }
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let job = JobCtx::new();
        let work = job.clone();
        std::thread::Builder::new()
            .name("filter-preview".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| compute(&work))).map_err(|_| "Filter preview failed".to_string());
                let _ = tx.send(result);
                ctx.request_repaint();
            })
            .map_err(|e| format!("Could not start filter preview: {e}"))?;
        self.running = Some(Running { key, rx, job });
        Ok(true)
    }

    /// The dialog wants `latest` at time `now_ms`. Once that request has been unchanged for
    /// [`SETTLE_MS`], a running preview for anything else is cancelled, so it stops at its next
    /// check and the latest can start (the caller discards its result). While the request keeps
    /// changing (a slider drag) the running preview is left to finish and be shown.
    pub fn supersede(&mut self, latest: &FilterPreviewKey, now_ms: f64) {
        let since = match &self.latest {
            Some((key, t)) if key == latest => *t,
            _ => {
                self.latest = Some((latest.clone(), now_ms));
                now_ms
            }
        };
        if now_ms - since < SETTLE_MS {
            return;
        }
        if let Some(r) = &self.running
            && &r.key != latest
        {
            r.job.cancel();
        }
    }

    pub fn poll(&mut self) -> Option<(FilterPreviewKey, Result<Computed, String>)> {
        let result = match self.running.as_ref()?.rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err("Filter preview worker disconnected".to_string()),
        };
        let running = self.running.take()?;
        // The request can have switched back while the cancelled job was winding down.
        // Leave the slot free for a fresh computation, even when its key is identical.
        (!running.job.cancelled()).then_some((running.key, result))
    }
}

/// A preview belongs to the same opening and target while its dialog still requests a CPU preview.
fn targets_open_preview(app: &crate::PhotocraftApp, key: &FilterPreviewKey, adjustment_on_layer: bool) -> bool {
    use craft::ui::dialog::StackDialog as _;
    use craft::ui::patterns::form_dialogs::HostedParamDialog;

    if app.framework.dialogs.open_serial(key.dialog) != Some(key.open)
        || !app
            .session
            .active()
            .is_some_and(|st| st.doc.id == key.doc && st.revision == key.revision && st.active_layer == key.active && st.channel_view.target == key.target)
    {
        return false;
    }
    if let Some(dialog) = crate::adjust_dialog::hosted(app, key.dialog) {
        return dialog.is_previewing() && !adjustment_on_layer;
    }
    let Some(dialog) = app.framework.dialogs.get_by_id::<HostedParamDialog>(key.dialog) else { return false };
    let Some(command) = dialog.key() else { return false };
    let captured = crate::dialogs::params::captured(app, command);
    dialog.is_previewing() && (!crate::smart_filter_dialog::is_target(&captured) || crate::smart_filter_dialog::validate_target(app, &captured).is_ok())
}

/// Stop obsolete workers and release completed previews even when their canvas is no longer drawn.
pub(crate) fn discard_closed(app: &mut crate::PhotocraftApp) {
    let cached = app.filter_preview.as_ref().filter(|preview| !preview.committing).map(|preview| &preview.key);
    let running = app.filter_preview_worker.running.as_ref().map(|running| &running.key);
    // A retarget can switch to the temporary adjustment layer while keeping the dialog open.
    let check_layer = crate::adjust_dialog::open_value(app)
        .is_some_and(|open| [cached, running].into_iter().flatten().any(|key| key.dialog == open.id && targets_open_preview(app, key, false)));
    let adjustment_on_layer = check_layer && app.session.active_index().is_some_and(|idx| crate::adjust_preview::on_layer(app, idx));
    // A confirmed filter's preview can stay on screen until the commit job replaces it.
    if app.filter_preview.as_ref().is_some_and(|preview| !preview.committing && !targets_open_preview(app, &preview.key, adjustment_on_layer)) {
        app.filter_preview = None;
    }
    let Some(running) = app.filter_preview_worker.running.as_ref() else { return };
    // Press-and-hold compare can pause work while retaining the last result for when the original is released.
    let comparing = crate::adjust_dialog::hosted(app, running.key.dialog).is_some_and(|dialog| dialog.is_comparing());
    if comparing || !targets_open_preview(app, &running.key, adjustment_on_layer) {
        running.job.cancel();
        let _ = app.filter_preview_worker.poll();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn key(dialog: u64, revision: u64, colors: u32) -> FilterPreviewKey {
        FilterPreviewKey {
            doc: photocraft_doc::DocId(1),
            revision,
            sources: Vec::new(),
            dialog: craft::ui::dialog::DialogId::unique(dialog),
            open: 0,
            active: None,
            target: Default::default(),
            command: "image.mode.indexedColor".into(),
            params: json!({"colors": colors}),
            k: 1,
            overlay_only: false,
            tool_colors: ([0.0, 0.0, 0.0, 1.0], [1.0; 4]),
            scratch: 0,
        }
    }

    fn finish(worker: &mut Worker) -> (FilterPreviewKey, Result<Computed, String>) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if let Some(result) = worker.poll() {
                return result;
            }
            assert!(std::time::Instant::now() < deadline, "preview worker did not finish");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    #[test]
    fn a_cancelled_result_is_not_published_when_the_original_request_returns() {
        let mut worker = Worker::default();
        let original = key(1, 0, 8);
        worker.start(original.clone(), Default::default(), |_| Computed { result: None, ms: 0.0 }).unwrap();
        worker.running.as_ref().unwrap().job.cancel();
        worker.supersede(&original, 0.0);
        wait_for_cancellation(&mut worker);
        assert!(worker.start(original.clone(), Default::default(), |_| Computed { result: None, ms: 0.0 }).unwrap());
        assert_eq!(finish(&mut worker).0, original);
    }

    fn wait_for_cancellation(worker: &mut Worker) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while worker.busy() {
            assert!(worker.poll().is_none(), "a cancelled job must not replace the preview");
            assert!(std::time::Instant::now() < deadline, "cancelled preview did not finish");
            std::thread::yield_now();
        }
    }

    #[test]
    fn blocked_preview_does_not_block_ui_or_queue_slider_requests() {
        let mut worker = Worker::default();
        let ctx = egui::Context::default();
        let (release, wait) = std::sync::mpsc::channel();
        assert!(
            worker
                .start(key(1, 0, 8), ctx.clone(), move |_| {
                    wait.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
                    Computed { result: None, ms: 0.0 }
                })
                .unwrap()
        );
        for colors in [16, 32, 64, 128, 256] {
            ctx.run_ui(Default::default(), |ui| {
                ui.label("The UI still draws");
            })
            .textures_delta
            .clear();
            assert!(worker.poll().is_none());
            assert!(!worker.start(key(1, 0, colors), ctx.clone(), |_| panic!("queued an intermediate request")).unwrap());
        }
        release.send(()).unwrap();
        let (old, result) = finish(&mut worker);
        assert!(result.is_ok());
        let latest = key(1, 0, 256);
        assert_ne!(old, latest); // The canvas paints this as the drag's frame; the newest one is computed next.
        assert!(worker.start(latest.clone(), ctx, |_| Computed { result: None, ms: 1.0 }).unwrap());
        assert_eq!(finish(&mut worker).0, latest);
    }

    #[test]
    fn request_identity_covers_dialog_revision_layer_and_params() {
        let original = key(1, 2, 64);
        assert_ne!(original, key(2, 2, 64));
        assert_ne!(original, key(1, 3, 64));
        assert_ne!(original, key(1, 2, 128));
        let mut layer = original.clone();
        layer.active = Some(photocraft_doc::LayerId(4));
        assert_ne!(original, layer);
    }

    #[test]
    fn escaped_panic_is_an_error_and_worker_can_be_reused() {
        let mut worker = Worker::default();
        worker.start(key(1, 0, 64), Default::default(), |_| panic!("synthetic preview failure")).unwrap();
        assert!(finish(&mut worker).1.is_err());
        assert!(!worker.busy());
        worker.start(key(1, 0, 128), Default::default(), |_| Computed { result: None, ms: 0.0 }).unwrap();
        assert!(finish(&mut worker).1.is_ok());
    }

    #[test]
    fn a_stale_preview_is_cancelled_only_once_the_values_settle() {
        // Cancelling on every slider step meant no preview finished until the slider stopped.
        let mut worker = Worker::default();
        let (send_job, job) = std::sync::mpsc::channel();
        let (release, wait) = std::sync::mpsc::channel::<()>();
        worker
            .start(key(1, 0, 8), Default::default(), move |ctx| {
                send_job.send(ctx.clone()).unwrap();
                let _ = wait.recv_timeout(std::time::Duration::from_secs(5));
                Computed { result: None, ms: 0.0 }
            })
            .unwrap();
        let job = job.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        // A drag: a new value every frame, never settled; the running preview is left to finish.
        for (i, colors) in [16, 32, 64, 128].into_iter().enumerate() {
            worker.supersede(&key(1, 0, colors), 1000.0 + i as f64 * 16.0);
            assert!(!job.cancelled(), "cancelled mid-drag at {colors}");
        }
        // The same request for less than the settle time: still running.
        worker.supersede(&key(1, 0, 128), 1048.0 + SETTLE_MS - 1.0);
        assert!(!job.cancelled());
        // Settled: the stale preview is cancelled.
        worker.supersede(&key(1, 0, 128), 1048.0 + SETTLE_MS);
        assert!(job.cancelled());
        release.send(()).unwrap();
        assert_eq!(worker.running.as_ref().unwrap().key, key(1, 0, 8));
        wait_for_cancellation(&mut worker);
        // A running preview for the settled request itself is never cancelled.
        let (send_job, job) = std::sync::mpsc::channel();
        worker
            .start(key(1, 0, 128), Default::default(), move |ctx| {
                send_job.send(ctx.clone()).unwrap();
                Computed { result: None, ms: 0.0 }
            })
            .unwrap();
        let job = job.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        worker.supersede(&key(1, 0, 128), 99_999.0);
        assert!(!job.cancelled());
        let _ = finish(&mut worker);
    }

    #[test]
    fn a_hosted_adjustment_keeps_only_the_worker_its_current_target_needs() {
        let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 16, "height": 16, "background": "transparent"})).unwrap();
        app.run("edit.fill", json!({"color": "#8040c0"})).unwrap();
        app.run("channel.target", json!({"channel":"red"})).unwrap();
        let ctx = app.ctx().clone();
        for retarget in [false, true] {
            app.background_jobs = false;
            let dialog = crate::adjust_dialog::open(&mut app, "image.adjustments.curves").unwrap();
            crate::canvas::ensure_filter_preview(&mut app, 0, &ctx).expect("the red channel previews on the CPU");
            let request = app.filter_preview.as_ref().unwrap().key.clone();
            app.background_jobs = true;
            let (send_job, job) = std::sync::mpsc::channel();
            let (release, wait) = std::sync::mpsc::channel::<()>();
            app.filter_preview_worker
                .start(request, ctx.clone(), move |ctx| {
                    send_job.send(ctx.clone()).unwrap();
                    let _ = wait.recv_timeout(std::time::Duration::from_secs(5));
                    Computed { result: None, ms: 0.0 }
                })
                .unwrap();
            let job = job.recv_timeout(std::time::Duration::from_secs(5)).unwrap();

            discard_closed(&mut app);
            assert!(!job.cancelled(), "the visible adjustment still needs the worker");
            if retarget {
                assert!(crate::adjust_dialog::apply_params(&mut app, dialog, &json!({"target":"pixels"})));
                assert!(crate::adjust_preview::on_layer(&mut app, 0), "retargeted to the layer preview");
            } else {
                crate::dialogs::cancel(&mut app, &ctx, dialog).unwrap();
            }
            discard_closed(&mut app);
            assert!(job.cancelled(), "retargeting to the layer preview or cancelling releases the obsolete worker");
            release.send(()).unwrap();
            wait_for_cancellation(&mut app.filter_preview_worker);
        }
    }
}
