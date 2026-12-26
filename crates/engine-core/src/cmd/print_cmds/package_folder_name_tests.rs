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
    s.package_folder_name = Some(std::sync::Arc::new(|name| format!("Ordner {name}")));
    let r = s.execute("file.package", json!({"dir": format!("{dir}/dest")})).unwrap();
    assert_eq!(r["folder"], json!(format!("{dir}/dest/Ordner Artwork")));
    assert!(std::path::Path::new(&format!("{dir}/dest/Ordner Artwork/Artwork.pcraft")).is_file());
}

#[test]
fn a_translation_with_a_separator_still_names_one_folder_in_dir() {
    let (_root, dir) = temp_dir();
    let mut s = saved_document(&dir, "Artwork");
    s.package_folder_name = Some(std::sync::Arc::new(|name| format!("../{name}/x")));
    let r = s.execute("file.package", json!({"dir": format!("{dir}/dest")})).unwrap();
    let folder = r["folder"].as_str().unwrap();
    assert_eq!(folder.rsplit_once('/').map(|(parent, _)| parent), Some(format!("{dir}/dest").as_str()), "{folder}");
    assert!(std::path::Path::new(folder).is_dir());
}

/// A Batch run plays its steps on a background thread (the desktop's default): the installed name
/// still reaches its Package step, as it carries what it needs instead of reading the thread.
#[test]
fn a_package_step_in_a_background_batch_run_uses_the_installed_name() {
    let (_root, dir) = temp_dir();
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "#336699"})).unwrap();
    let input = format!("{dir}/Artwork.png");
    crate::file_cmds::save_doc(&s.active().unwrap().doc, &input, None).unwrap();
    let step = crate::actions_cmds::ActionStep::new("file.package", json!({"dir": format!("{dir}/dest")}));
    s.actions_mut().list.push(crate::actions_cmds::Action::new("Package", vec![step])).unwrap();
    s.package_folder_name = Some(std::sync::Arc::new(|name| format!("{name} Ordner")));
    let started = s.start("file.automate.batch", json!({"action": "Package", "input": [input], "output": format!("{dir}/out"), "format": "png"})).unwrap();
    let crate::jobs::Started::Job(id) = started else { panic!("expected a background job") };
    let t = std::time::Instant::now();
    let event = loop {
        if let Some(event) = s.poll_jobs().into_iter().find(|event| event.id == id) {
            break event;
        }
        assert!(t.elapsed() < std::time::Duration::from_secs(60), "the batch job did not finish");
        std::thread::sleep(std::time::Duration::from_millis(2));
    };
    assert!(std::path::Path::new(&format!("{dir}/dest/Artwork Ordner")).is_dir(), "{event:?}");
    assert!(!std::path::Path::new(&format!("{dir}/dest/Artwork Folder")).exists(), "{event:?}");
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

/// The names of the entries of `dir`, sorted.
fn entry_names(dir: &str) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

/// With `overwrite`, a "<name> Folder" that holds another document's package (one an older build
/// wrote for a document named "Artwork Folder") is refused by name and left as it was.
#[test]
fn overwrite_refuses_a_folder_that_holds_another_documents_package() {
    let (_root, dir) = temp_dir();
    let dest = format!("{dir}/dest");
    let foreign = format!("{dest}/Artwork Folder");
    std::fs::create_dir_all(format!("{foreign}/Links")).unwrap();
    std::fs::write(format!("{foreign}/Artwork Folder.pcraft"), b"another document").unwrap();
    std::fs::write(format!("{foreign}/Links/photo.png"), b"its link").unwrap();
    let mut s = saved_document(&dir, "Artwork");
    let err = s.execute("file.package", json!({"dir": dest, "overwrite": true})).unwrap_err().to_string();
    assert!(err.contains(&foreign) && err.contains("Artwork.pcraft"), "{err}");
    assert_eq!(entry_names(&dest), ["Artwork Folder"], "nothing else is written next to it");
    assert_eq!(entry_names(&foreign), ["Artwork Folder.pcraft", "Links"]);
    assert_eq!(std::fs::read(format!("{foreign}/Artwork Folder.pcraft")).unwrap(), b"another document");
    assert_eq!(std::fs::read(format!("{foreign}/Links/photo.png")).unwrap(), b"its link");
}

/// With `overwrite`, the document's own earlier package is replaced, in any of the formats it
/// may have been written in.
#[test]
fn overwrite_replaces_the_documents_own_package() {
    for format in ["pcraft", "psd"] {
        let (_root, dir) = temp_dir();
        let dest = format!("{dir}/dest");
        let mut s = saved_document(&dir, "Artwork");
        s.execute("file.package", json!({"dir": dest, "format": format})).unwrap();
        std::fs::write(format!("{dest}/Artwork Folder/leftover.txt"), b"old").unwrap();
        let r = s.execute("file.package", json!({"dir": dest, "overwrite": true})).unwrap();
        assert_eq!(r["folder"], json!(format!("{dest}/Artwork Folder")), "{format}");
        assert_eq!(entry_names(&format!("{dest}/Artwork Folder")), ["Artwork.pcraft"], "{format}: the old package is replaced");
    }
}

/// The temporary folders next to the package have short names of their own: a document name
/// whose package folder name is close to the 255-byte limit still packages, also over itself.
#[test]
fn a_long_document_name_still_packages() {
    let (_root, dir) = temp_dir();
    let dest = format!("{dir}/dest");
    let name = "a".repeat(236);
    let mut s = saved_document(&dir, &name);
    let r = s.execute("file.package", json!({"dir": dest})).unwrap();
    assert_eq!(r["folder"], json!(format!("{dest}/{name} Folder")));
    s.execute("file.package", json!({"dir": dest, "overwrite": true})).unwrap();
    assert_eq!(entry_names(&dest), [format!("{name} Folder")], "no temporary folder is left");
}

/// The Image Processor's Run Action plays a Package step with the name the app installed, as
/// Batch and a played action do.
#[test]
fn a_package_step_in_the_image_processors_action_uses_the_installed_name() {
    let (_root, dir) = temp_dir();
    let mut s = saved_document(&dir, "Artwork");
    let step = crate::actions_cmds::ActionStep::new("file.package", json!({"dir": format!("{dir}/dest")}));
    s.actions_mut().list.push(crate::actions_cmds::Action::new("Package", vec![step])).unwrap();
    s.package_folder_name = Some(std::sync::Arc::new(|name| format!("{name} Ordner")));
    let r =
        s.execute("file.scripts.imageProcessor", json!({"source": "current", "output": format!("{dir}/out"), "format": "png", "action": "Package"})).unwrap();
    assert_eq!(r["errors"], json!([]), "{r}");
    let made = entry_names(&format!("{dir}/dest"));
    assert!(made.len() == 1 && made[0].ends_with(" Ordner"), "{made:?}");
}

/// A translation that quotes the name keeps its quotes: only what a folder name can't hold is
/// replaced.
#[test]
fn a_translation_with_quotes_keeps_them_in_the_folder_name() {
    let (_root, dir) = temp_dir();
    let mut s = saved_document(&dir, "Artwork");
    for (template, expected) in [("Папка «{}»", "Папка «Artwork»"), ("「{}」フォルダ", "「Artwork」フォルダ"), ("{}: \"x\"?", "Artwork_ _x__")]
    {
        let template = template.to_string();
        s.package_folder_name = Some(std::sync::Arc::new(move |name| template.replace("{}", name)));
        let dest = format!("{dir}/dest-{}", expected.len());
        let r = s.execute("file.package", json!({"dir": dest})).unwrap();
        assert_eq!(r["folder"], json!(format!("{dest}/{expected}")));
        assert!(std::path::Path::new(&format!("{dest}/{expected}/Artwork.pcraft")).is_file(), "{expected}");
    }
}
