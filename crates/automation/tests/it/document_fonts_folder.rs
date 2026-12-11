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

fn tempfile_dir() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "pc-document-fonts-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
