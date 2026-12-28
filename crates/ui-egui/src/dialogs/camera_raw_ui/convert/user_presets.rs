//! The local desktop bundle keeps the user's XMP files outside the application.
//! Only entries in that folder are selectable. Never construct a path from a UI request.
use super::{CameraRaw, RawDevelopWorkspace};
use photocraft_io::camera_raw_xmp;
use std::io::Read;
use std::path::{Path, PathBuf};

struct PresetFile {
    path: PathBuf,
    #[cfg(unix)]
    folder: std::sync::Arc<std::fs::File>,
}

impl PresetFile {
    #[cfg(unix)]
    fn open(&self) -> std::io::Result<std::fs::File> {
        use rustix::fs::{Mode, OFlags, openat};
        // Use the scanned directory even if its path has since been replaced.
        // A changed entry must neither redirect the read nor wait on a pipe.
        let name = self.path.file_name().ok_or(std::io::ErrorKind::InvalidInput)?;
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        Ok(openat(&*self.folder, name, flags, Mode::empty())?.into())
    }

    #[cfg(not(unix))]
    fn open(&self) -> std::io::Result<std::fs::File> {
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
            options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        }
        options.open(&self.path)
    }
}

fn catalog(dir: &Path) -> std::io::Result<Vec<(String, PresetFile)>> {
    #[cfg(unix)]
    let folder = {
        use rustix::fs::{Mode, OFlags, open};
        let fd = open(dir, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty())?;
        std::sync::Arc::new(std::fs::File::from(fd))
    };
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_file()
            && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("xmp"))
            && let Some(name) = path.file_stem().and_then(|s| s.to_str())
            && !name.starts_with('.')
        {
            files.push((
                name.to_owned(),
                PresetFile {
                    path,
                    #[cfg(unix)]
                    folder: folder.clone(),
                },
            ));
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
