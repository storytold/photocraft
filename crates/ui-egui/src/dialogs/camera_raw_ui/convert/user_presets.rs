//! The local desktop bundle keeps the user's XMP files outside the application.
//! Only entries in that folder are selectable. Never construct a path from a UI request.
use super::{CameraRaw, RawDevelopWorkspace};
use cap_std::fs::Dir;
use photocraft_io::camera_raw_xmp;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

struct PresetFile {
    folder: Arc<Dir>,
    leaf: PathBuf,
}

impl PresetFile {
    #[cfg(unix)]
    fn open(&self) -> std::io::Result<std::fs::File> {
        use rustix::fs::{Mode, OFlags, openat};
        // Use the scanned directory even if its path has since been replaced.
        // A changed entry must neither redirect the read nor wait on a pipe.
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        Ok(openat(&*self.folder, &self.leaf, flags, Mode::empty())?.into())
    }

    #[cfg(not(unix))]
    fn open(&self) -> std::io::Result<std::fs::File> {
        let mut options = cap_std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use cap_std::fs::OpenOptionsExt;
            const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
            options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        }
        self.folder.open_with(&self.leaf, &options).map(cap_std::fs::File::into_std)
    }
}

fn catalog(dir: &Path) -> std::io::Result<Vec<(String, PresetFile)>> {
    catalog_in(Dir::open_ambient_dir(dir, cap_std::ambient_authority())?)
}

// Enumerate and reopen names against the same directory, even if its path changes.
fn catalog_in(dir: Dir) -> std::io::Result<Vec<(String, PresetFile)>> {
    let folder = Arc::new(dir);
    let entries = folder.entries()?.map(|entry| {
        let entry = entry?;
        let leaf = PathBuf::from(entry.file_name());
        if !leaf.extension().is_some_and(|e| e.eq_ignore_ascii_case("xmp")) {
            return Ok(None);
        }
        Ok(entry.file_type()?.is_file().then_some(leaf))
    });
    collect_presets(folder, entries)
}

// Discovery runs while opening the dialog. Bound all directory work, including
// non-presets, and never present an arbitrary partial list as a complete one.
const MAX_FOLDER_ENTRIES: usize = 4096;

fn collect_presets(folder: Arc<Dir>, entries: impl Iterator<Item = std::io::Result<Option<PathBuf>>>) -> std::io::Result<Vec<(String, PresetFile)>> {
    let mut files = Vec::new();
    for (index, entry) in entries.enumerate() {
        if index >= MAX_FOLDER_ENTRIES {
            return Err(std::io::Error::other(tl!("Choose a preset folder with at most 4096 entries.").to_string()));
        }
        let leaf = match entry {
            Ok(Some(leaf)) => leaf,
            Ok(None) => continue,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        if let Some(name) = leaf.file_stem().and_then(|s| s.to_str())
            && !name.starts_with('.')
        {
            files.push((name.to_owned(), PresetFile { leaf, folder: folder.clone() }));
        }
    }
    // Keep names prefixed with an underscore at the top, ahead of numbers and letters.
    files.sort_by_cached_key(|(s, _)| (!s.starts_with('_'), s.to_lowercase().replace(['-', ' '], "_")));
    Ok(files)
}

fn read_preset(preset: &PresetFile, base: &CameraRaw) -> Result<(CameraRaw, Vec<String>), String> {
    let file = preset.open().map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err(tl!("Preset file is missing").to_string());
    }
    let limit = camera_raw_xmp::MAX_XMP_BYTES;
    if meta.len() > limit as u64 {
        return Err(tl!("Preset file is too large").to_string());
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() > limit {
        return Err(tl!("Preset file is too large").to_string());
    }
    let mut next = base.clone();
    let mut report = camera_raw_xmp::load(&mut next, &bytes)?;
    if report.crop.is_some() {
        report.applied = report.applied.saturating_sub(1);
        report.ignored.push("Crop".into());
    }
    if report.applied == 0 {
        return Err(tl!("No supported adjustments in this preset").to_string());
    }
    next.validate_changes(base)?;
    Ok((next, report.ignored))
}

pub(super) fn attach(mut workspace: RawDevelopWorkspace) -> RawDevelopWorkspace {
    let Some(dir) = std::env::var_os("PHOTOCRAFT_PRESETS_DIR") else { return workspace };
    match catalog(Path::new(&dir)) {
        Ok(files) => {
            let (names, files): (Vec<_>, Vec<_>) = files.into_iter().unzip();
            workspace.set_presets(names, move |i, base| {
                let preset = files.get(i).ok_or_else(|| tl!("Preset file is missing").to_string())?;
                read_preset(preset, base)
            });
        }
        Err(e) => workspace.status(Some(format!("{} {e}", tl!("Could not open User Presets.")).into())),
    }
    workspace
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn user_presets_are_sorted_and_partial_edits_preserve_the_base() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, data: &str| std::fs::write(dir.path().join(name), data).unwrap();
        write("b.XMP", "broken");
        write("a.xmp", "placeholder");
        write("_first.xmp", "placeholder");
        write("123.xmp", "placeholder");
        write("ignored.txt", "");
        write("._a.xmp", "");
        let files = catalog(dir.path()).unwrap();
        assert_eq!(files.iter().map(|f| &*f.0).collect::<Vec<_>>(), ["_first", "123", "a", "b"]);
        let mut base = CameraRaw::default();
        base.contrast = 17.;
        write(
            "a.xmp",
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" crs:Exposure2012="0.75" crs:Temperature="4800"/></rdf:RDF></x:xmpmeta>"#,
        );
        let (applied, skipped) = read_preset(&files[2].1, &base).unwrap();
        assert_eq!((applied.exposure, applied.contrast), (0.75, 17.));
        assert!(skipped.iter().any(|s| s == "Temperature"));
        assert!(read_preset(&files[3].1, &base).is_err());
    }

    #[test]
    fn user_presets_keep_valid_entries_when_a_neighbor_vanishes() {
        use std::io::ErrorKind;
        let root = tempfile::tempdir().unwrap();
        let folder = Arc::new(Dir::open_ambient_dir(root.path(), cap_std::ambient_authority()).unwrap());
        let entries = [Ok(Some("b.xmp".into())), Err(ErrorKind::NotFound.into()), Ok(Some("a.xmp".into()))];
        let files = collect_presets(folder.clone(), entries.into_iter()).unwrap();
        assert_eq!(files.iter().map(|f| &*f.0).collect::<Vec<_>>(), ["a", "b"]);
        let denied = std::iter::once(Err(ErrorKind::PermissionDenied.into()));
        assert_eq!(collect_presets(folder, denied).err().unwrap().kind(), ErrorKind::PermissionDenied);
    }

    #[test]
    fn user_presets_bound_discovery_even_for_non_presets() {
        let root = tempfile::tempdir().unwrap();
        let folder = Arc::new(Dir::open_ambient_dir(root.path(), cap_std::ambient_authority()).unwrap());
        let entries = || (0..MAX_FOLDER_ENTRIES).map(|_| Ok(None));
        assert!(collect_presets(folder.clone(), entries()).unwrap().is_empty());
        let extra = std::iter::once(Ok(Some("extra.xmp".into())));
        assert!(collect_presets(folder, entries().chain(extra)).is_err());
    }

    #[test]
    fn user_presets_enumerate_and_open_the_same_directory() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("presets");
        let original = root.path().join("original");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("old.xmp"), b"old").unwrap();
        let handle = Dir::open_ambient_dir(&dir, cap_std::ambient_authority()).unwrap();
        // Windows can deny a rename while the directory handle is live.
        let renamed = match std::fs::rename(&dir, &original) {
            Ok(()) => true,
            Err(_) if cfg!(windows) => false,
            Err(e) => panic!("rename: {e}"),
        };
        if renamed {
            std::fs::create_dir(&dir).unwrap();
            std::fs::write(dir.join("old.xmp"), b"replacement").unwrap();
            std::fs::write(dir.join("extra.xmp"), b"extra").unwrap();
        }
        let files = catalog_in(handle).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].0, "old");
        let mut bytes = Vec::new();
        files[0].1.open().unwrap().read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"old");
        if !renamed {
            drop(files);
            std::fs::rename(dir, original).unwrap();
        }
    }

    #[cfg(unix)]
    #[test]
    fn user_presets_stay_in_the_scanned_folder_and_refuse_swapped_entries() {
        use std::os::unix::fs::symlink;
        use std::time::Duration;
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("presets");
        let moved = root.path().join("original");
        let xml = |value| {
            format!(
                r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" crs:Exposure2012="{value}"/></rdf:RDF></x:xmpmeta>"#
            )
        };
        std::fs::create_dir(&dir).unwrap();
        let name = "look.xmp";
        std::fs::write(dir.join(name), xml(1)).unwrap();
        let (_, preset) = catalog(&dir).unwrap().pop().unwrap();
        let exposure = || read_preset(&preset, &CameraRaw::default()).unwrap().0.exposure;
        assert_eq!(exposure(), 1.);
        std::fs::rename(&dir, &moved).unwrap();
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join(name), xml(2)).unwrap();
        assert_eq!(exposure(), 1., "the replacement directory is outside the original catalog");

        let leaf = moved.join(name);
        std::fs::remove_file(&leaf).unwrap();
        symlink(dir.join(name), &leaf).unwrap();
        assert!(read_preset(&preset, &CameraRaw::default()).is_err());
        std::fs::remove_file(&leaf).unwrap();
        std::fs::File::create(&leaf).unwrap().set_len(camera_raw_xmp::MAX_XMP_BYTES as u64 + 1).unwrap();
        assert!(read_preset(&preset, &CameraRaw::default()).is_err());
        std::fs::remove_file(&leaf).unwrap();
        assert!(std::process::Command::new("mkfifo").arg(&leaf).status().unwrap().success());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(read_preset(&preset, &CameraRaw::default()).is_err());
        });
        assert!(rx.recv_timeout(Duration::from_secs(10)).expect("selecting a pipe must not wait for a writer"));
    }
}
