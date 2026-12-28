//! One native preview at a time. The canvas submits the current request again after an old
//! job finishes, so slider drags cannot queue copies of every intermediate document. While a
//! slider moves, the running preview finishes, so the canvas keeps updating during the drag;
//! once the dialog's values have settled, a preview still running for older ones is cancelled
//! ([`Worker::supersede`]) so a slow one (Gaussian Blur at 1000 px) doesn't hold up the last.
//! A refinement after an interactive first frame yields immediately to a newer request.

use std::sync::mpsc::{Receiver, TryRecvError};

use photocraft_engine::jobs::JobCtx;

use crate::filter_dialog::FilterPreviewKey;

pub(crate) struct Computed {
    pub result: Option<(std::sync::Arc<photocraft_doc::Document>, photocraft_compose::Buffer)>,
    pub ms: f64,
    pub fast: bool,
    /// The legacy Brightness/Contrast pivot this preview measured on the full-size pixels, with the key
    /// it was measured under (`None`: the request had a pivot already, or measured none). The UI thread
    /// caches it and keys the frame by it, so the next request finds it cached.
    pub pivot: Option<(crate::dialogs::adjust_preview::MeanPivotKey, Option<f32>)>,
}

/// How long the dialog's values must stay unchanged before a stale preview (other than a
/// refinement, which is cancelled at once) is cancelled. Shorter
/// than a pause in a drag is long; cancelling on every slider step meant no preview finished
/// until the slider stopped.
pub(crate) const SETTLE_MS: f64 = 150.0;

/// The preview being computed: its request, its result channel and its cancellation.
struct Running {
    key: FilterPreviewKey,
    rx: Receiver<Result<Computed, String>>,
    job: JobCtx,
    refining: bool,
}

/// The previews' own rayon pool, one thread short of the machine. A filter running on the global pool kept every
/// thread busy, so the UI thread's own parallel work (the dialog pane's display conversion) waited behind it on each
/// frame and pins and sliders barely moved during a Blur Gallery drag. `None` when the pool can't be built: the
/// preview then runs on the global pool.
fn preview_pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: std::sync::LazyLock<Option<rayon::ThreadPool>> = std::sync::LazyLock::new(|| {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get().saturating_sub(1).max(1));
        rayon::ThreadPoolBuilder::new().num_threads(threads).thread_name(|i| format!("filter-preview-{i}")).build().ok()
    });
    POOL.as_ref()
}

#[derive(Default)]
pub(crate) struct Worker {
    running: Option<Running>,
    #[cfg(test)]
    pub(crate) wait_before_next_job: Option<Receiver<()>>,
    /// The latest request and when it was first seen (ms).
    latest: Option<(FilterPreviewKey, f64)>,
    first_frame: Option<(egui::ViewportId, u64)>,
    /// Full-size legacy pivot measurements the preview jobs have started, for the tests that count them.
    #[cfg(test)]
    pub(crate) reductions: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl Worker {
    pub fn busy(&self) -> bool {
        self.running.is_some()
    }

    /// How many full-size pivot measurements this worker's jobs have started.
    #[cfg(test)]
    pub(crate) fn reduction_count(&self) -> usize {
        self.reductions.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Wait for the channel handoff before the test starts the slider's settle timer.
    /// Leave the frame queued for the normal canvas poll, including its cancellation check.
    #[cfg(test)]
    pub(crate) fn wait_for_result(&mut self) {
        let running = self.running.as_mut().expect("a preview is running");
        let frame = running.rx.recv_timeout(std::time::Duration::from_secs(60)).expect("the first preview finished");
        let (tx, rx) = std::sync::mpsc::channel();
        running.rx = rx;
        assert!(tx.send(frame).is_ok());
    }

    /// Never wait for a previous computation and never spawn a second concurrent preview.
    /// `compute` gets the preview's cancellation context ([`Worker::supersede`]).
    pub fn start(
        &mut self,
        key: FilterPreviewKey,
        ctx: egui::Context,
        refining: bool,
        compute: impl FnOnce(&JobCtx) -> Computed + Send + 'static,
    ) -> Result<bool, String> {
        if self.busy() {
            return Ok(false);
        }
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let job = JobCtx::new();
        let work = job.clone();
        #[cfg(test)]
        let wait = self.wait_before_next_job.take();
        std::thread::Builder::new()
            .name("filter-preview".into())
            .spawn(move || {
                #[cfg(test)]
                if let Some(wait) = wait
                    && wait.recv_timeout(std::time::Duration::from_secs(60)).is_err()
                {
                    return;
                }
                let run = || match preview_pool() {
                    Some(pool) => pool.install(|| compute(&work)),
                    None => compute(&work),
                };
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).map_err(|_| "Filter preview failed".to_string());
                let _ = tx.send(result);
                ctx.request_repaint();
            })
            .map_err(|e| format!("Could not start filter preview: {e}"))?;
        self.running = Some(Running { key, rx, job, refining });
        Ok(true)
    }

    /// The dialog wants `latest` at time `now_ms`. A running refinement for anything else is
    /// cancelled at once. Any other running preview is cancelled once the request has been
    /// unchanged for [`SETTLE_MS`]; it then stops at its next check and the latest can start (`poll`
    /// discards its result). While the request keeps changing (a slider drag) such a
    /// preview is left to finish and be shown.
    pub fn supersede(&mut self, latest: &FilterPreviewKey, now_ms: f64) {
        let since = match &self.latest {
            Some((key, t)) if key == latest => *t,
            _ => {
                self.latest = Some((latest.clone(), now_ms));
                now_ms
            }
        };
        if let Some(r) = &self.running
            && &r.key != latest
            && (r.refining || now_ms - since >= SETTLE_MS)
        {
            r.job.cancel();
        }
    }

    /// Let the canvas and the mini-preview display the fast frame before refinement
    /// competes with their compositing for worker threads.
    pub fn first_frame_published(&mut self, ctx: &egui::Context) {
        self.first_frame = Some((ctx.viewport_id(), ctx.cumulative_frame_nr()));
    }

    /// Whether a refinement (`refining`) waits out the egui frame that shows the first frame.
    pub fn waits_to_refine(&self, ctx: &egui::Context, refining: bool) -> bool {
        refining && self.published_in(ctx)
    }

    pub fn published_in(&self, ctx: &egui::Context) -> bool {
        self.first_frame == Some((ctx.viewport_id(), ctx.cumulative_frame_nr()))
    }

    pub fn poll(&mut self) -> Option<(FilterPreviewKey, Result<Computed, String>)> {
        let result = match self.running.as_ref()?.rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err("Filter preview worker disconnected".to_string()),
        };
        let running = self.running.take()?;
        // A cancelled preview's result is discarded. A slider can come back to the same key after
        // cancelling its refinement: its fast frame stays and a new refinement finishes it. Any
        // other cancelled run (Preview turned off and on again, a stale value) reports no result;
        // stored under its key, it would stop the same request from computing again.
        if running.job.cancelled() {
            return None;
        }
        Some((running.key, result))
    }

    /// Cancel an obsolete preview and discard its result once it is ready.
    pub(crate) fn cancel_and_poll(&mut self) {
        if let Some(running) = &self.running {
            running.job.cancel();
        }
        let _ = self.poll();
    }
}

/// Stop and release previews of closed dialogs even when their canvas is no longer being drawn.
pub(crate) fn discard_closed(app: &mut crate::PhotocraftApp) {
    use craft::ui::dialog::StackDialog as _;
    use craft::ui::patterns::form_dialogs::HostedParamDialog;
    if !app.filter_preview_worker.busy() {
        return;
    }
    // Both dialog families can request the worker. A parameter dialog editing a Smart Filter must still have
    // its target, read from the value the open captured.
    let visible = crate::canvas::filter_preview::adjust_request(app).is_some()
        || app.framework.dialogs.stack().ids().any(|id| {
            let Some(dialog) = app.framework.dialogs.get_by_id::<HostedParamDialog>(id) else { return false };
            let Some(key) = dialog.key() else { return false };
            let captured = crate::dialogs::params::captured(app, key);
            dialog.is_previewing() && (!crate::smart_filter_dialog::is_target(&captured) || crate::smart_filter_dialog::validate_target(app, &captured).is_ok())
        });
    if !visible {
        app.filter_preview_worker.cancel_and_poll();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_first_frame_can_paint_before_a_settled_request_starts_refinement() {
        let mut worker = Worker::default();
        let ctx = egui::Context::default();
        // This test runs two egui frames without a renderer to consume the texture updates.
        ctx.run_ui(Default::default(), |ui| {
            worker.first_frame_published(ui.ctx());
            assert!(worker.published_in(ui.ctx()));
            assert!(worker.waits_to_refine(ui.ctx(), true), "the refinement waits for the frame that shows the first frame");
            assert!(!worker.waits_to_refine(ui.ctx(), false), "a request without a frame to show starts at once");
        })
        .textures_delta
        .clear();
        ctx.run_ui(Default::default(), |ui| {
            assert!(!worker.published_in(ui.ctx()));
            assert!(!worker.waits_to_refine(ui.ctx(), true));
            assert!(worker.start(key(1, 0, 8), ui.ctx().clone(), true, |_| Computed { result: None, ms: 0.0, fast: false, pivot: None }).unwrap());
            assert!(worker.busy(), "the refinement is running");
        })
        .textures_delta
        .clear();
    }

    #[test]
    fn changing_settings_cancels_refinement_without_waiting_for_the_slider_to_settle() {
        let ctx = egui::Context::default();
        let old = key(1, 0, 32);
        let next = key(1, 0, 64);
        let (release, held) = std::sync::mpsc::channel::<()>();
        let mut worker = Worker::default();
        worker.supersede(&old, 0.0);
        worker
            .start(old.clone(), ctx, true, move |_| {
                let _ = held.recv();
                Computed { result: None, ms: 0.0, fast: false, pivot: None }
            })
            .unwrap();
        let control = worker.running.as_ref().unwrap().job.clone();
        worker.supersede(&old, SETTLE_MS + 1.0);
        assert!(!control.cancelled());
        worker.supersede(&next, SETTLE_MS + 2.0);
        assert!(control.cancelled());
        release.send(()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while worker.busy() {
            assert!(worker.poll().is_none(), "a cancelled refinement must not replace the first frame");
            assert!(std::time::Instant::now() < deadline, "the refinement did not stop");
            std::thread::yield_now();
        }
    }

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
            tool_colors: ([0.0, 0.0, 0.0, 1.0], [1.0; 4]),
            scratch: 0,
        }
    }

    fn finish_cancelled(worker: &mut Worker) {
        // The canvas never shows a cancelled preview: it is discarded.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while worker.busy() {
            assert!(worker.poll().is_none(), "the cancelled preview is discarded");
            assert!(std::time::Instant::now() < deadline, "the cancelled preview did not stop");
            std::thread::yield_now();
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
    fn blocked_preview_does_not_block_ui_or_queue_slider_requests() {
        let mut worker = Worker::default();
        let ctx = egui::Context::default();
        let (release, wait) = std::sync::mpsc::channel();
        assert!(
            worker
                .start(key(1, 0, 8), ctx.clone(), false, move |_| {
                    wait.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
                    Computed { result: None, ms: 0.0, fast: false, pivot: None }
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
            assert!(!worker.start(key(1, 0, colors), ctx.clone(), false, |_| panic!("queued an intermediate request")).unwrap());
        }
        release.send(()).unwrap();
        let (old, result) = finish(&mut worker);
        assert!(result.is_ok());
        let latest = key(1, 0, 256);
        assert_ne!(old, latest); // The canvas paints this as the drag's frame; the newest one is computed next.
        assert!(worker.start(latest.clone(), ctx, false, |_| Computed { result: None, ms: 1.0, fast: false, pivot: None }).unwrap());
        assert_eq!(finish(&mut worker).0, latest);
    }

    #[test]
    fn an_open_adjustment_keeps_its_worker_until_preview_is_disabled() {
        let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 4, "height": 4})).unwrap();
        let id = crate::adjust_dialog::open_with_params(&mut app, "image.adjustments.brightnessContrast", &json!({"legacy": true, "contrast": 40})).unwrap();
        let ctx = app.ctx().clone();
        let mut request = key(1, 0, 8);
        request.dialog = id;
        let (send_job, job) = std::sync::mpsc::channel();
        let (release, wait) = std::sync::mpsc::channel::<()>();
        app.filter_preview_worker
            .start(request.clone(), ctx.clone(), false, move |control| {
                send_job.send(control.clone()).unwrap();
                let _ = wait.recv_timeout(std::time::Duration::from_secs(5));
                Computed { result: None, ms: 0.0, fast: false, pivot: None }
            })
            .unwrap();
        let job = job.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        discard_closed(&mut app);
        assert!(!job.cancelled(), "the open adjustment owns the worker");

        app.framework.dialogs.set_json_field(&ctx, id, "preview", json!(false)).unwrap();
        discard_closed(&mut app);
        assert!(job.cancelled(), "turning off Preview releases the worker");
        release.send(()).unwrap();
        let worker = &mut app.filter_preview_worker;
        finish_cancelled(worker);

        // Turning Preview back on can reuse the same request without a stale result.
        assert!(worker.start(request.clone(), ctx, false, |_| Computed { result: None, ms: 1.0, fast: false, pivot: None }).unwrap());
        assert_eq!(finish(worker).0, request);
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
        worker.start(key(1, 0, 64), Default::default(), false, |_| panic!("synthetic preview failure")).unwrap();
        assert!(finish(&mut worker).1.is_err());
        assert!(!worker.busy());
        worker.start(key(1, 0, 128), Default::default(), false, |_| Computed { result: None, ms: 0.0, fast: false, pivot: None }).unwrap();
        assert!(finish(&mut worker).1.is_ok());
    }

    #[test]
    fn a_stale_preview_is_cancelled_only_once_the_values_settle() {
        // Cancelling on every slider step meant no preview finished until the slider stopped.
        let mut worker = Worker::default();
        let (send_job, job) = std::sync::mpsc::channel();
        let (release, wait) = std::sync::mpsc::channel::<()>();
        worker
            .start(key(1, 0, 8), Default::default(), false, move |ctx| {
                send_job.send(ctx.clone()).unwrap();
                let _ = wait.recv_timeout(std::time::Duration::from_secs(5));
                Computed { result: None, ms: 0.0, fast: false, pivot: None }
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
        finish_cancelled(&mut worker);
        // A running preview for the settled request itself is never cancelled.
        let (send_job, job) = std::sync::mpsc::channel();
        worker
            .start(key(1, 0, 128), Default::default(), false, move |ctx| {
                send_job.send(ctx.clone()).unwrap();
                Computed { result: None, ms: 0.0, fast: false, pivot: None }
            })
            .unwrap();
        let job = job.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        worker.supersede(&key(1, 0, 128), 99_999.0);
        assert!(!job.cancelled());
        let _ = finish(&mut worker);
    }

    /// Preview off while a preview computes cancels it (`discard_closed`); turned on again with the
    /// same values, the canvas asks for the same request. The cancelled run's empty result must not
    /// come back as that request's preview, or nothing computes it again.
    #[test]
    fn a_cancelled_preview_is_discarded_so_the_same_request_runs_again() {
        let mut worker = Worker::default();
        let (send_job, job) = std::sync::mpsc::channel();
        let (release, wait) = std::sync::mpsc::channel::<()>();
        worker
            .start(key(1, 0, 8), Default::default(), false, move |ctx| {
                send_job.send(ctx.clone()).unwrap();
                let _ = wait.recv_timeout(std::time::Duration::from_secs(5));
                // As the canvas's job does: a cancelled run reports no result.
                Computed { result: None, ms: 0.0, fast: false, pivot: None }
            })
            .unwrap();
        let job = job.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        worker.running.as_ref().unwrap().job.cancel();
        assert!(job.cancelled());
        release.send(()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while worker.busy() {
            assert!(worker.poll().is_none(), "a cancelled preview's result is discarded");
            assert!(std::time::Instant::now() < deadline, "the cancelled preview did not stop");
            std::thread::yield_now();
        }
        assert!(worker.start(key(1, 0, 8), Default::default(), false, |_| Computed { result: None, ms: 0.0, fast: false, pivot: None }).unwrap());
        assert_eq!(finish(&mut worker).0, key(1, 0, 8), "the same request computes again");
    }
}
