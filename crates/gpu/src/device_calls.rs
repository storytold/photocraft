//! Serializing the device's calls that must not overlap.
//!
//! wgpu-hal's GL backend takes one context lock for every call and gives up after a second
//! ("Could not lock adapter context. This is most-likely a deadlock"): a call that waits longer
//! panics, and that panic while another thread drops a pipeline aborts the process. A pipeline
//! build holds the lock while the driver compiles the shader (seconds on some drivers), so on
//! such a backend a build may not run beside another thread's call.
//!
//! Elsewhere the device takes its own calls concurrently, so nothing is serialized there: a
//! build runs beside the app's uploads and draws, which is what keeps the parallel pipeline
//! build worth its threads on DX12 (FXC compiles one shader at a time, #6419).
//!
//! Which threads touch a device, and how each is kept out of a build's way on an exclusive
//! backend (the app's own window device):
//!
//! - The drawing thread: the window's frames and present, the canvas's uploads, mips and
//!   paints. On an exclusive backend the compositor and Camera Raw pipeline builds run on this
//!   same thread (`compositor_build::builds_on_the_drawing_thread`, `camera_raw_gpu::start`),
//!   so they cannot overlap these calls; a thread does not race itself.
//! - The Camera Raw develop worker: takes the gate in [`CameraRawDevelop::develop`]; the tone
//!   and filters stages run inside that develop, so they take it too.
//! - An export/conversion job thread: the automation renderer's device is its own headless
//!   context, and everything it does here is gated at the entry points below —
//!   [`Compositor::render`], the readback functions,
//!   `forget_doc`/`reset_cache`, and the compositor's own
//!   drop (its last field takes the gate while the texture fields above it drop).
//! - The headless context's init thread (`NativeContext::request`): gated around device
//!   creation once the backend is known; no compositor exists on that device yet.
//! - Background pipeline-build threads (`gpu-compositor-build`, `camera-raw-pipeline`, and
//!   the rayon pool in `Pipelines::build_all`): never spawned on an exclusive backend (see
//!   the drawing thread above), and each pipeline build takes the gate regardless.
//!
//! The remaining workers never touch a device: the canvas redraw, viewport-page, filter
//! preview, Camera Raw detail preview and live-stroke workers compose or paint on the CPU and
//! their results are uploaded on the drawing thread. wgpu's device-lost callback runs on a
//! wgpu thread but only records flags (`health`); it calls nothing back into wgpu.
//!
//! [`CameraRawDevelop::develop`]: crate::CameraRawDevelop::develop
//! [`Compositor::render`]: crate::Compositor::render

use std::sync::{Mutex, MutexGuard};

/// The device's calls, one at a time, where they must not overlap.
static CALLS: Mutex<()> = Mutex::new(());

thread_local! {
    /// How many gates this thread holds. The gate is reentrant per thread: a gated entry point
    /// calling another gated entry point (a render that builds the pipelines it draws with)
    /// takes it once, and the calls stay serialized against other threads throughout.
    static DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// The one guard this thread holds, while [`DEPTH`] is above zero.
    static GUARD: std::cell::RefCell<Option<MutexGuard<'static, ()>>> = const { std::cell::RefCell::new(None) };
}

/// The device's calls, held for as long as the guard lives.
pub struct DeviceCalls;

impl Drop for DeviceCalls {
    fn drop(&mut self) {
        // `try_with`: a guard dropped while its thread's locals are already gone (a compositor
        // held by a thread-local is the only way here) must not panic on the way out.
        let _ = DEPTH.try_with(|depth| {
            let n = depth.get().saturating_sub(1);
            depth.set(n);
            if n == 0 {
                let _ = GUARD.try_with(|guard| *guard.borrow_mut() = None);
            }
        });
    }
}

/// Takes the device's calls, waiting for the ones already in flight.
///
/// Only the backends that need them take them ([`device_access_is_exclusive`]); elsewhere the
/// guard is absent and the calls run as they come. Exported for callers outside this crate
/// that drive a device from a thread of their own; the entry points named in the module doc
/// already take it, so they need no wrap of their own.
pub fn device_calls(backend: wgpu::Backend) -> Option<DeviceCalls> {
    if !crate::device_access_is_exclusive(backend) {
        return None;
    }
    let nested = DEPTH.with(|depth| {
        if depth.get() > 0 {
            depth.set(depth.get() + 1);
            true
        } else {
            depth.set(1);
            false
        }
    });
    if !nested {
        let guard = CALLS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        GUARD.with(|stored| *stored.borrow_mut() = Some(guard));
    }
    Some(DeviceCalls)
}

#[cfg(test)]
mod tests {
    use super::device_calls;
    use wgpu::Backend;

    /// A gated entry point nesting another (a render building its pipelines) must not deadlock
    /// against itself, and the outer hold must still exclude other threads until it drops.
    #[test]
    fn the_gate_is_reentrant_and_excludes_other_threads() {
        let outer = device_calls(Backend::Gl).expect("GL is exclusive");
        let inner = device_calls(Backend::Gl).expect("nested take");
        drop(inner);

        let (tx, rx) = std::sync::mpsc::channel();
        let other = std::thread::spawn(move || {
            let _gate = device_calls(Backend::Gl).expect("GL is exclusive");
            let _ = tx.send(());
        });
        assert!(rx.recv_timeout(std::time::Duration::from_millis(200)).is_err(), "the other thread waits for the outer gate");
        drop(outer);
        rx.recv_timeout(std::time::Duration::from_secs(10)).expect("the other thread takes the gate once released");
        other.join().expect("the other thread finished");
    }

    #[test]
    fn backends_without_the_lock_take_no_gate() {
        assert!(device_calls(Backend::Dx12).is_none());
        assert!(device_calls(Backend::Vulkan).is_none());
    }
}
