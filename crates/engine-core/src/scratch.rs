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
                        } else {
                            // Between measurements the budget follows the heap's live count.
                            photocraft_raster::memory::refresh_fast();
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

        fn auto_percent_for(mb: u32, percent: Option<u8>) -> Option<u8> {
            use crate::prefs::Preferences;
            let mut prefs = Preferences::default();
            prefs.performance.memory_usage_mb = mb;
            prefs.performance.memory_usage_percent = percent;
            super::super::Settings::of(&prefs).percent
        }

        #[test]
        fn default_memory_usage_is_auto() {
            use crate::prefs::{DEFAULT_MEMORY_USAGE_MB, Preferences};
            let auto = Some(super::super::AUTO_PERCENT);
            assert_eq!(super::super::Settings::of(&Preferences::default()).percent, auto);
            assert_eq!(auto_percent_for(DEFAULT_MEMORY_USAGE_MB, None), auto, "an old file without a percentage");
        }

        #[test]
        fn a_chosen_memory_usage_stays_a_cap() {
            use crate::prefs::{DEFAULT_MEMORY_USAGE_MB, DEFAULT_MEMORY_USAGE_PERCENT};
            assert_eq!(auto_percent_for(DEFAULT_MEMORY_USAGE_MB, Some(60)), Some(60));
            assert_eq!(auto_percent_for(2048, Some(DEFAULT_MEMORY_USAGE_PERCENT)), Some(DEFAULT_MEMORY_USAGE_PERCENT));
            assert_eq!(auto_percent_for(2048, None), None);
        }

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

            // On a disk-backed folder (a folder in memory is skipped as a scratch disk), which may
            // not have been made yet (`$XDG_CACHE_HOME/photocraft/scratch` on first use).
            let root = super::super::system_temp_dir();
            std::fs::create_dir_all(&root).unwrap();
            let primary_dir = tempfile::tempdir_in(&root).unwrap();
            let temporary_dir = tempfile::tempdir_in(&root).unwrap();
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

/// The ceiling Auto Memory Usage asks for: the most `memory::budgets` takes, so what the system
/// has free (with its own safety margin) is the limit.
const AUTO_PERCENT: u8 = 95;

/// What [`configure`] reads from the preferences. An edit that leaves it the same leaves the
/// scratch disk and the memory budgets as they are ([`crate::Session::apply_prefs`]): configuring
/// them again re-measures memory, probes the scratch folder and restarts a paused disk's backoff,
/// which takes milliseconds, and preference edits come once per frame while a remembered window
/// is dragged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Settings {
    percent: Option<u8>,
    absolute_mb: u32,
    /// The folders that can hold the scratch file, in the order to try them ([`disk_choice`]).
    #[cfg(not(target_arch = "wasm32"))]
    dirs: Vec<std::path::PathBuf>,
    #[cfg(not(target_arch = "wasm32"))]
    size_limit_mb: u32,
    /// The tile budget's override (`PHOTOCRAFT_TILE_BUDGET_MB`), when set.
    #[cfg(not(target_arch = "wasm32"))]
    tile_override: Option<usize>,
}

impl Settings {
    pub(crate) fn of(prefs: &Preferences) -> Self {
        // Memory Usage left at its default means Auto: only the hardware bounds the process (the
        // RAM the system has free, less a safety margin for everything else; see `memory::budgets`),
        // not a fixed 8 GB on a machine with 32 or 128. A percentage or size the user chose is a cap
        // below that.
        // A default install stores the default percentage (`Performance::default`), and an old
        // file without one loads as None: both are the default.
        let auto = matches!(prefs.performance.memory_usage_percent, None | Some(crate::prefs::DEFAULT_MEMORY_USAGE_PERCENT))
            && prefs.performance.memory_usage_mb == crate::prefs::DEFAULT_MEMORY_USAGE_MB;
        Settings {
            percent: if auto { Some(AUTO_PERCENT) } else { prefs.performance.memory_usage_percent },
            // The web build's cap applies here too (effective_memory_usage_mb).
            absolute_mb: prefs.performance.effective_memory_usage_mb(),
            #[cfg(not(target_arch = "wasm32"))]
            dirs: disk_choice::candidates(&prefs.scratch_disks.disks),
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
        effective.dirs = vec![directory.clone()];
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
        // The first usable folder that takes the scratch file wins. When none does, the first
        // listed keeps the paused state and its reason, so the scratch worker's retry goes back to
        // the preferred drive once it is there (with nothing enabled, spilling stays off).
        if settings.dirs.iter().any(|dir| disk_choice::usable(dir) && photocraft_raster::spill::configure(Some(dir), tiles).is_ok()) {
            Ok(())
        } else {
            photocraft_raster::spill::configure(settings.dirs.first().map(std::path::PathBuf::as_path), tiles)
        }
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
        settings.dirs = vec![directory.to_path_buf()];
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
        config.cli_directory = settings.dirs.into_iter().next();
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

/// Which folders can hold the scratch file, in the order to try them.
#[cfg(not(target_arch = "wasm32"))]
mod disk_choice {
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use crate::prefs::ScratchDisk;

    /// How long [`usable`] waits for a folder's checks (a network mount that doesn't answer).
    const PROBE_WAIT: Duration = Duration::from_secs(2);

    /// The enabled scratch disks in the order listed, then the system's temporary folder
    /// ([`super::system_temp_dir`], disk-backed where it can be) as the last resort, unless the
    /// list has a `(system temp)` row of its own: then it is used where that row is, and not at
    /// all when that row is turned off. With no disk enabled, none: the scratch disk is off, as
    /// the user chose. Nothing is looked at on disk here;
    /// [`usable`] checks each folder when it is tried, in order.
    pub(super) fn candidates(disks: &[ScratchDisk]) -> Vec<PathBuf> {
        candidates_with(disks, super::system_temp_dir)
    }

    /// [`candidates`] with `temp` giving the system's temporary folder.
    pub(super) fn candidates_with(disks: &[ScratchDisk], temp: impl Fn() -> PathBuf) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = Vec::new();
        for disk in disks.iter().filter(|d| d.enabled && !d.path.trim().is_empty()) {
            let dir = match disk.path.trim() {
                "(system temp)" => temp(),
                path => PathBuf::from(path),
            };
            if !out.contains(&dir) {
                out.push(dir);
            }
        }
        let temp_listed = disks.iter().any(|d| d.path.trim() == "(system temp)");
        if !out.is_empty() && !temp_listed {
            let temp = temp();
            if !out.contains(&temp) {
                out.push(temp);
            }
        }
        out
    }

    /// Whether the scratch file can usefully go in `dir`: it exists or its parent does (a drive
    /// that isn't mounted, or that a Flatpak can't see, is skipped rather than created on the
    /// system disk), and it isn't kept in memory (on Linux, a `tmpfs` or `ramfs` mount, where a
    /// scratch file frees nothing). The checks run on a thread of their own and count as failed
    /// after [`PROBE_WAIT`], so a mount that doesn't answer can't hold up preferences.
    pub(super) fn usable(dir: &Path) -> bool {
        let dir = dir.to_path_buf();
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new().name("scratch-disk-probe".into()).spawn(move || {
            #[cfg(target_os = "linux")]
            let mountinfo = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
            #[cfg(not(target_os = "linux"))]
            let mountinfo = String::new();
            let _ = tx.send(usable_with(&dir, &mountinfo));
        });
        spawned.is_ok() && rx.recv_timeout(PROBE_WAIT).unwrap_or(false)
    }

    /// [`usable`] with the mount table `mountinfo` (`/proc/self/mountinfo`; empty elsewhere).
    pub(super) fn usable_with(dir: &Path, mountinfo: &str) -> bool {
        // A bare relative name's parent is the current folder.
        let parent = dir.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        (dir.is_dir() || parent.is_dir()) && !in_memory(mountinfo, dir, parent)
    }

    /// Whether `dir` (or, not made yet, `parent`) is on a memory-backed mount in `mountinfo`.
    fn in_memory(mountinfo: &str, dir: &Path, parent: &Path) -> bool {
        #[cfg(target_os = "linux")]
        {
            let real = std::fs::canonicalize(dir).or_else(|_| std::fs::canonicalize(parent)).unwrap_or_else(|_| dir.to_path_buf());
            photocraft_raster::memory::system::memory_backed_in(mountinfo, &real)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (mountinfo, dir, parent);
            false
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn disk(path: &str, enabled: bool) -> ScratchDisk {
            ScratchDisk { path: path.into(), enabled }
        }

        /// The enabled disks in order, `(system temp)` as the temporary folder where it is listed,
        /// each once, the temporary folder last as the fallback when it isn't listed; a disabled
        /// disk is left out.
        #[test]
        fn the_enabled_disks_come_in_order_then_the_temp_folder() {
            let temp = || PathBuf::from("/var/tmp");
            let disks = [disk("/mnt/a", true), disk("/mnt/b", false), disk("(system temp)", true), disk("/mnt/c", true), disk("/mnt/a", true)];
            assert_eq!(candidates_with(&disks, temp), [PathBuf::from("/mnt/a"), PathBuf::from("/var/tmp"), PathBuf::from("/mnt/c")]);
            assert_eq!(candidates_with(&[disk("/mnt/a", true)], temp), [PathBuf::from("/mnt/a"), PathBuf::from("/var/tmp")]);
        }

        /// A `(system temp)` row the user turned off stays off: the temporary folder isn't added
        /// after the other disks behind their back.
        #[test]
        fn a_temp_row_turned_off_is_not_used() {
            let temp = || PathBuf::from("/var/tmp");
            assert_eq!(candidates_with(&[disk("/mnt/a", true), disk("(system temp)", false)], temp), [PathBuf::from("/mnt/a")]);
        }

        /// With every disk off (or none listed), no folder at all: the scratch disk stays off,
        /// and the temporary folder isn't used behind the user's back.
        #[test]
        fn with_every_disk_off_there_is_no_scratch_folder() {
            let temp = || PathBuf::from("/var/tmp");
            assert!(candidates_with(&[disk("/mnt/a", false), disk("(system temp)", false)], temp).is_empty());
            assert!(candidates_with(&[], temp).is_empty());
        }

        /// A drive that isn't there is skipped; a folder still to be made counts when its parent
        /// exists, a bare relative name's parent being the current folder.
        #[test]
        fn a_missing_drive_is_skipped_and_a_folder_to_make_is_kept() {
            let base = tempfile::tempdir().unwrap();
            assert!(usable_with(base.path(), ""));
            assert!(usable_with(&base.path().join("scratch"), ""), "made when the scratch file opens");
            assert!(!usable_with(Path::new("/nonexistent-drive/_SCRATCH"), ""));
            assert!(usable_with(Path::new("pc-scratch-not-made-yet"), ""), "a bare relative name, made in the current folder");
        }

        /// On Linux a folder on a memory-backed mount is skipped (its mount point escaped as the
        /// kernel writes it); elsewhere there is no mount table and it is kept.
        #[test]
        fn a_folder_in_memory_is_skipped_on_linux() {
            let base = tempfile::tempdir().unwrap();
            let ram = base.path().join("ram dir");
            std::fs::create_dir_all(&ram).unwrap();
            let point = std::fs::canonicalize(&ram)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "\\134")
                .replace(' ', "\\040")
                .replace('\t', "\\011")
                .replace('\n', "\\012");
            let table = format!("22 1 0:21 / / rw - btrfs /dev/nvme0n1p3 rw\n35 22 0:32 / {point} rw - tmpfs tmpfs rw\n");
            assert_eq!(usable_with(&ram, &table), !cfg!(target_os = "linux"));
            assert!(usable_with(base.path(), &table), "its parent is on the disk");
        }
    }
}

/// The folder the `(system temp)` scratch disk names: the system's temporary folder, except on
/// Linux when that is kept in memory (a `tmpfs` /tmp), where spilling would free nothing. Then it
/// is `/var/tmp` when that is writable and on disk, else `$XDG_CACHE_HOME/photocraft/scratch`
/// when that is on disk; with neither, the system's temporary folder stays.
/// Worked out once per process; the Linux lookups that take longer than [`linux::LOOKUP_WAIT`]
/// (a stuck mount) leave the system's temporary folder as it is.
#[cfg(not(target_arch = "wasm32"))]
pub fn system_temp_dir() -> std::path::PathBuf {
    static DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let temp = std::env::temp_dir();
        #[cfg(target_os = "linux")]
        {
            let (send, answer) = std::sync::mpsc::channel();
            let probe = temp.clone();
            let spawned = std::thread::Builder::new().name("scratch-temp-lookup".into()).spawn(move || {
                let _ = send.send(linux::disk_backed_system_temp(&probe));
            });
            if spawned.is_ok()
                && let Ok(Some(dir)) = answer.recv_timeout(linux::LOOKUP_WAIT)
            {
                return dir;
            }
        }
        temp
    })
    .clone()
}

#[cfg(target_os = "linux")]
mod linux {
    use photocraft_raster::memory::system::memory_backed_in;
    use std::path::{Component, Path, PathBuf};
    use std::time::Duration;

    /// How long the folder lookups may take: the wait the scratch disk gives a slow folder.
    pub(super) const LOOKUP_WAIT: Duration = Duration::from_secs(2);

    /// [`disk_backed_temp`] on this system's mount table and folders. Without a working
    /// directory to place a relative `temp` in, the system's temporary folder stays.
    pub(super) fn disk_backed_system_temp(temp: &Path) -> Option<PathBuf> {
        let mountinfo = std::fs::read_to_string("/proc/self/mountinfo").ok()?;
        let cwd = std::env::current_dir().ok()?;
        let writable = |dir: &Path| tempfile::Builder::new().prefix(".photocraft-").tempfile_in(dir).is_ok();
        let cache_scratch = || cache_home().map(|cache| real(&cwd, &cache.join("photocraft").join("scratch")));
        disk_backed_temp(&real(&cwd, temp), || real(&cwd, Path::new("/var/tmp")), &mountinfo, writable, cache_scratch)
    }

    /// `path` resolved one component at a time the way creating it will resolve it: a relative
    /// one (a relative `TMPDIR`) from the working directory `cwd`, each existing folder made
    /// canonical, through any symlink, and each `..` stepping out of the folder resolved so far,
    /// which is a real folder once created. So a folder not created yet is placed on the mount
    /// that will hold it, even with a `..` after a folder that is missing.
    fn real(cwd: &Path, path: &Path) -> PathBuf {
        let mut resolved = PathBuf::new();
        for component in cwd.join(path).components() {
            match component {
                Component::CurDir => {}
                Component::ParentDir => {
                    resolved.pop();
                }
                _ => {
                    resolved.push(component);
                    if let Ok(canonical) = std::fs::canonicalize(&resolved) {
                        resolved = canonical;
                    }
                }
            }
        }
        resolved
    }

    /// The disk-backed folder to spill to instead of the memory-backed `temp`, or `None` when
    /// `temp` is on disk (or nothing better is known). `var_tmp` gives the canonical `/var/tmp`,
    /// since one symlinked into a `tmpfs` /tmp is memory-backed too, and `cache_scratch` the
    /// canonical scratch folder in the user's cache, which is skipped when memory-backed as well;
    /// they and `writable` are only asked once `temp` proves memory-backed.
    pub(super) fn disk_backed_temp(
        temp: &Path,
        var_tmp: impl FnOnce() -> PathBuf,
        mountinfo: &str,
        writable: impl FnOnce(&Path) -> bool,
        cache_scratch: impl FnOnce() -> Option<PathBuf>,
    ) -> Option<PathBuf> {
        if !memory_backed_in(mountinfo, temp) {
            return None;
        }
        let var_tmp = var_tmp();
        if !memory_backed_in(mountinfo, &var_tmp) && writable(&var_tmp) {
            return Some(var_tmp);
        }
        cache_scratch().filter(|scratch| !memory_backed_in(mountinfo, scratch))
    }

    /// `$XDG_CACHE_HOME`, else `~/.cache`; the XDG spec ignores a relative value.
    pub(super) fn cache_home() -> Option<PathBuf> {
        let absolute = |key: &str| std::env::var_os(key).map(PathBuf::from).filter(|path| path.is_absolute());
        absolute("XDG_CACHE_HOME").or_else(|| absolute("HOME").map(|home| home.join(".cache")))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// A mount table with `/` on ext4, plus each `(mount point, filesystem)` in order, the
        /// mount points escaped as the kernel writes them.
        fn table(mounts: &[(&str, &str)]) -> String {
            let mut text = String::from("22 1 8:2 / / rw,relatime shared:1 - ext4 /dev/sda2 rw\n");
            for (i, (point, fstype)) in mounts.iter().enumerate() {
                let point = point.replace('\\', "\\134").replace(' ', "\\040").replace('\t', "\\011").replace('\n', "\\012");
                text.push_str(&format!("{} 22 0:{} / {point} rw,nosuid,nodev shared:{} - {fstype} {fstype} rw\n", 30 + i, 40 + i, 10 + i));
            }
            text
        }

        fn resolve(mountinfo: &str, writable: bool) -> Option<PathBuf> {
            disk_backed_temp(
                Path::new("/tmp"),
                || PathBuf::from("/var/tmp"),
                mountinfo,
                |_| writable,
                || Some(PathBuf::from("/home/u/.cache/photocraft/scratch")),
            )
        }

        /// A disk-backed /tmp is kept without looking `/var/tmp` up, which could hang on a stuck mount.
        fn kept(mountinfo: &str) -> bool {
            fn looked_up<T>(what: &str) -> T {
                panic!("{what} looked up for a disk-backed /tmp")
            }
            disk_backed_temp(Path::new("/tmp"), || looked_up("/var/tmp"), mountinfo, |_| looked_up("writability"), || looked_up("the cache folder")).is_none()
        }

        #[test]
        fn a_tmpfs_tmp_moves_to_a_disk_backed_folder() {
            let cache = PathBuf::from("/home/u/.cache/photocraft/scratch");
            assert_eq!(resolve(&table(&[("/tmp", "tmpfs")]), true), Some(PathBuf::from("/var/tmp")), "tmpfs /tmp, disk-backed /var/tmp");
            assert_eq!(resolve(&table(&[("/tmp", "ramfs")]), true), Some(PathBuf::from("/var/tmp")), "ramfs counts as memory too");
            assert_eq!(resolve(&table(&[("/tmp", "tmpfs")]), false), Some(cache.clone()), "a /var/tmp that can't be written is skipped");
            assert_eq!(resolve(&table(&[("/tmp", "tmpfs"), ("/var/tmp", "tmpfs")]), true), Some(cache.clone()), "memory-backed /var/tmp");
            assert_eq!(
                disk_backed_temp(Path::new("/tmp"), || PathBuf::from("/tmp"), &table(&[("/tmp", "tmpfs")]), |_| true, || None),
                None,
                "a /var/tmp linked into /tmp and no cache folder: nothing better than /tmp"
            );
        }

        #[test]
        fn a_memory_backed_cache_is_not_a_fallback() {
            let all_in_memory = [("/tmp", "tmpfs"), ("/var/tmp", "tmpfs")];
            assert_eq!(resolve(&table(&[&all_in_memory[..], &[("/home", "tmpfs")]].concat()), true), None, "home kept in memory");
            assert_eq!(resolve(&table(&[&all_in_memory[..], &[("/home/u/.cache", "tmpfs")]].concat()), true), None, "cache kept in memory");
        }

        /// A scratch folder not created yet lands where its nearest existing folder really is.
        #[test]
        fn a_folder_not_created_yet_resolves_through_its_parent() {
            let root = tempfile::tempdir().unwrap();
            let real_root = std::fs::canonicalize(root.path()).unwrap();
            std::fs::create_dir(real_root.join("target")).unwrap();
            std::os::unix::fs::symlink(real_root.join("target"), real_root.join("link")).unwrap();
            assert_eq!(real(Path::new("/"), &real_root.join("link/photocraft/scratch")), real_root.join("target/photocraft/scratch"));
            assert_eq!(real(Path::new("/"), &real_root.join("link")), real_root.join("target"), "an existing folder");
        }

        /// A `..` after a folder not created yet steps back to where creating the path will go, so
        /// the mount check sees the folder that receives the scratch files, not the spelling.
        #[test]
        fn a_dot_dot_after_a_missing_folder_resolves_where_spilling_goes() {
            let root = tempfile::tempdir().unwrap();
            let real_root = std::fs::canonicalize(root.path()).unwrap();
            std::fs::create_dir_all(real_root.join("deep/target")).unwrap();
            std::os::unix::fs::symlink(real_root.join("deep/target"), real_root.join("link")).unwrap();
            assert_eq!(
                real(Path::new("/"), &real_root.join("missing/./../link/scratch")),
                real_root.join("deep/target/scratch"),
                "through the symlink after `..`"
            );
            assert_eq!(
                real(Path::new("/"), &real_root.join("link/../missing/scratch")),
                real_root.join("deep/missing/scratch"),
                "`..` leaves a symlink's target, not the link's folder"
            );
            assert_eq!(
                real(Path::new("/"), &real_root.join("missing/../target-scratch")),
                real_root.join("target-scratch"),
                "nothing left over of the missing folder"
            );

            // Stand-ins for the memory-backed temporary folders, so the mount holding `root` (often
            // `/tmp`) stays on disk and only the cache mount can make the cache memory-backed.
            let cache = real_root.join("deep/target");
            let mountinfo = table(&[("/memory/tmp", "tmpfs"), ("/memory/var-tmp", "tmpfs"), (cache.to_str().unwrap(), "tmpfs")]);
            let cache_scratch = || Some(real(Path::new("/"), &real_root.join("missing/../link/photocraft/scratch")));
            assert_eq!(
                disk_backed_temp(Path::new("/memory/tmp"), || PathBuf::from("/memory/var-tmp"), &mountinfo, |_| true, cache_scratch),
                None,
                "a cache spelt through a missing folder is still seen in memory"
            );
        }

        /// A relative `TMPDIR` names a folder from the working directory, so a leading `..` leaves
        /// it: the mount check sees the sibling folder that spilling uses, not one under `cwd`.
        #[test]
        fn a_relative_temp_resolves_from_the_working_directory() {
            let root = tempfile::tempdir().unwrap();
            let real_root = std::fs::canonicalize(root.path()).unwrap();
            let (work, scratch) = (real_root.join("work"), real_root.join("scratch"));
            std::fs::create_dir(&work).unwrap();
            std::fs::create_dir(&scratch).unwrap();
            assert_eq!(real(&work, Path::new("../scratch")), scratch, "the sibling of the working directory");
            assert_eq!(real(&work, Path::new("../missing/./scratch")), real_root.join("missing/scratch"), "a sibling not created yet");
            assert_eq!(real(&work, Path::new("/var/tmp")), real(Path::new("/"), Path::new("/var/tmp")), "an absolute path ignores it");

            let temp = real(&work, Path::new("../scratch"));
            let var_tmp = || PathBuf::from("/var/tmp");
            let sibling_in_memory = table(&[(scratch.to_str().unwrap(), "tmpfs")]);
            assert_eq!(disk_backed_temp(&temp, var_tmp, &sibling_in_memory, |_| true, || None), Some(var_tmp()), "the sibling's own mount counts");
            let work_in_memory = table(&[(work.to_str().unwrap(), "tmpfs")]);
            assert_eq!(disk_backed_temp(&temp, var_tmp, &work_in_memory, |_| true, || None), None, "the working directory's mount doesn't");
        }

        #[test]
        fn a_disk_backed_tmp_is_kept() {
            assert!(kept(&table(&[])), "/tmp on the root disk");
            assert!(kept(&table(&[("/tmp", "ext4")])), "/tmp on its own disk");
            assert!(kept(&table(&[("/tmp", "tmpfs"), ("/tmp", "xfs")])), "a later mount over a tmpfs /tmp covers it");
            assert!(kept(&table(&[("/tmpfs", "tmpfs"), ("/run", "tmpfs")])), "only the mount holding /tmp counts");
        }
    }
}
