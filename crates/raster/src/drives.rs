//! The computer's local fixed drives, which Preferences › Scratch Disks lists.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The folder PhotoCraft keeps its scratch file in on a drive picked as a scratch disk.
pub const SCRATCH_FOLDER: &str = "PhotoCraft Scratch";

/// How long [`survey`] waits for the system's list of drives, and then again for the drives themselves.
const WAIT: Duration = Duration::from_secs(1);

/// A local fixed drive with room on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drive {
    /// `C:\` on Windows, the mount point elsewhere.
    pub root: PathBuf,
    /// Bytes the user can still write.
    pub free: u64,
    /// The drive the system started from.
    pub startup: bool,
    /// Its scratch file belongs in the system's temporary folder, not in [`SCRATCH_FOLDER`]: the startup drive's, when
    /// that folder is on it or the user can't write to the drive's root.
    pub uses_temp: bool,
}

/// What [`survey`] found.
#[derive(Clone, Debug, Default)]
pub struct Survey {
    /// The local fixed drives the user can write to, in the system's order. Drives without free space (an optical
    /// drive) are left out.
    pub drives: Vec<Drive>,
    /// The asked paths that name a whole drive, or [`SCRATCH_FOLDER`] on one, that is not there or can never hold a
    /// scratch file (an optical drive). On Unix a drive that isn't there is known by a mount point that is gone from
    /// where the system mounts drives. Any other folder is left out: only the user knows what it is.
    pub missing: Vec<PathBuf>,
}

/// Lists the drives and finds which of the `stored` paths are on missing ones; `temp` is the system's temporary folder.
/// Each drive and path is asked on a thread of its own, since a sleeping or dead one can take long to answer: it is
/// left out, and only it.
pub fn survey(temp: &Path, stored: &[PathBuf]) -> Survey {
    let until = Instant::now() + WAIT;
    let folder = temp.to_path_buf();
    let on_startup = Question::ask("temp", temp, move || system::same_volume(&system::startup(), &folder));
    let others = Question::ask("mounts", Path::new(""), system::others);
    // The roots the stored disks are on, checked while the system lists its drives.
    let roots: Vec<Option<PathBuf>> = stored.iter().map(|path| whole_drive(path).map(Path::to_path_buf)).collect();
    let mut asked: Vec<PathBuf> = roots.iter().flatten().cloned().collect();
    asked.sort();
    asked.dedup();
    let gone = ask_each("missing", &asked, system::is_missing);

    let startup = system::startup();
    // Unknown counts as on the startup drive, where the temporary folder is unless someone moved it.
    let on_startup = on_startup.and_then(|question| question.answer(until)).unwrap_or(true);
    let mut candidates = others.and_then(|question| question.answer(until)).unwrap_or_default();
    candidates.push(startup.clone());
    candidates.sort();
    candidates.dedup();

    let until = Instant::now() + WAIT;
    let probes = ask_each("drive", &candidates, move |root| {
        let startup = *root == system::startup();
        let takes_folder = system::takes_scratch(root);
        // The startup drive takes a scratch file in the temporary folder either way.
        let (free, _) = crate::spill::free_space(root).filter(|(free, _)| *free > 0 && (startup || takes_folder))?;
        Some(Drive { root: root.to_path_buf(), free, startup, uses_temp: startup && (on_startup || !takes_folder) })
    });
    let drives = probes.into_iter().filter_map(|probe| probe?.answer(until)?).collect();
    let gone: Vec<bool> = gone.into_iter().map(|probe| probe.and_then(|probe| probe.answer(until)).unwrap_or(false)).collect();
    let is_gone = |root: &PathBuf| asked.binary_search(root).ok().and_then(|at| gone.get(at)).copied().unwrap_or(false);
    let missing = stored.iter().zip(&roots).filter(|(_, root)| root.as_ref().is_some_and(is_gone)).map(|(path, _)| path.clone()).collect();
    Survey { drives, missing }
}

/// The drive `path` names as a whole or through [`SCRATCH_FOLDER`] on it.
fn whole_drive(path: &Path) -> Option<&Path> {
    match path.parent() {
        Some(parent) if path.file_name().is_some_and(|name| name == SCRATCH_FOLDER) => Some(parent),
        None if path.has_root() => Some(path),
        _ => None,
    }
}

type Key = (&'static str, PathBuf);

/// The threads of questions that ran out of time. A question is not asked again while its thread hangs, so opening
/// Preferences over and over with a dead drive keeps one thread, not one per opening.
static STALLED: Mutex<BTreeMap<Key, JoinHandle<()>>> = Mutex::new(BTreeMap::new());

/// Something asked on a thread of its own.
struct Question<T> {
    key: Key,
    answer: mpsc::Receiver<T>,
    thread: JoinHandle<()>,
}

impl<T: Send + 'static> Question<T> {
    /// Asks `question` about `path`; `None` while the thread that last asked `about` it still hangs.
    fn ask(about: &'static str, path: &Path, question: impl FnOnce() -> T + Send + 'static) -> Option<Self> {
        let key = (about, path.to_path_buf());
        {
            let mut stalled = STALLED.lock().unwrap_or_else(PoisonError::into_inner);
            stalled.retain(|_, thread| !thread.is_finished());
            if stalled.contains_key(&key) {
                return None;
            }
        }
        let (send, answer) = mpsc::channel();
        let ask = move || {
            // The asker may have stopped waiting.
            let _ = send.send(question());
        };
        let thread = std::thread::Builder::new().name("pc-drives".into()).spawn(ask).ok()?;
        Some(Question { key, answer, thread })
    }

    /// The answer, if it comes before `until`. One that is there already counts even past it.
    fn answer(self, until: Instant) -> Option<T> {
        match self.answer.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(answer) => Some(answer),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                STALLED.lock().unwrap_or_else(PoisonError::into_inner).insert(self.key, self.thread);
                None
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => None,
        }
    }
}

/// Asks `question` about each path at the same time.
fn ask_each<T: Send + 'static>(about: &'static str, paths: &[PathBuf], question: impl Fn(&Path) -> T + Clone + Send + 'static) -> Vec<Option<Question<T>>> {
    let ask = |path: &PathBuf| {
        let (question, asked) = (question.clone(), path.clone());
        Question::ask(about, path, move || question(&asked))
    };
    paths.iter().map(ask).collect()
}

#[cfg(windows)]
mod system {
    use std::path::{Component, Path, PathBuf, Prefix};
    use winsafe::co::DRIVE;

    pub(super) fn startup() -> PathBuf {
        let drive = std::env::var_os("SystemDrive").and_then(|drive| letter(Path::new(&drive))).unwrap_or('C');
        PathBuf::from(format!("{drive}:\\"))
    }

    /// The fixed drives; the startup one may be among them.
    pub(super) fn others() -> Vec<PathBuf> {
        let roots = winsafe::GetLogicalDriveStrings().unwrap_or_default();
        roots.into_iter().filter(|root| winsafe::GetDriveType(Some(root)) == DRIVE::FIXED).map(PathBuf::from).collect()
    }

    pub(super) fn same_volume(root: &Path, folder: &Path) -> bool {
        letter(root) == letter(folder)
    }

    /// Every user may make folders on a fixed drive, unless an administrator took that away.
    pub(super) fn takes_scratch(_root: &Path) -> bool {
        true
    }

    /// Asks the drive table only, never the drive itself, so an unreachable network drive answers at once.
    pub(super) fn is_missing(root: &Path) -> bool {
        // Only a bare drive (`D:\`): a folder's parent folder is not one, nor is a network share.
        root.parent().is_none()
            && letter(root).is_some_and(|drive| matches!(winsafe::GetDriveType(Some(&format!("{drive}:\\"))), DRIVE::NO_ROOT_DIR | DRIVE::CDROM))
    }

    fn letter(path: &Path) -> Option<char> {
        match path.components().next()? {
            Component::Prefix(prefix) => match prefix.kind() {
                Prefix::Disk(letter) => Some(char::from(letter).to_ascii_uppercase()),
                _ => None,
            },
            _ => None,
        }
    }
}

#[cfg(unix)]
mod system {
    use std::io::ErrorKind;
    use std::os::unix::fs::MetadataExt as _;
    use std::path::{Path, PathBuf};

    pub(super) fn startup() -> PathBuf {
        PathBuf::from("/")
    }

    /// The mount points of the other fixed drives; the startup one may be among them.
    pub(super) fn others() -> Vec<PathBuf> {
        other_mounts()
    }

    /// Where drives are mounted; a folder anywhere else that is gone needn't have been one.
    const MOUNT_FOLDERS: [&str; 4] = ["/mnt", "/media", "/run/media", "/Volumes"];

    /// Only a mount point that is certainly not there is missing: one the system can't answer for stays.
    pub(super) fn is_missing(root: &Path) -> bool {
        if !MOUNT_FOLDERS.iter().any(|folder| root != Path::new(folder) && root.starts_with(folder)) {
            return false;
        }
        match std::fs::metadata(root) {
            Ok(found) => !found.is_dir(),
            Err(error) => matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory),
        }
    }

    /// Whether `folder` is on the filesystem mounted at `root`. Its path can't say: everything is below `/`.
    pub(super) fn same_volume(root: &Path, folder: &Path) -> bool {
        match (std::fs::metadata(root), std::fs::metadata(folder)) {
            (Ok(root), Ok(folder)) => root.dev() == folder.dev(),
            _ => true,
        }
    }

    /// The user may write PhotoCraft's folder on `mount`, or create it there.
    pub(super) fn takes_scratch(mount: &Path) -> bool {
        let folder = mount.join(super::SCRATCH_FOLDER);
        let target = if folder.is_dir() { folder.as_path() } else { mount };
        rustix::fs::access(target, rustix::fs::Access::WRITE_OK | rustix::fs::Access::EXEC_OK).is_ok()
    }

    #[cfg(target_os = "macos")]
    fn other_mounts() -> Vec<PathBuf> {
        // sysinfo leaves out network volumes and the ones the Finder hides. Removable are the ones it calls ejectable or
        // external.
        sysinfo::Disks::new_with_refreshed_list_specifics(sysinfo::DiskRefreshKind::nothing())
            .map(|disks| disks.iter().filter(|disk| !disk.is_read_only() && !disk.is_removable()).map(|disk| disk.mount_point().to_path_buf()).collect())
            .unwrap_or_default()
    }

    #[cfg(target_os = "linux")]
    fn other_mounts() -> Vec<PathBuf> {
        let table = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
        block_mounts(&table).into_iter().filter(|(_, device)| !removable(device)).map(|(mount, _)| mount).collect()
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    fn other_mounts() -> Vec<PathBuf> {
        Vec::new()
    }

    /// The mount point and device of each disk volume in `mountinfo`: a whole filesystem on a block device. Bind mounts
    /// of a folder, disk images, optical discs, network and memory mounts are left out, and a device mounted twice
    /// counts once.
    #[cfg(target_os = "linux")]
    fn block_mounts(mountinfo: &str) -> Vec<(PathBuf, PathBuf)> {
        let mut found: Vec<(PathBuf, PathBuf)> = Vec::new();
        for line in mountinfo.lines() {
            let Some((mount, filesystem)) = line.split_once(" - ") else { continue };
            let mut mount = mount.split(' ').skip(3);
            let mut filesystem = filesystem.split(' ');
            let (Some(root), Some(point), Some(kind), Some(device)) = (mount.next(), mount.next(), filesystem.next(), filesystem.next()) else {
                continue;
            };
            let disk = device.starts_with("/dev/") && !device.starts_with("/dev/loop");
            if root != "/" || !disk || matches!(kind, "iso9660" | "udf" | "squashfs") {
                continue;
            }
            let unescape = crate::memory::system::unescape_mount_path;
            let device = PathBuf::from(unescape(device));
            if !found.iter().any(|(_, known)| *known == device) {
                found.push((PathBuf::from(unescape(point)), device));
            }
        }
        found
    }

    /// Whether the kernel calls the disk holding the block device `device` removable (a USB stick, a memory card).
    #[cfg(target_os = "linux")]
    fn removable(device: &Path) -> bool {
        let Ok(device) = std::fs::canonicalize(device) else { return false };
        let Some(name) = device.file_name() else { return false };
        let Ok(block) = std::fs::canonicalize(Path::new("/sys/class/block").join(name)) else { return false };
        // A partition's folder lies in its disk's.
        [Some(block.as_path()), block.parent()].into_iter().flatten().any(|dir| std::fs::read_to_string(dir.join("removable")).is_ok_and(|on| on.trim() == "1"))
    }

    #[cfg(all(test, target_os = "linux"))]
    mod tests {
        use super::*;

        #[test]
        fn only_whole_disk_volumes_are_drives_and_each_once() {
            let table = "\
22 1 8:2 / / rw,relatime shared:1 - ext4 /dev/sda2 rw
23 22 0:5 / /dev rw shared:2 - devtmpfs udev rw
24 22 0:30 / /tmp rw shared:3 - tmpfs tmpfs rw
25 22 7:1 / /snap/core/1 ro shared:4 - squashfs /dev/loop1 ro
26 22 11:0 / /media/disc ro shared:5 - iso9660 /dev/sr0 ro
27 22 0:40 / /mnt/share rw shared:6 - nfs4 server:/export rw
28 22 8:17 / /mnt/big\\040disk rw shared:7 - ext4 /dev/sdb1 rw
29 22 8:17 / /mnt/again rw shared:7 - ext4 /dev/sdb1 rw
30 22 8:33 /home/u /home/u rw shared:8 - xfs /dev/sdc1 rw
a line that is no mount
";
            let mounts: Vec<PathBuf> = block_mounts(table).into_iter().map(|(mount, _)| mount).collect();
            assert_eq!(mounts, [PathBuf::from("/"), PathBuf::from("/mnt/big disk")]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn missing(stored: &[PathBuf]) -> Vec<PathBuf> {
        survey(&std::env::temp_dir(), stored).missing
    }

    #[test]
    fn the_startup_drive_is_listed_once_with_its_free_space() {
        let drives = survey(&std::env::temp_dir(), &[]).drives;
        assert_eq!(drives.iter().filter(|drive| drive.startup).count(), 1, "{drives:?}");
        assert!(drives.iter().all(|drive| drive.free > 0 && drive.root.is_dir()), "{drives:?}");
    }

    #[test]
    fn only_a_whole_drive_can_be_missing() {
        let temp = std::env::temp_dir();
        let mut stored = vec![temp.join("no such folder"), temp.clone()];
        for drive in survey(&temp, &[]).drives {
            stored.extend([drive.root.join(SCRATCH_FOLDER), drive.root]);
        }
        assert_eq!(missing(&stored), Vec::<PathBuf>::new());
    }

    #[test]
    fn a_drive_that_hangs_is_left_out_alone_and_not_asked_again_until_it_answers() {
        let (release, hang) = mpsc::channel::<()>();
        let hang = std::sync::Arc::new(Mutex::new(hang));
        let paths = ["hangs", "first", "second"].map(PathBuf::from);
        let ask = || {
            let hang = hang.clone();
            ask_each("test", &paths, move |path| {
                if path == Path::new("hangs") {
                    let _ = hang.lock().unwrap().recv();
                }
                path.to_path_buf()
            })
        };
        let until = Instant::now() + Duration::from_secs(2);
        let answers: Vec<_> = ask().into_iter().map(|question| question.unwrap().answer(until)).collect();
        assert_eq!(answers, [None, Some("first".into()), Some("second".into())]);
        assert_eq!(ask().iter().map(Option::is_some).collect::<Vec<_>>(), [false, true, true]);

        drop(release);
        while STALLED.lock().unwrap().iter().any(|((about, _), thread)| *about == "test" && !thread.is_finished()) {
            std::thread::yield_now();
        }
        assert!(ask().iter().all(Option::is_some));
    }

    /// `/dev/shm` is a filesystem of its own below `/`, as a drive mounted at a folder is.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_temporary_folder_on_another_filesystem_is_not_on_the_startup_drive() {
        let shm = Path::new("/dev/shm");
        if !shm.is_dir() {
            return;
        }
        assert!(!system::same_volume(Path::new("/"), shm));
        assert!(system::same_volume(Path::new("/"), Path::new("/")));
    }

    #[cfg(unix)]
    #[test]
    fn a_mount_point_that_is_gone_is_missing() {
        let name = format!("photocraft-gone-{}", std::process::id());
        let gone = Path::new("/mnt").join(&name).join(SCRATCH_FOLDER);
        let own = std::env::temp_dir().join(&name).join(SCRATCH_FOLDER);
        assert_eq!(missing(&[gone.clone(), own]), [gone], "a folder of the user's own stays listed");
    }

    #[cfg(windows)]
    #[test]
    fn a_drive_letter_without_a_drive_is_missing() {
        let used = winsafe::GetLogicalDriveStrings().unwrap();
        let Some(free) = ('A'..='Z').map(|letter| format!("{letter}:\\")).find(|root| !used.contains(root)) else { return };
        let free = PathBuf::from(free);
        let gone = [free.clone(), free.join(SCRATCH_FOLDER)];
        assert_eq!(missing(&gone), gone);
        assert!(missing(&[free.join("mine")]).is_empty(), "a folder of the user's own stays listed");
        assert!(missing(&[PathBuf::from(r"\\server\share")]).is_empty(), "a network share is no drive");
    }
}
