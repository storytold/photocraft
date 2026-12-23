//! The computer's local fixed drives, which Preferences › Scratch Disks lists.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// The folder PhotoCraft keeps its scratch file in on a drive picked as a scratch disk.
pub const SCRATCH_FOLDER: &str = "PhotoCraft Scratch";

/// How long [`list`] waits for the drives: one that is slow to answer is left out rather than holding up the caller.
const WAIT: Duration = Duration::from_secs(2);

/// A local fixed drive with room on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drive {
    /// `C:\` on Windows, the mount point elsewhere.
    pub root: PathBuf,
    /// Bytes the user can still write.
    pub free: u64,
    /// The drive the system started from.
    pub startup: bool,
}

/// The local fixed drives the user can write to, in the system's order. Drives without free space (an optical drive)
/// are left out. Asked on a helper thread, since a sleeping or dead drive can take long to answer.
pub fn list() -> Vec<Drive> {
    let (send, found) = mpsc::channel();
    let ask = move || {
        for (root, startup) in system::roots() {
            if let Some((free, _)) = crate::spill::free_space(&root)
                && free > 0
                && send.send(Drive { root, free, startup }).is_err()
            {
                return;
            }
        }
    };
    if std::thread::Builder::new().name("pc-drives".into()).spawn(ask).is_err() {
        return Vec::new();
    }
    let deadline = Instant::now() + WAIT;
    let mut drives = Vec::new();
    while let Ok(drive) = found.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        drives.push(drive);
    }
    drives
}

/// Whether `path` names a whole drive, or [`SCRATCH_FOLDER`] on one, that is not there or can never hold a scratch file
/// (an optical drive). Any other folder is `false`: only the user knows what it is.
pub fn is_missing(path: &Path) -> bool {
    let root = match path.parent() {
        Some(parent) if path.file_name().is_some_and(|name| name == SCRATCH_FOLDER) => parent,
        None if path.has_root() => path,
        _ => return false,
    };
    system::is_missing(root)
}

#[cfg(windows)]
mod system {
    use std::path::{Component, Path, PathBuf, Prefix};
    use winsafe::co::DRIVE;

    pub(super) fn roots() -> Vec<(PathBuf, bool)> {
        let system = std::env::var_os("SystemDrive").and_then(|drive| letter(Path::new(&drive))).unwrap_or('C');
        let roots = winsafe::GetLogicalDriveStrings().unwrap_or_default();
        roots
            .into_iter()
            .filter(|root| winsafe::GetDriveType(Some(root)) == DRIVE::FIXED)
            .map(|root| {
                let root = PathBuf::from(root);
                let startup = letter(&root) == Some(system);
                (root, startup)
            })
            .collect()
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
    use std::path::{Path, PathBuf};

    pub(super) fn roots() -> Vec<(PathBuf, bool)> {
        let mut roots = vec![(PathBuf::from("/"), true)];
        let mut others: Vec<PathBuf> = other_mounts().into_iter().filter(|mount| mount != Path::new("/") && takes_scratch(mount)).collect();
        others.sort();
        others.dedup();
        roots.extend(others.into_iter().map(|mount| (mount, false)));
        roots
    }

    pub(super) fn is_missing(root: &Path) -> bool {
        !root.is_dir()
    }

    /// The user may write PhotoCraft's folder on `mount`, or create it there. The startup volume needs no such test:
    /// its scratch file goes to the system's temporary folder.
    fn takes_scratch(mount: &Path) -> bool {
        let folder = mount.join(super::SCRATCH_FOLDER);
        let target = if folder.is_dir() { folder.as_path() } else { mount };
        rustix::fs::access(target, rustix::fs::Access::WRITE_OK | rustix::fs::Access::EXEC_OK).is_ok()
    }

    #[cfg(target_os = "macos")]
    fn other_mounts() -> Vec<PathBuf> {
        // sysinfo leaves out network volumes and the ones the Finder hides.
        sysinfo::Disks::new_with_refreshed_list_specifics(sysinfo::DiskRefreshKind::nothing())
            .map(|disks| disks.iter().filter(|disk| !disk.is_read_only()).map(|disk| disk.mount_point().to_path_buf()).collect())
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

    #[test]
    fn the_startup_drive_is_listed_once_with_its_free_space() {
        let drives = list();
        assert_eq!(drives.iter().filter(|drive| drive.startup).count(), 1, "{drives:?}");
        assert!(drives.iter().all(|drive| drive.free > 0 && drive.root.is_dir()), "{drives:?}");
    }

    #[test]
    fn only_a_whole_drive_can_be_missing() {
        let temp = std::env::temp_dir();
        assert!(!is_missing(&temp), "a folder");
        assert!(!is_missing(&temp.join("no such folder")), "a folder that is still to be made");
        for drive in list() {
            assert!(!is_missing(&drive.root) && !is_missing(&drive.root.join(SCRATCH_FOLDER)), "{drive:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_drive_letter_without_a_drive_is_missing() {
        let used = winsafe::GetLogicalDriveStrings().unwrap();
        let Some(free) = ('A'..='Z').map(|letter| format!("{letter}:\\")).find(|root| !used.contains(root)) else { return };
        assert!(is_missing(Path::new(&free)) && is_missing(&Path::new(&free).join(SCRATCH_FOLDER)), "{free}");
        assert!(!is_missing(&Path::new(&free).join("mine")), "a folder of the user's own stays listed");
        assert!(!is_missing(Path::new(r"\\server\share")), "a network share is no drive");
    }
}
