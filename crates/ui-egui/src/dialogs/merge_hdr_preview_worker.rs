//! A single native HDR preparation at a time, retained by the dialog pump until it exits.
//! Superseding or closing a dialog cancels its job; a late result never reaches another request.

use photocraft_engine::jobs::JobCtx;
use photocraft_engine::photo_cmds::HdrPreview;
use std::sync::mpsc::{Receiver, TryRecvError};

#[derive(Clone, PartialEq)]
pub(super) struct Request {
    pub dialog: craft::ui::dialog::DialogId,
    pub params: serde_json::Value,
    /// Open inputs in their source order, including revisions so in-place source edits invalidate a preview.
    pub documents: Vec<(u64, u64)>,
}

struct Running {
    request: Request,
    rx: Receiver<Result<HdrPreview, String>>,
    job: JobCtx,
}

#[cfg(all(test, not(target_arch = "wasm32")))]
struct StartGate {
    release: Receiver<()>,
    started: std::sync::mpsc::SyncSender<JobCtx>,
}

#[derive(Default)]
pub(super) struct Worker {
    latest: Option<Request>,
    running: Option<Running>,
    #[cfg(all(test, not(target_arch = "wasm32")))]
    next_gate: Option<StartGate>,
}

impl Worker {
    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub fn hold_next(&mut self) -> (std::sync::mpsc::SyncSender<()>, Receiver<JobCtx>) {
        let (release, held) = std::sync::mpsc::sync_channel(1);
        let (started, observed) = std::sync::mpsc::sync_channel(1);
        self.next_gate = Some(StartGate { release: held, started });
        (release, observed)
    }

    pub fn want(&mut self, request: Option<Request>) {
        if let Some(running) = &self.running
            && request.as_ref() != Some(&running.request)
        {
            running.job.cancel();
        }
        self.latest = request;
    }

    /// Cancel the current preview and return its terminal receiver. The owner drains it outside the worker lock.
    pub fn cancel_for_merge(&mut self) -> Option<Receiver<Result<HdrPreview, String>>> {
        self.want(None);
        self.running.take().map(|running| running.rx)
    }

    pub fn busy(&self) -> bool {
        self.running.is_some()
    }

    /// A canceled decoder can still be finishing. Do not queue another preparation or its input snapshots.
    pub fn start(
        &mut self,
        request: Request,
        ctx: egui::Context,
        compute: impl FnOnce(&JobCtx) -> Result<HdrPreview, String> + Send + 'static,
    ) -> Result<bool, String> {
        if self.busy() || self.latest.as_ref() != Some(&request) {
            return Ok(false);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            let job = JobCtx::new();
            let work = job.clone();
            #[cfg(test)]
            let gate = self.next_gate.take();
            std::thread::Builder::new()
                .name("hdr-white-point-preview".into())
                .spawn(move || {
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        #[cfg(test)]
                        if let Some(gate) = gate {
                            gate.started.send(work.clone()).map_err(|_| "HDR test observer closed".to_string())?;
                            gate.release.recv_timeout(std::time::Duration::from_secs(30)).map_err(|_| "HDR test preparation was not released".to_string())?;
                        }
                        compute(&work)
                    }))
                    .unwrap_or_else(|_| Err("HDR preview preparation failed".into()));
                    // The one-shot compute and its snapshots have finished before this terminal signal.
                    // Requesting a repaint is not part of the merge barrier.
                    let _ = tx.send(result);
                    ctx.request_repaint();
                })
                .map_err(|error| format!("Could not start HDR preview: {error}"))?;
            self.running = Some(Running { request, rx, job });
            Ok(true)
        }
        #[cfg(target_arch = "wasm32")]
        {
            // The HDR merge is not a cooperative StepWork calculation. Preserve the existing
            // browser preview until those stages can yield; never disable its working preview.
            self.running = Some(inline(request, ctx, compute));
            Ok(true)
        }
    }

    /// Drain terminal results even when their dialog is gone, freeing the slot for the latest request.
    pub fn poll(&mut self) -> Option<(Request, Result<HdrPreview, String>)> {
        let running = self.running.as_ref()?;
        let result = match running.rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err("HDR preview worker stopped before returning a result".into()),
        };
        let running = self.running.take()?;
        (!running.job.cancelled() && self.latest.as_ref() == Some(&running.request)).then_some((running.request, result))
    }
}

/// Browser compatibility path. Native tests exercise this same function, not a disabled-preview stand-in.
#[cfg(any(target_arch = "wasm32", test))]
fn inline(request: Request, ctx: egui::Context, compute: impl FnOnce(&JobCtx) -> Result<HdrPreview, String>) -> Running {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let job = JobCtx::new();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| compute(&job))).unwrap_or_else(|_| Err("HDR preview preparation failed".into()));
    let _ = tx.send(result);
    ctx.request_repaint();
    Running { request, rx, job }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if let Some(running) = &self.running {
            running.job.cancel();
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    fn request(order: u64) -> Request {
        Request {
            dialog: craft::ui::dialog::dialog_id("hdr-preview-worker-test"),
            params: serde_json::json!({"removeGhosts":false}),
            documents: vec![(1, order)],
        }
    }
    fn image() -> HdrPreview {
        HdrPreview { width: 1, height: 1, pixels: vec![[0.18, 0.18, 0.18, 1.0]], histogram: [0; 256], white: 1.0 }
    }
    fn terminal(worker: &mut Worker) -> Option<(Request, Result<HdrPreview, String>)> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let result = worker.poll();
            if !worker.busy() {
                return result;
            }
            assert!(Instant::now() < deadline, "the synthetic worker must finish");
            std::thread::yield_now();
        }
    }

    #[test]
    fn superseding_cancels_without_overlapping_or_publishing_a_stale_result() {
        let mut worker = Worker::default();
        let first = request(0);
        worker.want(Some(first.clone()));
        let (release, held) = mpsc::sync_channel(1);
        let (cancelled, observed) = mpsc::sync_channel(1);
        assert!(
            worker
                .start(first, egui::Context::default(), move |job| {
                    held.recv_timeout(Duration::from_secs(10)).unwrap();
                    cancelled.send(job.cancelled()).unwrap();
                    Ok(image())
                })
                .unwrap()
        );
        let latest = request(1);
        worker.want(Some(latest.clone()));
        assert!(!worker.start(latest.clone(), egui::Context::default(), |_| panic!("must not queue another computation")).unwrap());
        release.send(()).unwrap();
        assert!(observed.recv_timeout(Duration::from_secs(10)).unwrap());
        assert!(terminal(&mut worker).is_none(), "the stale result is discarded");
        assert!(worker.start(latest.clone(), egui::Context::default(), |_| Ok(image())).unwrap());
        let (landed, result) = terminal(&mut worker).unwrap();
        assert!(landed == latest);
        assert_eq!(result.unwrap().pixels, image().pixels);
    }

    #[test]
    fn closing_a_dialog_discards_its_late_result_without_waiting() {
        let mut worker = Worker::default();
        let request = request(0);
        worker.want(Some(request.clone()));
        let (release, held) = mpsc::sync_channel(1);
        assert!(
            worker
                .start(request, egui::Context::default(), move |_| {
                    held.recv_timeout(Duration::from_secs(10)).unwrap();
                    Ok(image())
                })
                .unwrap()
        );
        worker.want(None);
        assert!(worker.busy(), "retain the occupied slot until its decoder actually exits");
        release.send(()).unwrap();
        assert!(terminal(&mut worker).is_none());
    }

    #[test]
    fn browser_inline_compatibility_keeps_the_prepared_preview_available() {
        let request = request(0);
        let mut worker = Worker::default();
        worker.want(Some(request.clone()));
        worker.running = Some(inline(request, egui::Context::default(), |_| Ok(image())));
        let (_, result) = worker.poll().expect("the browser's inline computation is immediately available");
        assert_eq!(result.unwrap().pixels, image().pixels);
        assert!(!worker.busy());
    }

    #[test]
    fn dropping_the_pump_cancels_its_owned_preparation() {
        let request = request(0);
        let mut worker = Worker::default();
        worker.want(Some(request.clone()));
        let (release, held) = mpsc::sync_channel(1);
        let (cancelled, observed) = mpsc::sync_channel(1);
        worker
            .start(request, egui::Context::default(), move |job| {
                held.recv_timeout(Duration::from_secs(10)).unwrap();
                cancelled.send(job.cancelled()).unwrap();
                Ok(image())
            })
            .unwrap();
        drop(worker);
        release.send(()).unwrap();
        assert!(observed.recv_timeout(Duration::from_secs(10)).unwrap());
    }

    #[test]
    fn a_worker_panic_is_reported_only_to_its_current_request() {
        let mut worker = Worker::default();
        let request = request(0);
        worker.want(Some(request.clone()));
        worker.start(request, egui::Context::default(), |_| panic!("synthetic preparation failure")).unwrap();
        let (_, result) = terminal(&mut worker).unwrap();
        assert_eq!(result.err().as_deref(), Some("HDR preview preparation failed"));
    }
}
