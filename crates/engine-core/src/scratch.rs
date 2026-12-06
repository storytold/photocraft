//! Native tile storage configuration, kept out of the preference data model.

use std::sync::{Mutex, PoisonError};

use crate::prefs::Preferences;

/// A web session has no filesystem or memory-supervision thread.
#[cfg(target_arch = "wasm32")]
#[derive(Default)]
pub(crate) struct Runtime;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use native::Runtime;

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError, Weak};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    // Weak ownership: the process-wide cache cannot keep a session's worker alive.
    pub(crate) struct Runtime {
        _worker: Arc<Worker>,
    }

    impl Default for Runtime {
        fn default() -> Self {
            static SHARED: OnceLock<Mutex<Weak<Worker>>> = OnceLock::new();
            let mut shared = SHARED.get_or_init(Mutex::default).lock().unwrap_or_else(PoisonError::into_inner);
            let worker = shared.upgrade().unwrap_or_else(|| {
                let worker = Arc::new(Worker::start());
                *shared = Arc::downgrade(&worker);
                worker
            });
            Self { _worker: worker }
        }
    }

    struct Worker {
        stop: Arc<(Mutex<bool>, Condvar)>,
        thread: Option<JoinHandle<()>>,
    }

    impl Worker {
        fn start() -> Self {
            let stop = Arc::new((Mutex::new(false), Condvar::new()));
            let flag = stop.clone();
            let thread = std::thread::Builder::new()
                .name("pc-memory-residency".into())
                .spawn(move || {
                    let _maintenance = photocraft_raster::spill::background_maintenance();
                    let mut measured = Instant::now();
                    loop {
                        let (lock, wake) = &*flag;
                        let stopped = lock.lock().unwrap_or_else(PoisonError::into_inner);
                        let (stopped, _) = wake.wait_timeout_while(stopped, Duration::from_millis(100), |stop| !*stop).unwrap_or_else(PoisonError::into_inner);
                        if *stopped {
                            break;
                        }
                        drop(stopped);
                        if measured.elapsed() >= Duration::from_secs(2) {
                            photocraft_raster::memory::refresh();
                            measured = Instant::now();
                        }
                        photocraft_raster::spill::maintain_budget();
                    }
                })
                .ok();
            // If spawning fails, raster's synchronous fallback still enforces the budget.
            Self { stop, thread }
        }
    }

    impl Drop for Worker {
        fn drop(&mut self) {
            let (lock, wake) = &*self.stop;
            *lock.lock().unwrap_or_else(PoisonError::into_inner) = true;
            wake.notify_all();
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn workers_stop_join_and_can_restart() {
            for _ in 0..3 {
                let worker = Worker::start();
                assert!(worker.thread.is_some());
                let stop = worker.stop.clone();
                let began = Instant::now();
                drop(worker);
                assert!(*stop.0.lock().unwrap());
                assert!(began.elapsed() < Duration::from_secs(2));
            }
        }

        #[test]
        fn sessions_share_supervision_without_static_ownership() {
            let a = Runtime::default();
            let b = Runtime::default();
            assert!(Arc::ptr_eq(&a._worker, &b._worker));
            let weak = Arc::downgrade(&a._worker);
            drop((a, b));
            // Other engine tests can hold the shared runtime concurrently; a private worker
            // proves the same ownership contract without depending on their timing.
            let worker = Arc::new(Worker::start());
            let private = Arc::downgrade(&worker);
            drop(worker);
            assert!(private.upgrade().is_none());
            drop(weak);
        }

        #[test]
        fn preferences_use_fixed_scratch_capacity_in_an_isolated_process() {
            const CHILD: &str = "PHOTOCRAFT_SCRATCH_CAPACITY_TEST_CHILD";
            if std::env::var_os(CHILD).is_none() {
                let status = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "scratch::native::tests::preferences_use_fixed_scratch_capacity_in_an_isolated_process"])
                    .env(CHILD, "1")
                    .status()
                    .unwrap();
                assert!(status.success(), "isolated scratch test failed: {status}");
                return;
            }

            // If configure uses this query even once, it pauses for lack of room. This catches an
            // override that is missing or is installed after configuring the scratch directory.
            photocraft_raster::spill::set_volume_space_for_tests(|_| Some((0, 64 << 30)));
            super::super::configure(&super::super::Settings::of(&crate::prefs::Preferences::default()));
            assert!(!photocraft_raster::spill::paused());
            let room = (32_u64 << 30) - (64_u64 << 30) / 20;
            assert_eq!(photocraft_raster::spill::scratch_capacity(), Some(room - room / 64));
        }

        #[test]
        fn cli_scratch_keeps_its_directory_and_restores_the_previous_configuration() {
            const CHILD: &str = "PHOTOCRAFT_CLI_SCRATCH_TEST_CHILD";
            if std::env::var_os(CHILD).is_none() {
                let status = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "scratch::native::tests::cli_scratch_keeps_its_directory_and_restores_the_previous_configuration"])
                    .env(CHILD, "1")
                    .env_remove("PHOTOCRAFT_TILE_BUDGET_MB")
                    .status()
                    .unwrap();
                assert!(status.success(), "isolated scratch test failed: {status}");
                return;
            }

            use super::super::CliScratch;
            use photocraft_io::memory::{MemorySnapshot, resolve_budget_with_scratch};
            use photocraft_raster::spill;

            let root = tempfile::tempdir().unwrap();
            let folder = root.path().join("scratch");
            std::fs::create_dir(&folder).unwrap();
            let bad = root.path().join("ordinary-file");
            std::fs::write(&bad, b"the scratch directory must not replace this").unwrap();
            let gb = 1u64 << 30;
            let ram = MemorySnapshot { available_ram: Some(12 * gb), swap_free: None, commit_headroom: None };
            let budget = || resolve_budget_with_scratch(ram, None, 18 * gb).hard_limit;
            let ram_only = budget();
            assert!(spill::stats().dir.is_none());

            let scope = CliScratch::start(&folder).unwrap();
            assert_eq!(spill::stats().dir.as_deref(), Some(folder.as_path()));
            if cfg!(target_pointer_width = "64") {
                assert!(budget() > ram_only, "only real, usable scratch earns the tile credit");
            }
            assert!(CliScratch::start(&bad).is_err(), "another local startup cannot replace the scope");
            let mut session = crate::Session::new();
            session.edit_prefs(|p| p.scratch_disks.disks.clear());
            assert_eq!(spill::stats().dir.as_deref(), Some(folder.as_path()));
            drop(session);
            drop(scope);
            assert!(spill::stats().dir.is_none());
            assert_eq!(budget(), ram_only);

            assert!(CliScratch::start(&bad).is_err(), "a file cannot be used for scratch");
            assert!(spill::stats().dir.is_none(), "a failed startup restores the configuration");
            assert_eq!(budget(), ram_only);
            assert_eq!(std::fs::read(&bad).unwrap(), b"the scratch directory must not replace this");
        }

        /// A preference edit that changes neither Memory Usage nor the scratch disks configures
        /// neither again: a dragged dialog remembers its place through a preference edit every
        /// frame, and configuring took milliseconds each time.
        #[test]
        fn unrelated_preference_edits_leave_the_scratch_disk_alone() {
            const CHILD: &str = "PHOTOCRAFT_SCRATCH_UNRELATED_EDIT_TEST_CHILD";
            if std::env::var_os(CHILD).is_none() {
                let status = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "scratch::native::tests::unrelated_preference_edits_leave_the_scratch_disk_alone"])
                    .env(CHILD, "1")
                    .status()
                    .unwrap();
                assert!(status.success(), "isolated scratch test failed: {status}");
                return;
            }

            let mut session = crate::Session::new();
            // As at startup (`prefs_ui::startup`).
            session.apply_prefs();
            let configured = photocraft_raster::memory::configuration_generation;
            let before = configured();
            session.edit_prefs(|p| {
                p.sections.insert("photocraft.test.window".into(), serde_json::json!({"x": 1}));
            });
            assert_eq!(configured(), before, "a section edit configured the scratch disk again");
            session.edit_prefs(|p| p.performance.memory_usage_percent = Some(p.performance.memory_usage_percent.unwrap_or(70) - 10));
            assert!(configured() > before, "a Memory Usage edit must reach the memory budgets");
        }

        #[test]
        fn preferences_restore_shared_scratch_after_another_session_reconfigures_it() {
            const CHILD: &str = "PHOTOCRAFT_SCRATCH_SESSION_HANDOFF_TEST_CHILD";
            if std::env::var_os(CHILD).is_none() {
                let status = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "scratch::native::tests::preferences_restore_shared_scratch_after_another_session_reconfigures_it"])
                    .env(CHILD, "1")
                    .status()
                    .unwrap();
                assert!(status.success(), "isolated scratch test failed: {status}");
                return;
            }

            let primary_dir = tempfile::tempdir().unwrap();
            let temporary_dir = tempfile::tempdir().unwrap();
            let set = |session: &mut crate::Session, mb, dir: &std::path::Path| {
                session.edit_prefs(|p| {
                    p.performance.memory_usage_mb = mb;
                    p.performance.memory_usage_percent = None;
                    p.scratch_disks.disks = vec![crate::prefs::ScratchDisk { path: dir.to_string_lossy().into_owned(), enabled: true }];
                });
            };
            let actual = || (photocraft_raster::memory::stats().1.process_ceiling_bytes >> 20, photocraft_raster::spill::stats().dir);
            let configured = photocraft_raster::memory::configuration_generation;
            let mut primary = crate::Session::new();
            let mut temporary = crate::Session::new();
            let primary_settings = (2048, Some(primary_dir.path().to_path_buf()));
            let temporary_settings = (1024, Some(temporary_dir.path().to_path_buf()));

            set(&mut primary, 2048, primary_dir.path());
            assert_eq!(actual(), primary_settings);
            let first = configured();
            set(&mut temporary, 2048, primary_dir.path());
            assert_eq!(configured(), first, "a different session with the same settings does not configure again");

            set(&mut temporary, 1024, temporary_dir.path());
            assert_eq!(actual(), temporary_settings);
            let replaced = configured();
            primary.edit_prefs(|p| {
                p.sections.insert("photocraft.test.window".into(), serde_json::json!({"x": 1}));
            });
            assert_eq!(actual(), primary_settings, "the next main-session edit reapplies both process-wide settings");
            assert_eq!(configured(), replaced + 1);
            primary.apply_prefs();
            assert_eq!(configured(), replaced + 1, "steady-state preference applications stay cheap");
            primary.edit_prefs(|p| p.scratch_disks.disks.clear());
        }
    }
}

/// What [`configure`] reads from the preferences. An edit that leaves it the same leaves the
/// scratch disk and the memory budgets as they are ([`crate::Session::apply_prefs`]): configuring
/// them again re-measures memory, probes the scratch folder and restarts a paused disk's backoff,
/// which takes milliseconds, and preference edits come once per frame while a remembered window
/// is dragged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Settings {
    percent: Option<u8>,
    absolute_mb: u32,
    /// The first enabled scratch disk.
    #[cfg(not(target_arch = "wasm32"))]
    dir: Option<std::path::PathBuf>,
    #[cfg(not(target_arch = "wasm32"))]
    size_limit_mb: u32,
    /// The tile budget's override (`PHOTOCRAFT_TILE_BUDGET_MB`), when set.
    #[cfg(not(target_arch = "wasm32"))]
    tile_override: Option<usize>,
}

impl Settings {
    pub(crate) fn of(prefs: &Preferences) -> Self {
        Settings {
            percent: prefs.performance.memory_usage_percent,
            // The web build's cap applies here too (effective_memory_usage_mb).
            absolute_mb: prefs.performance.effective_memory_usage_mb(),
            #[cfg(not(target_arch = "wasm32"))]
            dir: prefs
                .scratch_disks
                .disks
                .iter()
                .find(|d| d.enabled && !d.path.trim().is_empty())
                .map(|d| if d.path.trim() == "(system temp)" { std::env::temp_dir() } else { std::path::PathBuf::from(d.path.trim()) }),
            #[cfg(not(target_arch = "wasm32"))]
            size_limit_mb: prefs.scratch_disks.size_limit_mb,
            #[cfg(not(target_arch = "wasm32"))]
            tile_override: std::env::var_os("PHOTOCRAFT_TILE_BUDGET_MB").is_some().then(|| prefs.performance.tile_budget_bytes()),
        }
    }
}

struct Configuration {
    applied: Option<Settings>,
    #[cfg(not(target_arch = "wasm32"))]
    cli_directory: Option<std::path::PathBuf>,
}

static CONFIGURED: Mutex<Configuration> = Mutex::new(Configuration {
    applied: None,
    #[cfg(not(target_arch = "wasm32"))]
    cli_directory: None,
});

/// Changes process-wide memory and scratch settings together. A local CLI invocation may hold
/// an explicit scratch directory while its sessions change other preferences.
pub(crate) fn configure(settings: &Settings) {
    let mut config = CONFIGURED.lock().unwrap_or_else(PoisonError::into_inner);
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(directory) = &config.cli_directory {
        let mut effective = settings.clone();
        effective.dir = Some(directory.clone());
        let _ = apply(&mut config.applied, &effective);
        return;
    }
    let _ = apply(&mut config.applied, settings);
}

fn apply(applied: &mut Option<Settings>, settings: &Settings) -> Result<(), String> {
    if applied.as_ref() == Some(settings) {
        return Ok(());
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    photocraft_raster::spill::use_test_volume_space();
    let budget = photocraft_raster::memory::configure(photocraft_raster::memory::Policy {
        percent: settings.percent,
        absolute_bytes: u64::from(settings.absolute_mb).saturating_mul(1 << 20),
    });
    #[cfg(not(target_arch = "wasm32"))]
    let result = {
        // A failed or full drive pauses spilling without dropping resident pixels. Ordinary
        // preference updates retain the request and let the scratch worker retry it.
        let tiles = settings.tile_override.unwrap_or_else(|| usize::try_from(budget.tile_bytes).unwrap_or(usize::MAX));
        let limit = settings.size_limit_mb;
        photocraft_raster::spill::set_size_cap((limit > 0).then(|| u64::from(limit).saturating_mul(1 << 20)));
        photocraft_raster::spill::configure(settings.dir.as_deref(), tiles)
    };
    #[cfg(target_arch = "wasm32")]
    let result = {
        let _ = budget;
        Ok(())
    };
    // Cache a paused request too, so an unrelated preference edit cannot restart its backoff.
    *applied = Some(settings.clone());
    result
}

/// Holds a local CLI's scratch directory until its documents and jobs have been dropped.
#[cfg(not(target_arch = "wasm32"))]
pub struct CliScratch {
    previous: Option<Settings>,
    _runtime: Runtime,
}

#[cfg(not(target_arch = "wasm32"))]
impl CliScratch {
    /// Configure real scratch storage before opening files or accepting requests. The path comes
    /// from the local invocation, never from a remote command or document.
    pub fn start(directory: &std::path::Path) -> Result<Self, String> {
        if directory.as_os_str().is_empty() {
            return Err("scratch directory is empty".into());
        }
        let mut config = CONFIGURED.lock().unwrap_or_else(PoisonError::into_inner);
        if config.cli_directory.is_some() {
            return Err("a local CLI invocation already owns scratch storage".into());
        }
        let previous = config.applied.clone();
        let mut settings = previous.clone().unwrap_or_else(|| Settings::of(&Preferences::default()));
        settings.dir = Some(directory.to_path_buf());
        let result = apply(&mut config.applied, &settings).and_then(|()| {
            if photocraft_raster::spill::paused() {
                Err(photocraft_raster::spill::last_error().unwrap_or_else(|| "scratch storage is paused".into()))
            } else if !photocraft_raster::spill::enabled() {
                let reason = if settings.tile_override == Some(0) {
                    "PHOTOCRAFT_TILE_BUDGET_MB=0 disables scratch storage"
                } else {
                    "scratch storage did not become active"
                };
                Err(reason.into())
            } else {
                Ok(())
            }
        });
        if let Err(error) = result {
            restore(&mut config.applied, previous);
            return Err(error);
        }
        config.cli_directory = settings.dir;
        Ok(Self { previous, _runtime: Runtime::default() })
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for CliScratch {
    fn drop(&mut self) {
        let mut config = CONFIGURED.lock().unwrap_or_else(PoisonError::into_inner);
        config.cli_directory = None;
        restore(&mut config.applied, self.previous.take());
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn restore(applied: &mut Option<Settings>, previous: Option<Settings>) {
    if let Some(settings) = previous {
        let _ = apply(applied, &settings);
    } else {
        let _ = photocraft_raster::spill::configure(None, 0);
        photocraft_raster::spill::set_size_cap(None);
        photocraft_raster::memory::configure(photocraft_raster::memory::Policy::default());
        *applied = None;
    }
}
