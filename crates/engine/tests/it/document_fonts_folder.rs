//! A `Document Fonts` folder beside an opened file: its fonts become usable without being
//! installed (#5464).

use photocraft_engine::Session;
use photocraft_engine::jobs::{OpenSource, Started};
use serde_json::{Value, json};
use std::path::Path;

/// Inter renamed in memory to `family`, so each test has a family nothing else installs.
fn renamed_font(family: &str) -> Vec<u8> {
    let mut bytes = photocraft_text::fonts::INTER_REGULAR.to_vec();
    let count = u16::from_be_bytes([bytes[4], bytes[5]]) as usize;
    let record = (0..count).map(|i| 12 + i * 16).find(|r| &bytes[*r..*r + 4] == b"name").unwrap();
    let ps = family.replace(' ', "");
    let names = [(1u16, family), (2, "Regular"), (6, ps.as_str()), (16, family), (17, "Regular")];
    let mut table: Vec<u8> = [0u16, names.len() as u16, (6 + names.len() * 12) as u16].iter().flat_map(|v| v.to_be_bytes()).collect();
    let mut strings = Vec::new();
    for (id, value) in names {
        let encoded: Vec<u8> = value.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for n in [3, 1, 0x409, id, encoded.len() as u16, strings.len() as u16] {
            table.extend(n.to_be_bytes());
        }
        strings.extend(encoded);
    }
    table.extend(strings);
    let offset = bytes.len() as u32;
    bytes[record + 8..record + 12].copy_from_slice(&offset.to_be_bytes());
    bytes[record + 12..record + 16].copy_from_slice(&(table.len() as u32).to_be_bytes());
    bytes.extend(table);
    bytes
}

fn write_png(path: &Path) {
    let image = photocraft_codecs::Image::from_u8(2, 2, photocraft_codecs::ChannelLayout::Rgba, [32, 64, 128, 255].repeat(4)).unwrap();
    std::fs::write(path, photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap()).unwrap();
}

fn installed(family: &str) -> bool {
    photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()).has_family(family)
}

fn reported(result: &Value, family: &str) -> bool {
    result["documentFonts"].as_array().is_some_and(|f| f.iter().any(|f| f == family))
}

#[test]
fn opening_a_file_activates_the_fonts_in_its_document_fonts_folder() {
    let family = "Document Folder Open Test";
    let dir = tempfile::tempdir().unwrap();
    let doc = dir.path().join("poster.png");
    write_png(&doc);
    std::fs::create_dir(dir.path().join("Document Fonts")).unwrap();
    std::fs::write(dir.path().join("Document Fonts").join("Folder.otf"), renamed_font(family)).unwrap();
    assert!(!installed(family));

    let r = Session::new().execute("file.openAs", json!({"path": doc})).unwrap();
    assert!(reported(&r, family), "{r}");
    assert!(installed(family), "the folder's family is usable after the open");
}

#[test]
fn a_background_open_activates_the_folder_too() {
    let family = "Document Folder Job Test";
    let dir = tempfile::tempdir().unwrap();
    let doc = dir.path().join("poster.png");
    write_png(&doc);
    std::fs::create_dir(dir.path().join("Document Fonts")).unwrap();
    std::fs::write(dir.path().join("Document Fonts").join("Folder.TTF"), renamed_font(family)).unwrap();
    assert!(!installed(family));

    let mut s = Session::new();
    let r = match s.start_open("poster.png", OpenSource::Path(doc.to_string_lossy().into_owned())).unwrap() {
        Started::Done(v) => v,
        Started::Job(id) => s.wait_job(id).unwrap(),
    };
    assert!(reported(&r, family), "{r}");
    assert!(installed(family));
}

#[test]
fn a_file_without_the_folder_reports_no_document_fonts() {
    let dir = tempfile::tempdir().unwrap();
    let doc = dir.path().join("plain.png");
    write_png(&doc);
    // A font loose beside the file is not a document font.
    std::fs::write(dir.path().join("Loose.otf"), renamed_font("Document Folder Loose Test")).unwrap();
    let r = Session::new().execute("file.openAs", json!({"path": doc})).unwrap();
    assert_eq!(r["documentFonts"], json!([]), "{r}");
    assert!(!installed("Document Folder Loose Test"));
}

/// A link in the folder that leads out of the document's own folder is not followed.
#[cfg(unix)]
#[test]
fn a_font_linked_from_outside_the_documents_folder_is_not_read() {
    let family = "Document Folder Escape Test";
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("Elsewhere.otf");
    std::fs::write(&target, renamed_font(family)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let doc = dir.path().join("poster.png");
    write_png(&doc);
    std::fs::create_dir(dir.path().join("Document Fonts")).unwrap();
    std::os::unix::fs::symlink(&target, dir.path().join("Document Fonts").join("Linked.otf")).unwrap();

    let r = Session::new().execute("file.openAs", json!({"path": doc})).unwrap();
    assert!(!reported(&r, family), "{r}");
    assert!(!installed(family));
}

/// A font that fails to load is tried again on the next open, so replacing it with a good one
/// works without restarting.
#[test]
fn a_broken_font_replaced_by_a_good_one_loads_on_the_next_open() {
    let family = "Document Folder Replaced Test";
    let dir = tempfile::tempdir().unwrap();
    let doc = dir.path().join("poster.png");
    write_png(&doc);
    std::fs::create_dir(dir.path().join("Document Fonts")).unwrap();
    let font = dir.path().join("Document Fonts").join("Replaced.otf");
    std::fs::write(&font, b"not a font").unwrap();
    let r = Session::new().execute("file.openAs", json!({"path": doc})).unwrap();
    assert!(!reported(&r, family), "{r}");

    std::fs::write(&font, renamed_font(family)).unwrap();
    let r = Session::new().execute("file.openAs", json!({"path": doc})).unwrap();
    assert!(reported(&r, family), "{r}");
    assert!(installed(family));
}

/// A font replaced under the same name gives its new family on the next open, not the one the
/// session registered from the old file.
#[test]
fn a_font_replaced_under_the_same_name_loads_on_the_next_open() {
    let (first, second) = ("Document Folder Swap A", "Document Folder Swapped Font B");
    let dir = tempfile::tempdir().unwrap();
    let doc = dir.path().join("poster.png");
    write_png(&doc);
    std::fs::create_dir(dir.path().join("Document Fonts")).unwrap();
    let font = dir.path().join("Document Fonts").join("Swapped.otf");
    std::fs::write(&font, renamed_font(first)).unwrap();
    let r = Session::new().execute("file.openAs", json!({"path": doc})).unwrap();
    assert!(reported(&r, first), "{r}");

    std::fs::write(&font, renamed_font(second)).unwrap();
    let r = Session::new().execute("file.openAs", json!({"path": doc})).unwrap();
    assert!(reported(&r, second), "{r}");
    assert!(installed(second));
}
