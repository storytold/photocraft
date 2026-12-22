//! File › Automate › Lens Correction refuses a list where one file's output is another listed file, before writing
//! anything: the Source Files list can hold `/photos/a.png` and `/photos/results/a.psd`, and with the destination
//! `/photos/results` and File Type PSD the first result would replace the second source before it is read.

use super::*;

type Res<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// `<dir>/a.png` and `<dir>/results/a.psd` (different images), and the destination `<dir>/results`.
fn fixture() -> Res<(tempfile::TempDir, String, String, String)> {
    let dir = tempfile::tempdir()?;
    let results = dir.path().join("results");
    std::fs::create_dir_all(&results)?;
    let a = dir.path().join("a.png").to_string_lossy().into_owned();
    let psd = results.join("a.psd").to_string_lossy().into_owned();
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "#808080"}))?;
    crate::file_cmds::save_doc(&s.active().ok_or("no document")?.doc, &a, None)?;
    s.execute("file.new", json!({"width": 24, "height": 16, "background": "#204060"}))?;
    crate::file_cmds::save_doc(&s.active().ok_or("no document")?.doc, &psd, None)?;
    Ok((dir, a, psd, results.to_string_lossy().into_owned()))
}

/// The file names in `dir`, sorted (none when it cannot be read).
fn listing(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

#[test]
fn an_output_that_would_replace_a_later_source_is_refused_before_writing() {
    let (dir, a, psd, results) = fixture().unwrap();
    let before = std::fs::read(&psd).unwrap();
    let mut s = crate::session();

    let err = s.execute(LENS_BATCH, json!({"input": [a, psd], "output": results, "format": "psd"})).unwrap_err().to_string();

    assert!(err.contains(&a) && err.contains(&psd), "names both files: {err}");
    assert_eq!(std::fs::read(&psd).unwrap(), before, "the second source is untouched");
    assert_eq!(listing(std::path::Path::new(&results)), ["a.psd"], "nothing was written");
    drop(dir);
}

#[test]
fn an_output_that_would_replace_an_earlier_source_is_refused_before_writing() {
    let (dir, a, psd, results) = fixture().unwrap();
    let before = std::fs::read(&psd).unwrap();
    let mut s = crate::session();

    assert!(s.execute(LENS_BATCH, json!({"input": [psd, a], "output": results, "format": "psd"})).is_err());

    assert_eq!(std::fs::read(&psd).unwrap(), before);
    assert_eq!(listing(std::path::Path::new(&results)), ["a.psd"]);
    drop(dir);
}

/// The check is only about other listed files: outputs apart from the sources run, and a file whose output is its own
/// path (corrected in place, read before it is written) is not refused.
#[test]
fn outputs_apart_from_the_sources_and_in_place_outputs_still_run() {
    let (dir, a, psd, results) = fixture().unwrap();
    let out = dir.path().join("out").to_string_lossy().into_owned();
    let mut s = crate::session();

    let r = s.execute(LENS_BATCH, json!({"input": [a], "output": out, "format": "tif"})).unwrap();
    assert_eq!(r["errors"], json!([]), "{r}");
    assert_eq!(listing(std::path::Path::new(&out)), ["a.tif"], "{r}");

    let r = s.execute(LENS_BATCH, json!({"input": [psd], "output": results, "format": "psd"})).unwrap();
    assert_eq!(r["errors"], json!([]), "{r}");
    drop(dir);
}

/// CodeRabbit on #24487: the output can be another source under a different name. `<dir>/results/b.psd` is a link to
/// the listed `<dir>/results/a.psd`; `<dir>/b.png`'s output `<dir>/results/b.psd` would write through it and replace
/// that source before it is read.
#[cfg(unix)]
#[test]
fn an_output_that_is_a_link_to_another_source_is_refused_before_writing() {
    let (dir, a, psd, results) = fixture().unwrap();
    let b = dir.path().join("b.png").to_string_lossy().into_owned();
    std::fs::copy(&a, &b).unwrap();
    let link = std::path::Path::new(&results).join("b.psd");
    std::os::unix::fs::symlink(&psd, &link).unwrap();
    let before = std::fs::read(&psd).unwrap();
    let mut s = crate::session();

    let err = s.execute(LENS_BATCH, json!({"input": [b, psd], "output": results, "format": "psd"})).unwrap_err().to_string();

    assert!(err.contains(&b) && err.contains(&psd), "names both files: {err}");
    assert_eq!(std::fs::read(&psd).unwrap(), before, "the linked source is untouched");
    assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink(), "the link is left as it was");
    assert_eq!(listing(std::path::Path::new(&results)), ["a.psd", "b.psd"], "nothing was written");
    drop(dir);
}

/// Two listed names that are hard links of one file are not one source to protect: the save puts a new file in place of
/// the output name and the other name keeps its content, so a run correcting both in place is not refused.
#[test]
fn hard_linked_sources_corrected_in_place_are_not_refused() {
    let (dir, a, _psd, _results) = fixture().unwrap();
    let b = dir.path().join("b.png").to_string_lossy().into_owned();
    std::fs::hard_link(&a, &b).unwrap();
    let mut s = crate::session();

    let r = s.execute(LENS_BATCH, json!({"input": [a, b], "output": dir.path().to_string_lossy(), "format": "same"})).unwrap();

    assert_eq!(r["errors"], json!([]), "{r}");
    drop(dir);
}

/// CodeRabbit on #24487: a file's identity is its resolved path as bytes, not as lossy text. The folders named with the
/// single bytes 0xff, 0xfe and 0xfd all read as `<dir>/�` in lossy text. Reached through the links `driver`, `source`
/// and `output`, the existing `output/w.png` is neither listed source, so the run is not refused. Linux only: macOS
/// refuses file names that are not UTF-8.
#[cfg(target_os = "linux")]
#[test]
fn sources_in_folders_whose_names_differ_only_in_invalid_utf8_are_not_mistaken_for_the_output() {
    use std::os::unix::ffi::OsStrExt;
    let (dir, a, _psd, _results) = fixture().unwrap();
    let root = dir.path();
    for (byte, link) in [(0xff_u8, "driver"), (0xfe, "source"), (0xfd, "output")] {
        let folder = root.join(std::ffi::OsStr::from_bytes(&[byte]));
        std::fs::create_dir(&folder).unwrap();
        std::fs::copy(&a, folder.join("w.png")).unwrap();
        std::os::unix::fs::symlink(&folder, root.join(link)).unwrap();
    }
    let driver = root.join("driver/w.png").to_string_lossy().into_owned();
    let source = root.join("source/w.png").to_string_lossy().into_owned();
    let output = root.join("output").to_string_lossy().into_owned();
    let mut s = crate::session();

    let r = s.execute(LENS_BATCH, json!({"input": [driver, source], "output": output, "format": "same"}));

    assert!(r.is_ok(), "not refused: {r:?}");
    drop(dir);
}
