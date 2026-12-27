//! The local desktop bundle keeps the user's XMP files outside the application.
//! Only entries in that folder are selectable. Never construct a path from a UI request.
use super::{CameraRaw, RawDevelopWorkspace};
use photocraft_io::camera_raw_xmp;
use std::io::Read;
use std::path::{Path, PathBuf};

fn catalog(dir: &Path) -> std::io::Result<Vec<(String, PathBuf)>> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_file()
            && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("xmp"))
            && let Some(name) = path.file_stem().and_then(|s| s.to_str())
            && !name.starts_with('.')
        {
            files.push((name.to_owned(), path));
        }
    }
    // Keep names prefixed with an underscore at the top, ahead of numbers and letters.
    files.sort_by_cached_key(|(s, _)| (!s.starts_with('_'), s.to_lowercase().replace(['-', ' '], "_")));
    Ok(files)
}

fn read_preset(path: &Path, base: &CameraRaw) -> Result<(CameraRaw, Vec<String>), String> {
    if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Err(tl!("Preset file is missing").to_string());
    }
    let mut bytes = Vec::new();
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    file.take(camera_raw_xmp::MAX_XMP_BYTES as u64 + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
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
            let (names, paths): (Vec<_>, Vec<_>) = files.into_iter().unzip();
            workspace.set_presets(names, move |i, base| {
                let path = paths.get(i).ok_or_else(|| tl!("Preset file is missing").to_string())?;
                read_preset(path, base)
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
}
