//! The crate's integration tests, linked into one test binary.

/// Concurrent wgpu instances in one process segfault on some drivers (RADV), so every test that
/// creates a device takes this lock and holds it until the device is dropped.
static GPU_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The wgpu instance every test uses (`WGPU_BACKEND` picks its backends), kept for the whole
/// run: the last instance going away tears the Vulkan loader down, and an instance made while
/// that happens can crash in libvulkan.
pub(crate) fn instance() -> wgpu::Instance {
    static KEPT: std::sync::OnceLock<wgpu::Instance> = std::sync::OnceLock::new();
    KEPT.get_or_init(|| {
        INSTANCES_MADE.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env())
    })
    .clone()
}

/// The adapter the parity and Camera Raw tests ask for: the default one, or with
/// `PHOTOCRAFT_TEST_FALLBACK_ADAPTER=1` the software one (WARP), as on the Windows CI runners.
pub(crate) fn adapter_options() -> wgpu::RequestAdapterOptions<'static, 'static> {
    wgpu::RequestAdapterOptions { force_fallback_adapter: std::env::var_os("PHOTOCRAFT_TEST_FALLBACK_ADAPTER").is_some(), ..Default::default() }
}

/// How many instances [`instance`] has made: one for the whole run.
static INSTANCES_MADE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// [`instance`] makes its instance once, however many tests and threads ask for it: a fresh one
/// per test could crash in libvulkan while another goes away. It holds [`GPU_LOCK`] for its whole
/// run, so it can't be the one to make the shared instance while another test drops a device; its
/// threads still call [`instance`] at the same time.
#[test]
fn the_instance_is_made_once() {
    let _lock = GPU_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let threads: Vec<_> = (0..4).map(|_| std::thread::spawn(|| drop(instance()))).collect();
    // Every thread is joined before any check, so a failed one can't leave the others running past the lock.
    let joined: Vec<bool> = threads.into_iter().map(|t| t.join().is_ok()).collect();
    assert!(joined.iter().all(|ok| *ok), "every thread got the instance: {joined:?}");
    drop(instance());
    assert_eq!(INSTANCES_MADE.load(std::sync::atomic::Ordering::SeqCst), 1);
}

mod advanced_blending;
mod bounded_readback;
mod camera_raw;
mod device_loss;
mod gles_shaders;
mod init_timeout;
mod parity;
mod pipeline_errors;
mod pipelines;
mod stamp;
mod timing;
mod uniform_limits;
mod vector_mask;
