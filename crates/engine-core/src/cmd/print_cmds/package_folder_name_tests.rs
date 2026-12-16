//! #13098: File › Package writes into a folder named after the document with " Folder" appended,
//! as the reference application does, and a recorded Package step plays into the same folder. The
//! app installs its interface translation of the name ([`Session::package_folder_name`]); without
//! one (scripts, the CLI) it is English.

use super::*;
use crate::actions_cmds::ActionsExt;

fn temp_dir() -> (tempfile::TempDir, String) {
    let root = tempfile::Builder::new().prefix("photocraft-package-folder-").tempdir().unwrap();
    let path = root.path().to_string_lossy().replace('\\', "/");
    (root, path)
}

fn saved_document(dir: &str, name: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "#336699"})).unwrap();
    s.active_mut().unwrap().path = Some(format!("{dir}/{name}.pcraft"));
    s
}

#[test]
fn package_writes_into_the_documents_name_with_folder_appended() {
    let (_root, dir) = temp_dir();
    let mut s = saved_document(&dir, "Artwork");
    let r = s.execute("file.package", json!({"dir": format!("{dir}/dest")})).unwrap();
    assert_eq!(r["folder"], json!(format!("{dir}/dest/Artwork Folder")));
    assert_eq!(r["document"], json!(format!("{dir}/dest/Artwork Folder/Artwork.pcraft")));
    assert!(std::path::Path::new(&format!("{dir}/dest/Artwork Folder/Artwork.pcraft")).is_file());
    assert!(!std::path::Path::new(&format!("{dir}/dest/Artwork")).exists(), "no folder without the suffix");
}

#[test]
fn the_installed_translation_names_the_folder() {
    let (_root, dir) = temp_dir();
    let mut s = saved_document(&dir, "Artwork");
    s.package_folder_name = Some(|name| format!("Ordner {name}"));
    let r = s.execute("file.package", json!({"dir": format!("{dir}/dest")})).unwrap();
    assert_eq!(r["folder"], json!(format!("{dir}/dest/Ordner Artwork")));
    assert!(std::path::Path::new(&format!("{dir}/dest/Ordner Artwork/Artwork.pcraft")).is_file());
}

#[test]
fn a_translation_with_a_separator_still_names_one_folder_in_dir() {
    let (_root, dir) = temp_dir();
    let mut s = saved_document(&dir, "Artwork");
    s.package_folder_name = Some(|name| format!("../{name}/x"));
    let r = s.execute("file.package", json!({"dir": format!("{dir}/dest")})).unwrap();
    let folder = r["folder"].as_str().unwrap();
    assert_eq!(folder.rsplit_once('/').map(|(parent, _)| parent), Some(format!("{dir}/dest").as_str()), "{folder}");
    assert!(std::path::Path::new(folder).is_dir());
}

#[test]
fn a_played_package_step_writes_the_suffixed_folder() {
    let (_root, dir) = temp_dir();
    let mut s = saved_document(&dir, "Artwork");
    let step = crate::actions_cmds::ActionStep::new("file.package", json!({"dir": format!("{dir}/dest")}));
    s.actions_mut().list.push(crate::actions_cmds::Action::new("Package", vec![step])).unwrap();
    let played = s.execute("actions.play", json!({"action": "Package"})).unwrap();
    assert_eq!(played["ran"], 1, "{played}");
    assert!(std::path::Path::new(&format!("{dir}/dest/Artwork Folder/Artwork.pcraft")).is_file());
}
