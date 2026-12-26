//! Start in the link's directory as long as the directory exists (#31761).

use super::relink_title_tests::request;

#[test]
fn a_missing_file_keeps_its_folder_but_a_missing_folder_falls_back_to_recent() {
    let dir = tempfile::tempdir().unwrap();
    let doc = dir.path().join("poster.pcraft");
    let recent = dir.path().join("recent.pcraft");
    let assets = dir.path().join("assets");
    std::fs::create_dir(&assets).unwrap();
    let missing = assets.join("missing.png");
    for path in ["assets/missing.png", missing.to_str().unwrap()] {
        assert_eq!(request(&doc, &recent, Some(path)).directory.as_deref(), Some(assets.as_path()));
    }
    for link in [None, Some("gone/missing.png")] {
        assert_eq!(request(&doc, &recent, link).directory.as_deref(), Some(dir.path()));
    }
}
