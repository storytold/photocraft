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

fn tempfile_dir() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "pc-document-fonts-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
