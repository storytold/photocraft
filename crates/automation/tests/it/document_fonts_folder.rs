//! #5464: an automation open inside a read root activates the `Document Fonts` folder beside the
//! file, as the app's open does.

use photocraft_automation::{AuthorizedWorkspace, Headless};
use serde_json::json;

#[test]
fn workspace_open_reports_the_fonts_of_the_document_fonts_folder() {
    let dir = tempfile_dir();
    let image = photocraft_codecs::Image::from_u8(2, 2, photocraft_codecs::ChannelLayout::Rgba, [32, 64, 128, 255].repeat(4)).unwrap();
    std::fs::write(dir.join("poster.png"), photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap()).unwrap();
    std::fs::create_dir(dir.join("Document Fonts")).unwrap();
    std::fs::write(dir.join("Document Fonts").join("Inter.ttf"), photocraft_text::fonts::INTER_REGULAR.as_slice()).unwrap();

    let mut headless = Headless::with_workspace(AuthorizedWorkspace::new(Some(&dir), Some(&dir)).unwrap());
    let opened = headless.handle("doc.open", json!({"path": "poster.png"})).unwrap();
    assert!(opened["documentFonts"].as_array().is_some_and(|f| f.iter().any(|f| f == "Inter")), "{opened}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A read root reached through a link that is retargeted after launch keeps reading the folder it
/// was granted: the fonts beside the file come from there too, not from the link's new target.
#[cfg(unix)]
#[test]
fn a_retargeted_root_link_does_not_grant_the_new_targets_fonts() {
    let granted = tempfile_dir();
    let outside = tempfile_dir();
    let image = photocraft_codecs::Image::from_u8(2, 2, photocraft_codecs::ChannelLayout::Rgba, [32, 64, 128, 255].repeat(4)).unwrap();
    let png = photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap();
    std::fs::write(granted.join("poster.png"), &png).unwrap();
    std::fs::write(outside.join("poster.png"), &png).unwrap();
    std::fs::create_dir(outside.join("Document Fonts")).unwrap();
    std::fs::write(outside.join("Document Fonts").join("Inter.ttf"), photocraft_text::fonts::INTER_REGULAR.as_slice()).unwrap();
    let links = tempfile_dir();
    let alias = links.join("root");
    std::os::unix::fs::symlink(&granted, &alias).unwrap();

    let mut headless = Headless::with_workspace(AuthorizedWorkspace::new(Some(&alias), Some(&alias)).unwrap());
    std::fs::remove_file(&alias).unwrap();
    std::os::unix::fs::symlink(&outside, &alias).unwrap();
    let opened = headless.handle("doc.open", json!({"path": "poster.png"})).unwrap();
    assert_eq!(opened["documentFonts"], json!([]), "{opened}");
    for dir in [granted, outside, links] {
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// The folder and its fonts resolve inside the document's own folder, as the app's open does: a
/// `Document Fonts` link to another folder in the root, beside the document's folder, is not
/// read, a font linked to a file beside the document is.
#[cfg(unix)]
#[test]
fn document_fonts_resolve_inside_the_documents_folder() {
    let root = tempfile_dir();
    for project in ["linked-folder", "linked-font"] {
        std::fs::create_dir(root.join(project)).unwrap();
        std::fs::write(root.join(project).join("poster.png"), png()).unwrap();
    }
    std::fs::create_dir(root.join("other-fonts")).unwrap();
    std::fs::write(root.join("other-fonts").join("Inter.ttf"), photocraft_text::fonts::INTER_REGULAR.as_slice()).unwrap();
    std::os::unix::fs::symlink("../other-fonts", root.join("linked-folder").join("Document Fonts")).unwrap();
    std::fs::write(root.join("linked-font").join("Shared.ttf"), photocraft_text::fonts::INTER_REGULAR.as_slice()).unwrap();
    std::fs::create_dir(root.join("linked-font").join("Document Fonts")).unwrap();
    std::os::unix::fs::symlink("../Shared.ttf", root.join("linked-font").join("Document Fonts").join("Shared.ttf")).unwrap();

    let mut headless = Headless::with_workspace(AuthorizedWorkspace::new(Some(&root), Some(&root)).unwrap());
    let outside = headless.handle("doc.open", json!({"path": "linked-folder/poster.png"})).unwrap();
    assert_eq!(outside["documentFonts"], json!([]), "{outside}");
    let inside = headless.handle("doc.open", json!({"path": "linked-font/poster.png"})).unwrap();
    assert!(inside["documentFonts"].as_array().is_some_and(|f| f.iter().any(|f| f == "Inter")), "{inside}");
    let _ = std::fs::remove_dir_all(&root);
}

/// Folders with font names do not use up the files a folder is read for.
#[test]
fn folders_named_like_fonts_do_not_crowd_out_a_font() {
    let dir = tempfile_dir();
    std::fs::write(dir.join("poster.png"), png()).unwrap();
    let fonts = dir.join("Document Fonts");
    for i in 0..=photocraft_engine::document_fonts::MAX_FILES {
        std::fs::create_dir_all(fonts.join(format!("{i:04}.ttf"))).unwrap();
    }
    std::fs::write(fonts.join("z.ttf"), photocraft_text::fonts::INTER_REGULAR.as_slice()).unwrap();

    let mut headless = Headless::with_workspace(AuthorizedWorkspace::new(Some(&dir), Some(&dir)).unwrap());
    let opened = headless.handle("doc.open", json!({"path": "poster.png"})).unwrap();
    assert!(opened["documentFonts"].as_array().is_some_and(|f| f.iter().any(|f| f == "Inter")), "{opened}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A FIFO with a font name and no writer does not hold up the open; the fonts beside it load.
#[cfg(unix)]
#[test]
fn a_fifo_in_the_folder_does_not_block_the_open() {
    let dir = tempfile_dir();
    std::fs::write(dir.join("poster.png"), png()).unwrap();
    let fonts = dir.join("Document Fonts");
    std::fs::create_dir(&fonts).unwrap();
    // `mkfifo` is in POSIX; rustix has no FIFO call on macOS.
    assert!(std::process::Command::new("mkfifo").arg(fonts.join("000.ttf")).status().unwrap().success());
    std::fs::write(fonts.join("Inter.ttf"), photocraft_text::fonts::INTER_REGULAR.as_slice()).unwrap();

    let (tx, rx) = std::sync::mpsc::channel();
    let root = dir.clone();
    std::thread::spawn(move || {
        let mut headless = Headless::with_workspace(AuthorizedWorkspace::new(Some(&root), Some(&root)).unwrap());
        let _ = tx.send(headless.handle("doc.open", json!({"path": "poster.png"})).unwrap());
    });
    let opened = rx.recv_timeout(std::time::Duration::from_secs(60)).expect("doc.open waited on the FIFO");
    assert!(opened["documentFonts"].as_array().is_some_and(|f| f.iter().any(|f| f == "Inter")), "{opened}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A font whose file name is not UTF-8 loads, as it does in the app's open.
#[cfg(target_os = "linux")]
#[test]
fn a_font_with_a_non_utf8_name_loads() {
    use std::os::unix::ffi::OsStrExt;
    let dir = tempfile_dir();
    std::fs::write(dir.join("poster.png"), png()).unwrap();
    let fonts = dir.join("Document Fonts");
    std::fs::create_dir(&fonts).unwrap();
    std::fs::write(fonts.join(std::ffi::OsStr::from_bytes(b"\xff.ttf")), photocraft_text::fonts::JETBRAINS_MONO_REGULAR.as_slice()).unwrap();

    let mut headless = Headless::with_workspace(AuthorizedWorkspace::new(Some(&dir), Some(&dir)).unwrap());
    let opened = headless.handle("doc.open", json!({"path": "poster.png"})).unwrap();
    assert!(opened["documentFonts"].as_array().is_some_and(|f| f.iter().any(|f| f == "JetBrains Mono")), "{opened}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Links to one font take one place among the files a folder is read for, so a different font
/// after them still loads.
#[cfg(unix)]
#[test]
fn links_to_one_font_do_not_crowd_out_another() {
    let dir = tempfile_dir();
    std::fs::write(dir.join("poster.png"), png()).unwrap();
    let fonts = dir.join("Document Fonts");
    std::fs::create_dir(&fonts).unwrap();
    std::fs::write(fonts.join("Shared.ttf"), photocraft_text::fonts::INTER_REGULAR.as_slice()).unwrap();
    for i in 0..=photocraft_engine::document_fonts::MAX_FILES {
        std::os::unix::fs::symlink("Shared.ttf", fonts.join(format!("{i:04}.ttf"))).unwrap();
    }
    std::fs::write(fonts.join("z.ttf"), photocraft_text::fonts::JETBRAINS_MONO_REGULAR.as_slice()).unwrap();

    let mut headless = Headless::with_workspace(AuthorizedWorkspace::new(Some(&dir), Some(&dir)).unwrap());
    let opened = headless.handle("doc.open", json!({"path": "poster.png"})).unwrap();
    assert!(opened["documentFonts"].as_array().is_some_and(|f| f.iter().any(|f| f == "JetBrains Mono")), "{opened}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A font name turned into a hard link to another font in the folder gives the linked font's
/// family on the next open, not the family the session registered under that name.
#[cfg(unix)]
#[test]
fn a_font_name_relinked_to_another_font_loads_that_font() {
    let dir = tempfile_dir();
    std::fs::write(dir.join("poster.png"), png()).unwrap();
    let fonts = dir.join("Document Fonts");
    std::fs::create_dir(&fonts).unwrap();
    std::fs::write(fonts.join("a.ttf"), photocraft_text::fonts::INTER_REGULAR.as_slice()).unwrap();

    let mut headless = Headless::with_workspace(AuthorizedWorkspace::new(Some(&dir), Some(&dir)).unwrap());
    let opened = headless.handle("doc.open", json!({"path": "poster.png"})).unwrap();
    assert!(opened["documentFonts"].as_array().is_some_and(|f| f.iter().any(|f| f == "Inter")), "{opened}");

    std::fs::write(fonts.join("z.ttf"), photocraft_text::fonts::JETBRAINS_MONO_REGULAR.as_slice()).unwrap();
    std::fs::remove_file(fonts.join("a.ttf")).unwrap();
    std::fs::hard_link(fonts.join("z.ttf"), fonts.join("a.ttf")).unwrap();
    // An open file is not read again, so close it for the next open to read the folder.
    headless.handle("doc.close", json!({"index": 0})).unwrap();
    let opened = headless.handle("doc.open", json!({"path": "poster.png"})).unwrap();
    assert!(opened["documentFonts"].as_array().is_some_and(|f| f.iter().any(|f| f == "JetBrains Mono")), "{opened}");
    let _ = std::fs::remove_dir_all(&dir);
}

fn png() -> Vec<u8> {
    let image = photocraft_codecs::Image::from_u8(2, 2, photocraft_codecs::ChannelLayout::Rgba, [32, 64, 128, 255].repeat(4)).unwrap();
    photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap()
}

fn tempfile_dir() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "pc-document-fonts-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
