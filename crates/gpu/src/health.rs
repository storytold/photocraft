//! Device health (#243): notices a lost wgpu device or an uncaptured wgpu error so callers stop
//! issuing GPU work and fall back to the CPU compositor instead of panicking.
//!
//! wgpu's default uncaptured-error handler panics ("Buffer 'pc_compose_uniforms' is invalid"
//! after the OS killed a huge submission), and `Device::poll` panics on a lost device whatever
//! the handler. [`DeviceHealth::watch`] replaces the handler with one that records the fault,
//! registers the device-lost callback, and [`DeviceHealth::wait`] polls only while the device is
//! healthy (catching the poll's panic as a last resort). Every GPU entry point checks
//! [`DeviceHealth::fault`] first.
//!
//! Builds for the web too: the callbacks only touch atomics and a mutex.

use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

#[cfg(not(target_arch = "wasm32"))]
use std::time::{Duration, Instant};

/// Outcome of a bounded wait for submitted GPU work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitOutcome {
    /// The submitted work finished before the deadline.
    Finished,
    /// The deadline passed (or the device faulted) before the work finished.
    TimedOut,
    /// The caller cancelled the wait before the work finished.
    Cancelled,
}

/// Why the GPU can't be used any more.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The device was lost (driver reset, the OS killed a submission, `Device::destroy`).
    Lost(String),
    /// An uncaptured wgpu error (out of memory, validation, internal): the GPU output can't be
    /// trusted, and on most drivers the device is about to be lost anyway.
    Error(String),
    /// A panic in the work around GPU calls (compositing, texel conversion) that polling the device did not find lost:
    /// a bug, not a device failure. The GPU is not used again, but nothing says the window can't be drawn, so the app
    /// keeps it open (after saving unsaved work for recovery). Seen through [`DeviceHealth::fault`] only while no
    /// [`Fault::Lost`] or [`Fault::Error`] was recorded; [`DeviceHealth::panicked`] always has it.
    Panicked(String),
}

impl Fault {
    /// Whether the device itself was lost (rather than an error reported).
    pub fn is_lost(&self) -> bool {
        matches!(self, Fault::Lost(_))
    }

    /// An out-of-memory error on a device that still works: freeing memory and trying again can
    /// succeed, unlike after a loss or a validation error (#6564). Only wgpu's own out-of-memory
    /// error is recorded with exactly [`OUT_OF_MEMORY`]; a validation error that merely mentions
    /// memory is not one.
    pub fn is_out_of_memory(&self) -> bool {
        matches!(self, Fault::Error(s) if s == OUT_OF_MEMORY)
    }

    /// Why a lost device was lost, as far as its message says (`None` for an error on a device
    /// that still works). wgpu-hal reports a Vulkan result it doesn't map as `Unexpected`
    /// ("driver implementation is at fault") and drops the `vk::Result`, so for that cause the
    /// message is all there is to log (#10464).
    pub fn loss_cause(&self) -> Option<LossCause> {
        match self {
            Fault::Lost(s) => Some(LossCause::of(s)),
            Fault::Error(_) | Fault::Panicked(_) => None,
        }
    }

    /// What the canvas does about this fault: `auto_retries` is how many out-of-memory rebuilds
    /// this session already did, `max_auto_retries` how many it may do. Pure, so the table of
    /// faults and actions is testable without a GPU.
    pub fn recovery(&self, auto_retries: u32, max_auto_retries: u32) -> Recovery {
        match self {
            Fault::Lost(_) | Fault::Panicked(_) => Recovery::CpuForSession,
            Fault::Error(_) if self.is_out_of_memory() && auto_retries < max_auto_retries => Recovery::RebuildCanvas,
            Fault::Error(_) => Recovery::CpuUntilRetry,
        }
    }

    /// The driver's or wgpu's message.
    pub fn detail(&self) -> &str {
        match self {
            Fault::Lost(s) | Fault::Error(s) | Fault::Panicked(s) => s,
        }
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Fault::Lost(s) if s.is_empty() => f.write_str("GPU device lost"),
            Fault::Lost(s) => write!(f, "GPU device lost: {s}"),
            Fault::Error(s) => write!(f, "GPU error: {s}"),
            Fault::Panicked(s) => write!(f, "GPU work panicked: {s}"),
        }
    }
}

/// The text of a caught panic's payload (`panic!` with a message gives a `String` or a `&str`).
fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload.downcast_ref::<String>().cloned().or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_string())).unwrap_or_else(|| "(no message)".into())
}

/// Whether the text of a wgpu error says the device is lost: errors about lost or destroyed objects follow a device
/// loss whose callback may not have run yet (it fires on the next poll).
fn names_a_loss(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("lost") || lower.contains("destroyed")
}

/// The message an out-of-memory [`Fault::Error`] carries (wgpu's `Error::OutOfMemory`).
pub const OUT_OF_MEMORY: &str = "Out of Memory";

/// What to do about a [`Fault`] (see [`Fault::recovery`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recovery {
    /// Out of memory on a device that still works: the dropped canvas freed its memory, so build
    /// a new one at once (#6564).
    RebuildCanvas,
    /// An error on a device that still works (validation, internal, or out of memory again):
    /// draw on the CPU and let the user choose Retry GPU (#6577).
    CpuUntilRetry,
    /// The device is lost and can't be used again in this process, or GPU work panicked: draw on
    /// the CPU for the rest of the session. When the window is drawn with a lost device, it can't
    /// be drawn any more either (see [`DeviceHealth::device_lost`]).
    CpuForSession,
}

/// Why a device was lost, from the message wgpu passes to the device-lost callback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LossCause {
    /// `Device::destroy` (a simulated loss, or the app tearing the device down).
    Destroyed,
    /// wgpu-hal's `DeviceError::Unexpected`: a driver result it has no mapping for. wgpu-core
    /// loses the device for it and the `vk::Result` is not kept.
    DriverFault,
    /// wgpu-hal's `DeviceError::OutOfMemory`, which wgpu-core also answers by losing the device
    /// when the failing call can't recover.
    OutOfMemory,
    /// The driver reset or removed the device ("Device is lost", a poll that found it gone).
    Reset,
    /// A message none of the above recognises.
    Other,
}

impl LossCause {
    /// Classify a device-lost message, case-insensitively. The strings are wgpu-hal's
    /// `DeviceError` display texts and this crate's own ("device destroyed", "lost by the
    /// driver", "the device stopped responding").
    pub fn of(message: &str) -> Self {
        let m = message.to_ascii_lowercase();
        if m.contains("destroyed") {
            Self::Destroyed
        } else if m.contains("unexpected error variant") || m.contains("driver implementation is at fault") {
            Self::DriverFault
        } else if m.contains("out of memory") {
            Self::OutOfMemory
        } else if m.contains("lost") || m.contains("stopped responding") {
            Self::Reset
        } else {
            Self::Other
        }
    }

    /// Short English wording for logs and notices.
    pub fn describe(self) -> &'static str {
        match self {
            Self::Destroyed => "the device was destroyed",
            Self::DriverFault => "the graphics driver reported an unexpected error",
            Self::OutOfMemory => "the graphics device ran out of memory",
            Self::Reset => "the graphics driver reset or removed the device",
            Self::Other => "the graphics device stopped working",
        }
    }
}

#[derive(Default)]
struct Inner {
    faulted: AtomicBool,
    fault: Mutex<Option<Fault>>,
    errors: AtomicU64,
    /// wgpu itself reported the device lost (see [`DeviceHealth::device_lost`]).
    device_lost: AtomicBool,
    /// What the first panic in guarded GPU work said ([`DeviceHealth::note_panic`]). Kept apart from `fault`, which keeps
    /// the first fault and lets a loss or an out-of-memory error replace it: a panic must not be hidden by one recorded
    /// earlier or replaced by one recorded later.
    panicked: Mutex<Option<String>>,
}

/// Shared health flag of one wgpu device. Cheap to clone; every clone sees the same state.
#[derive(Clone, Default)]
pub struct DeviceHealth(Arc<Inner>);

impl fmt::Debug for DeviceHealth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceHealth").field("fault", &self.fault()).field("errors", &self.errors()).finish()
    }
}

impl DeviceHealth {
    /// A healthy flag not attached to a device (tests, CPU-only callers).
    pub fn new() -> Self {
        Self::default()
    }

    /// Watch `device`: its device-lost callback and uncaptured errors mark the returned flag
    /// instead of panicking. Replaces any handler set before (wgpu keeps one of each).
    pub fn watch(device: &wgpu::Device) -> Self {
        let health = Self::new();
        let lost = health.clone();
        // Called by wgpu with its own locks held: only record, never call back into wgpu.
        device.set_device_lost_callback(move |reason, message| {
            let detail = match (reason, message.is_empty()) {
                (wgpu::DeviceLostReason::Destroyed, true) => "device destroyed".to_string(),
                (_, true) => "lost by the driver".to_string(),
                (_, false) => message,
            };
            log::error!("wgpu device lost ({reason:?}): {detail}");
            lost.0.device_lost.store(true, Ordering::Release);
            lost.mark(Fault::Lost(detail));
        });
        let errors = health.clone();
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| errors.uncaptured(&e)));
        health
    }

    /// Record an uncaptured wgpu error.
    fn uncaptured(&self, e: &wgpu::Error) {
        self.0.errors.fetch_add(1, Ordering::Relaxed);
        let text = e.to_string();
        log::error!("uncaptured wgpu error: {text}");
        self.mark(fault_of(e));
    }

    /// Record an error an error scope caught.
    ///
    /// [`DeviceHealth::watch`]'s uncaptured-error handler never sees a scoped error, so without
    /// this a watched device would keep being handed to a GPU that has already failed. Polls
    /// first: a lost device is a [`Fault::Lost`], and its callback may not have run yet (it fires
    /// on a poll, and `Device::poll` panics on a lost device).
    ///
    /// The poll is a single non-blocking check, never a fence wait. This runs on the UI thread
    /// immediately after a failed frame, so `PollType::Wait` with no timeout would stall the app
    /// until every in-flight submission drained (or forever, if the device is wedged). A
    /// non-blocking poll loses nothing here: wgpu still reads the fence and fires the
    /// device-lost callback for a lost device, it just never blocks waiting for one.
    ///
    /// A device that only recorded an error is still polled and marked, so a loss or an
    /// out-of-memory error can upgrade that fault as [`DeviceHealth::mark`] allows (#6564).
    pub fn caught(&self, device: &wgpu::Device, error: &wgpu::Error) {
        if self.lost() {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.poll(device);
        #[cfg(target_arch = "wasm32")]
        let _ = device;
        if self.lost() {
            return;
        }
        self.mark(fault_of(error));
    }

    fn lost(&self) -> bool {
        self.fault().is_some_and(|f| f.is_lost())
    }

    /// Mark the device unusable. The first fault is kept; a later device loss upgrades an error,
    /// and a later out-of-memory error upgrades another one, so the canvas can still recover by
    /// itself when memory ran out after a validation error in the same frame (#6564).
    pub fn mark(&self, fault: Fault) {
        let mut slot = self.0.fault.lock().unwrap_or_else(PoisonError::into_inner);
        let replace = match slot.as_ref() {
            None => true,
            Some(old) => !old.is_lost() && (fault.is_lost() || (fault.is_out_of_memory() && !old.is_out_of_memory())),
        };
        if replace {
            *slot = Some(fault);
        }
        self.0.faulted.store(true, Ordering::Release);
    }

    /// Whether the device may still be used.
    pub fn is_ok(&self) -> bool {
        !self.0.faulted.load(Ordering::Acquire)
    }

    /// Why the device can't be used, if it can't: the recorded loss or error, else the panic in GPU work.
    pub fn fault(&self) -> Option<Fault> {
        if self.is_ok() {
            return None;
        }
        let recorded = self.0.fault.lock().unwrap_or_else(PoisonError::into_inner).clone();
        recorded.or_else(|| self.panicked().map(Fault::Panicked))
    }

    /// Uncaptured wgpu errors seen so far.
    pub fn errors(&self) -> u64 {
        self.0.errors.load(Ordering::Relaxed)
    }

    /// What the first panic in guarded GPU work said (its first line and its first "Caused by" line), if one happened.
    /// Independent of [`fault`](Self::fault): a recorded error before it, or an out-of-memory error after it, don't
    /// hide it.
    pub fn panicked(&self) -> Option<String> {
        self.0.panicked.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Whether wgpu itself reported the device lost: its device-lost callback ran, or polling it
    /// panicked. Unlike a fault recorded with [`mark`](Self::mark) (a simulated loss, or an
    /// uncaptured error that names one), nothing drawn with the device reaches the screen any
    /// more, the window's own frames included (#3438).
    pub fn device_lost(&self) -> bool {
        self.0.device_lost.load(Ordering::Acquire)
    }

    /// Non-blocking poll that runs even after a fault was recorded, so a device that is lost
    /// later (a driver reset while the app sat idle or the PC slept) is noticed before the next
    /// frame is drawn with it. Skipped once [`device_lost`](Self::device_lost).
    pub fn probe(&self, device: &wgpu::Device) {
        if self.device_lost() {
            return;
        }
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| device.poll(wgpu::PollType::Poll))).is_err() {
            self.lost_by_poll();
        }
    }

    /// Run GPU work (queue writes, submissions) unless the device is already unusable, and
    /// catch a panic in it ([`note_panic`](Self::note_panic)). wgpu can panic inside `Queue::write_*` when the
    /// device was lost but its lost callback hasn't run yet (a DirectX 12 device removed between polls, #13529), and
    /// the closure may hold CPU work (compositing, texture conversion) that panics for its own reasons. `None` when
    /// the work was skipped or panicked; the device must not be used again after that.
    pub fn guard<R>(&self, device: Option<&wgpu::Device>, work: impl FnOnce() -> R) -> Option<R> {
        if !self.is_ok() {
            return None;
        }
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)) {
            Ok(r) => Some(r),
            Err(payload) => {
                self.note_panic(payload.as_ref(), device);
                None
            }
        }
    }

    /// A panic was caught in GPU work. The text never decides whether the device is lost: the panic is recorded as
    /// such ([`panicked`](Self::panicked); the GPU is no longer used), and the device is asked (`device`, polled as
    /// [`probe`](Self::probe) does). Only a device that really is lost takes the loss path
    /// ([`device_lost`](Self::device_lost): recovery save, then close), now or on a later frame when its callback
    /// reports it.
    pub fn note_panic(&self, payload: &(dyn std::any::Any + Send), device: Option<&wgpu::Device>) {
        let detail = panic_detail(&panic_message(payload));
        log::error!("GPU work panicked: {detail}");
        self.0.panicked.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert(detail);
        self.0.faulted.store(true, Ordering::Release);
        if let Some(device) = device {
            self.probe(device);
        }
    }

    /// `Device::poll` panicked: wgpu found the device lost.
    fn lost_by_poll(&self) {
        self.0.device_lost.store(true, Ordering::Release);
        self.mark(Fault::Lost("the device stopped responding".into()));
    }

    /// Block until `index` (or all submitted work) finished, unless the device is unusable.
    /// Returns whether the device is still healthy afterwards. `Device::poll` panics on a lost
    /// device, so a panic is caught and recorded as a loss (native only; the web has no blocking
    /// wait).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn wait(&self, device: &wgpu::Device, index: Option<wgpu::SubmissionIndex>) -> bool {
        self.wait_idle(device, index);
        self.is_ok()
    }

    /// Like [`Self::wait`], but returns whether the wait completed: `false` also when the poll
    /// itself failed, so the work may still be running.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn wait_idle(&self, device: &wgpu::Device, index: Option<wgpu::SubmissionIndex>) -> bool {
        if !self.is_ok() {
            return false;
        }
        let poll = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| device.poll(wgpu::PollType::Wait { submission_index: index, timeout: None })));
        match poll {
            Ok(Ok(_)) => self.is_ok(),
            Ok(Err(e)) => {
                log::warn!("wgpu poll: {e}");
                false
            }
            Err(_) => {
                self.lost_by_poll();
                false
            }
        }
    }

    /// Non-blocking poll (reclaims staging memory), skipped once the device is unusable.
    pub fn poll(&self, device: &wgpu::Device) {
        if !self.is_ok() {
            return;
        }
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| device.poll(wgpu::PollType::Poll))).is_err() {
            self.lost_by_poll();
        }
    }

    /// Like [`Self::wait`], but bounded: returns whether the submitted work finished within
    /// `timeout`. A timeout (or a poll that fails without reporting a loss) marks the device
    /// faulted, so later exports stop submitting work to a wedged GPU instead of each waiting the
    /// full timeout again. A device that was already faulted returns `false` untouched.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn wait_timeout(&self, device: &wgpu::Device, index: Option<wgpu::SubmissionIndex>, timeout: Duration) -> bool {
        self.wait_timeout_cancellable(device, index, timeout, &|| false) == WaitOutcome::Finished
    }

    /// [`Self::wait_timeout`] that polls in short slices and checks `cancelled` between them, so a
    /// cancelled headless export stops waiting promptly while keeping the same overall deadline.
    /// A slice timeout means "not finished yet"; only the overall deadline (or a failed poll)
    /// marks the device faulted.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn wait_timeout_cancellable(
        &self,
        device: &wgpu::Device,
        index: Option<wgpu::SubmissionIndex>,
        timeout: Duration,
        cancelled: &(dyn Fn() -> bool + Sync),
    ) -> WaitOutcome {
        if !self.is_ok() {
            return WaitOutcome::TimedOut;
        }
        let mut failure = None;
        let outcome = wait_slices(timeout, cancelled, |slice| {
            let poll = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                device.poll(wgpu::PollType::Wait { submission_index: index.clone(), timeout: Some(slice) })
            }));
            match poll {
                Ok(Ok(_)) => {
                    if self.is_ok() {
                        SlicePoll::Done
                    } else {
                        SlicePoll::Failed
                    }
                }
                Ok(Err(wgpu::PollError::Timeout)) => SlicePoll::Pending,
                Ok(Err(e)) => {
                    failure = Some(format!("GPU poll failed: {e}"));
                    SlicePoll::Failed
                }
                Err(_) => {
                    self.lost_by_poll();
                    SlicePoll::Failed
                }
            }
        });
        if outcome == WaitOutcome::TimedOut && self.is_ok() {
            let fault = failure.map_or_else(|| Fault::Lost(format!("GPU wait timed out after {:.1} s", timeout.as_secs_f64())), Fault::Error);
            self.mark(fault);
        }
        outcome
    }
}

/// What one bounded poll reported.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SlicePoll {
    Done,
    Pending,
    Failed,
}

/// Wait for `total`, polling in slices no longer than 100 ms and checking `cancelled` between
/// them. A slice that times out is pending, not a failure; only the overall deadline or a failed
/// poll ends the wait early.
#[cfg(not(target_arch = "wasm32"))]
fn wait_slices(total: Duration, cancelled: &(dyn Fn() -> bool + Sync), mut poll: impl FnMut(Duration) -> SlicePoll) -> WaitOutcome {
    const SLICE: Duration = Duration::from_millis(100);
    let start = Instant::now();
    loop {
        if cancelled() {
            return WaitOutcome::Cancelled;
        }
        let remaining = total.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            return WaitOutcome::TimedOut;
        }
        match poll(remaining.min(SLICE)) {
            SlicePoll::Done => return WaitOutcome::Finished,
            SlicePoll::Pending => {}
            SlicePoll::Failed => return WaitOutcome::TimedOut,
        }
    }
}

/// The fault a wgpu error stands for. Errors about invalid or lost objects follow a device loss
/// whose callback may not have run yet (it fires on the next poll), so they count as a loss
/// rather than as an error. Only wgpu's own out-of-memory error is [`OUT_OF_MEMORY`].
fn fault_of(e: &wgpu::Error) -> Fault {
    let text = e.to_string();
    if matches!(e, wgpu::Error::OutOfMemory { .. }) {
        Fault::Error(OUT_OF_MEMORY.into())
    } else if says_lost(&text) {
        // wgpu-core loses the device for a driver fault ("Unexpected error variant"), whether the
        // error reaches us before or after the device-lost callback (#10464). Keep the line that
        // says so: `Fault::loss_cause` reads the stored text, and it may not be the first line.
        Fault::Lost(first_line(text.lines().find(|l| says_lost(l)).unwrap_or(&text)))
    } else {
        Fault::Error(first_line(&text))
    }
}

/// Whether a wgpu error text says the device is lost, destroyed or hit a driver fault.
fn says_lost(text: &str) -> bool {
    names_a_loss(text) || LossCause::of(text) == LossCause::DriverFault
}

fn first_line(s: &str) -> String {
    let line = s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let mut out: String = line.chars().take(200).collect();
    if line.chars().count() > 200 {
        out.push('…');
    }
    out
}

/// What a panic message is kept as: its first line, and the first line under its "Caused by" (wgpu's errors end in
/// their cause), within the length [`first_line`] allows.
fn panic_detail(message: &str) -> String {
    let mut lines = message.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = lines.next().unwrap_or("");
    let cause = lines.by_ref().find(|l| l.starts_with("Caused by")).and_then(|l| {
        let rest = l.trim_start_matches("Caused by").trim_start_matches(':').trim();
        if rest.is_empty() { lines.next() } else { Some(rest) }
    });
    first_line(&match cause {
        Some(cause) => format!("{first} (caused by {cause})"),
        None => first.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A panic in guarded work is recorded as a panic whatever its text says: only the device decides whether it is
    /// lost (the text of an unrelated panic may mention "lost" or "destroyed", and wgpu's own is not always in one
    /// form). It survives a fault recorded before it and one that replaces a fault after it (#13817).
    #[test]
    fn a_panic_is_recorded_apart_from_the_faults() {
        for message in ["Error in Queue::write_texture: Parent device is lost", "the cache was destroyed", "index out of bounds"] {
            let h = DeviceHealth::new();
            assert_eq!(h.guard(None, || -> u32 { std::panic::panic_any(message.to_string()) }), None);
            assert!(!h.device_lost(), "{message}: the text doesn't make a loss");
            assert!(!h.is_ok() && h.panicked().as_deref() == Some(message));
            assert!(matches!(h.fault(), Some(Fault::Panicked(_))));
            assert_eq!(h.guard(None, || 1), None, "no GPU work after a panic");
        }
        let literal = DeviceHealth::new();
        assert_eq!(literal.guard(None, || -> u32 { panic!("a &str payload") }), None);
        assert_eq!(literal.panicked().as_deref(), Some("a &str payload"));
        // An error recorded first keeps `fault`, and a later out-of-memory one replaces it: the panic is still there.
        let h = DeviceHealth::new();
        h.mark(Fault::Error("Validation Error".into()));
        h.note_panic(&"boom".to_string(), None);
        assert_eq!(h.fault(), Some(Fault::Error("Validation Error".into())));
        h.mark(Fault::Error(OUT_OF_MEMORY.into()));
        assert!(h.fault().is_some_and(|f| f.is_out_of_memory()));
        assert_eq!(h.panicked().as_deref(), Some("boom"));
        // A panic after a loss changes nothing about the loss.
        let h = DeviceHealth::new();
        h.mark(Fault::Lost("simulated".into()));
        h.note_panic(&"boom".to_string(), None);
        assert!(h.fault().is_some_and(|f| f.is_lost()));
    }

    /// The kept text is one line, with the cause that follows "Caused by" and within the cap.
    #[test]
    fn a_panic_keeps_its_first_line_and_its_cause() {
        let kept = panic_detail("Error in Queue::submit\nstack frame\nCaused by:\n  In a pass\n    deeper");
        assert!(!kept.contains('\n') && kept.starts_with("Error in Queue::submit") && kept.contains("In a pass"), "{kept}");
        assert!(!kept.contains("stack frame") && !kept.contains("deeper"), "{kept}");
        let plain = panic_detail("only\nthe first\nline");
        assert!(plain.contains("only") && !plain.contains("first"), "{plain}");
        let long = panic_detail(&format!("a\nCaused by: {}", "x".repeat(400)));
        assert!(long.chars().count() <= 201 && long.ends_with('…'), "{long}");
    }

    #[test]
    fn first_fault_wins_but_loss_upgrades_an_error() {
        let h = DeviceHealth::new();
        assert!(h.is_ok());
        assert_eq!(h.fault(), None);
        h.mark(Fault::Error("out of memory".into()));
        assert!(!h.is_ok());
        let c = h.clone();
        c.mark(Fault::Error("second".into()));
        assert_eq!(h.fault(), Some(Fault::Error("out of memory".into())));
        c.mark(Fault::Lost("reset".into()));
        assert_eq!(h.fault(), Some(Fault::Lost("reset".into())));
        c.mark(Fault::Lost("later".into()));
        assert_eq!(h.fault().map(|f| f.to_string()).as_deref(), Some("GPU device lost: reset"));
        // A recorded loss is not wgpu reporting the device lost (#3438).
        assert!(!h.device_lost());
    }

    fn internal(description: &str) -> wgpu::Error {
        wgpu::Error::Internal { source: description.into(), description: description.into() }
    }

    fn validation(description: &str) -> wgpu::Error {
        wgpu::Error::Validation { source: description.into(), description: description.into() }
    }

    /// #10464: wgpu-hal's `DeviceError::Unexpected` text reaches the app as the device-lost message
    /// (wgpu-core loses the device for it). Every message wgpu-hal can produce maps to a cause.
    #[test]
    fn loss_messages_name_their_cause() {
        let unexpected = "Unexpected error variant (driver implementation is at fault)";
        assert_eq!(LossCause::of(unexpected), LossCause::DriverFault);
        assert_eq!(LossCause::of(&unexpected.to_uppercase()), LossCause::DriverFault);
        assert_eq!(LossCause::of("Device is lost"), LossCause::Reset);
        assert_eq!(LossCause::of("lost by the driver"), LossCause::Reset);
        assert_eq!(LossCause::of("the device stopped responding"), LossCause::Reset);
        assert_eq!(LossCause::of("Out of memory"), LossCause::OutOfMemory);
        assert_eq!(LossCause::of("Out of Memory"), LossCause::OutOfMemory);
        assert_eq!(LossCause::of("device destroyed"), LossCause::Destroyed);
        assert_eq!(LossCause::of(""), LossCause::Other);
        assert_eq!(LossCause::of("something nobody wrote yet"), LossCause::Other);
        // Never panics on odd input, including multi-byte text.
        assert_eq!(LossCause::of("設備遺失 ✓"), LossCause::Other);
        // Every cause has wording for the log and the notice.
        for cause in [LossCause::Destroyed, LossCause::DriverFault, LossCause::OutOfMemory, LossCause::Reset, LossCause::Other] {
            assert!(!cause.describe().is_empty());
        }
        assert_eq!(Fault::Lost(unexpected.into()).loss_cause(), Some(LossCause::DriverFault));
        assert_eq!(Fault::Error("Validation Error".into()).loss_cause(), None);
    }

    /// An error that wgpu raises for a driver fault, or that names a lost device, is a loss: the
    /// device is gone (or about to be) whichever of the error and the lost callback comes first.
    #[test]
    fn wgpu_errors_classify_into_faults() {
        let oom = wgpu::Error::OutOfMemory { source: "x".into() };
        assert_eq!(fault_of(&oom), Fault::Error(OUT_OF_MEMORY.into()));
        assert!(fault_of(&oom).is_out_of_memory());
        assert_eq!(
            fault_of(&internal("Unexpected error variant (driver implementation is at fault)")),
            Fault::Lost("Unexpected error variant (driver implementation is at fault)".into())
        );
        assert!(fault_of(&internal("Parent device is lost")).is_lost());
        assert!(fault_of(&validation("Buffer 'pc_compose_uniforms' is invalid\nBuffer is destroyed")).is_lost());
        assert_eq!(fault_of(&validation("Buffer size 12 is not a multiple of 4")), Fault::Error("Buffer size 12 is not a multiple of 4".into()));
        // A validation error that merely talks about memory is neither a loss nor an OOM.
        let memory = fault_of(&validation("allocation would run out of memory"));
        assert!(!memory.is_lost() && !memory.is_out_of_memory());
        // The text shown to the user is one line, capped.
        assert!(fault_of(&internal(&"x".repeat(1000))).detail().chars().count() <= 201);
    }

    /// The table of faults and what the canvas does about each (#6564, #6577, #243).
    #[test]
    fn faults_map_to_a_recovery() {
        let oom = Fault::Error(OUT_OF_MEMORY.into());
        let validation = Fault::Error("Validation Error".into());
        let lost = Fault::Lost("Unexpected error variant (driver implementation is at fault)".into());
        let max = 3;
        // Out of memory on a live device is retried by itself while the budget lasts, then waits
        // for the user.
        for used in 0..max {
            assert_eq!(oom.recovery(used, max), Recovery::RebuildCanvas, "retry {used}");
        }
        assert_eq!(oom.recovery(max, max), Recovery::CpuUntilRetry);
        assert_eq!(oom.recovery(u32::MAX, max), Recovery::CpuUntilRetry);
        assert_eq!(oom.recovery(0, 0), Recovery::CpuUntilRetry, "a budget of none never retries");
        // Other errors are never retried by themselves.
        assert_eq!(validation.recovery(0, max), Recovery::CpuUntilRetry);
        // A loss or panic is final for the process, whatever the retry budget.
        assert_eq!(lost.recovery(0, max), Recovery::CpuForSession);
        assert_eq!(Fault::Lost(String::new()).recovery(0, 0), Recovery::CpuForSession);
        assert_eq!(Fault::Lost(OUT_OF_MEMORY.into()).recovery(0, max), Recovery::CpuForSession, "an out-of-memory loss is not an out-of-memory error");
        assert_eq!(Fault::Panicked("boom".into()).recovery(0, max), Recovery::CpuForSession);
    }

    /// A device-lost callback and an uncaptured error from the driver-fault path mark the same
    /// flag: later calls see the loss, and a poll does nothing.
    #[test]
    fn a_driver_fault_error_marks_the_device_lost() {
        let h = DeviceHealth::new();
        h.uncaptured(&internal("Unexpected error variant (driver implementation is at fault)"));
        assert!(!h.is_ok());
        assert!(h.fault().is_some_and(|f| f.is_lost() && f.loss_cause() == Some(LossCause::DriverFault)));
        assert_eq!(h.errors(), 1);
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn wait_slices_cancel_timeout_and_completion() {
        let never = || false;
        assert_eq!(wait_slices(Duration::ZERO, &never, |_| SlicePoll::Done), WaitOutcome::TimedOut);
        assert_eq!(wait_slices(Duration::from_secs(1), &never, |_| SlicePoll::Done), WaitOutcome::Finished);
        assert_eq!(wait_slices(Duration::from_secs(1), &never, |_| SlicePoll::Failed), WaitOutcome::TimedOut);

        let mut polls = 0;
        let outcome = wait_slices(Duration::from_secs(1), &never, |_| {
            polls += 1;
            if polls < 3 { SlicePoll::Pending } else { SlicePoll::Done }
        });
        assert_eq!(outcome, WaitOutcome::Finished);
        assert_eq!(polls, 3, "a timed-out slice must be retried, not treated as failure");

        let cancelled = || true;
        let mut called = false;
        assert_eq!(
            wait_slices(Duration::from_secs(1), &cancelled, |_| {
                called = true;
                SlicePoll::Done
            }),
            WaitOutcome::Cancelled
        );
        assert!(!called, "cancellation must be checked before polling");
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn wait_slices_observes_cancel_while_pending() {
        let flag = AtomicBool::new(false);
        let cancelled = || flag.load(Ordering::SeqCst);
        let mut polls = 0;
        let outcome = wait_slices(Duration::from_secs(1), &cancelled, |_| {
            polls += 1;
            flag.store(true, Ordering::SeqCst);
            SlicePoll::Pending
        });
        assert_eq!(outcome, WaitOutcome::Cancelled);
        assert_eq!(polls, 1, "cancellation set during a pending poll must end the wait");
    }

    #[test]
    fn fault_text() {
        assert_eq!(Fault::Lost(String::new()).to_string(), "GPU device lost");
        assert_eq!(Fault::Error("x".into()).to_string(), "GPU error: x");
        assert_eq!(first_line("\n  Buffer 'pc' is invalid\nmore"), "Buffer 'pc' is invalid");
        assert_eq!(first_line(&"a".repeat(300)).chars().count(), 201);
        assert!(Fault::Error("Out of Memory".into()).is_out_of_memory());
        assert!(!Fault::Error("Validation Error".into()).is_out_of_memory());
        assert!(!Fault::Error("Validation Error: buffer allocation would run out of memory".into()).is_out_of_memory());
        // A later out-of-memory error replaces another error, but never a loss.
        let h = DeviceHealth::new();
        h.mark(Fault::Error("Validation Error".into()));
        h.mark(Fault::Error(OUT_OF_MEMORY.into()));
        assert!(h.fault().is_some_and(|f| f.is_out_of_memory()));
        h.mark(Fault::Lost("reset".into()));
        h.mark(Fault::Error(OUT_OF_MEMORY.into()));
        assert!(h.fault().is_some_and(|f| f.is_lost()));
        assert!(!Fault::Lost("out of memory".into()).is_out_of_memory());
    }
}
