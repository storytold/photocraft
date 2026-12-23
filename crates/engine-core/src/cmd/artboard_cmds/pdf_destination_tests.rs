//! Artboards to PDF's destination (#13657): a folder that does not exist is refused with an error naming it, before
//! anything is written, and no folder is created; an existing folder keeps working.

use super::*;

const CMD: &str = "file.export.artboardsToPdf";

/// The issue's test document: 800 x 400, RGB, 8 bit, with its three boards.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"name": "abpdf-test", "width": 800, "height": 400, "depth": 8, "resolution": 72})).unwrap();
    for (name, rect) in [("Red Board", [0, 0, 200, 150]), ("Blue Board", [120, 30, 200, 200]), ("Empty Board", [600, 0, 100, 100])] {
        s.execute("layer.new.artboard", json!({"rect": rect, "name": name})).unwrap();
    }
    s
}

#[test]
fn a_missing_destination_is_refused_and_nothing_is_created() {
    let parent = tempfile::tempdir().unwrap();
    let missing = parent.path().join("nodir");
    let shown = missing.to_string_lossy().into_owned();
    for params in [
        json!({"dir": missing, "prefix": "pre"}),
        json!({"dir": missing, "mode": "perArtboard"}),
        json!({"path": missing.join("x.pdf")}),
        json!({"path": missing.join("x.pdf"), "mode": "perArtboard"}),
    ] {
        let mut s = session();
        let err = s.execute(CMD, params.clone()).unwrap_err().to_string();
        assert!(err.contains("Destination does not exist") && err.contains(&shown), "{params}: {err}");
        assert!(!missing.exists(), "{params}: no folder is created");
    }
    assert_eq!(std::fs::read_dir(parent.path()).unwrap().count(), 0, "nothing is written");
}

/// Off Windows a backslash is a file name character, so a multi-page `path` with one names a file in its folder.
#[cfg(unix)]
#[test]
fn a_backslash_in_a_multipage_file_name_is_not_a_folder() {
    let parent = tempfile::tempdir().unwrap();
    let path = parent.path().join("report\\draft.pdf");
    let mut s = session();
    s.execute(CMD, json!({"path": path})).unwrap();
    assert!(path.is_file(), "the PDF is written under its own name");
}

/// Off Windows a `dir` ending in a backslash is not a folder: each per-artboard file name starts with it, in its parent.
#[cfg(unix)]
#[test]
fn a_trailing_backslash_in_a_per_artboard_dir_is_part_of_the_file_names() {
    let parent = tempfile::tempdir().unwrap();
    let dir = format!("{}/out\\", parent.path().display());
    let mut s = session();
    let out = s.execute(CMD, json!({"dir": dir, "mode": "perArtboard"})).unwrap();
    let files = out["files"].as_array().unwrap();
    assert!(!files.is_empty() && files.iter().all(|f| std::path::Path::new(f.as_str().unwrap()).is_file()), "{out}");
}
