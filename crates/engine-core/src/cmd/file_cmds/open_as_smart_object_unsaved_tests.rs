//! File › Open as Smart Object… makes a document that no file holds yet (#28390): it reads as unsaved, so closing it asks
//! and crash recovery keeps it.

use super::*;

fn tmp(name: &str) -> String {
    let d = std::env::temp_dir().join(format!("photocraft-open-as-so-unsaved-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d.to_string_lossy().into_owned()
}

fn write_png(dir: &str) -> String {
    let img = photocraft_codecs::Image::from_u8(8, 6, photocraft_codecs::ChannelLayout::Rgb, vec![90; 8 * 6 * 3]).unwrap();
    let path = join(dir, "small.png");
    std::fs::write(&path, photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap()).unwrap();
    path
}

#[test]
fn a_document_opened_as_a_smart_object_is_unsaved_until_it_is_saved() {
    let dir = tmp("save");
    let mut s = crate::session();
    s.execute("file.openAsSmartObject", json!({"path": write_png(&dir)})).unwrap();
    assert!(s.active().unwrap().is_dirty(), "no file holds this document");
    let refused = s.execute("file.close", json!({"save": "ask"})).unwrap_err().to_string();
    assert!(refused.contains("unsaved changes"), "{refused}");
    assert_eq!(s.documents().len(), 1, "still open");
    // Being unsaved is not an edit: nothing to undo, and the history is still the one state.
    let st = s.active().unwrap();
    assert!(!st.history.can_undo());
    assert_eq!(st.history.entries(), ["Open As Smart Object"]);

    // What the shell reports once it has written the file.
    s.saved_to(join(&dir, "small-1.psd"));
    assert!(!s.active().unwrap().is_dirty(), "saved");
    s.execute("file.close", json!({"save": "ask"})).unwrap();
    assert!(s.documents().is_empty());
}

/// The profile and damaged-data prompts admit the document they held through the same function.
#[test]
fn a_document_held_for_a_prompt_is_unsaved_once_it_is_admitted() {
    let mut s = crate::session();
    let doc = Document::new("small", photocraft_geom::Size::new(8, 6), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8);
    let index = admit_as_smart_object(&mut s, doc);
    assert!(s.documents()[index].is_dirty());
}

#[test]
fn a_file_opened_as_itself_still_counts_as_saved() {
    let dir = tmp("open");
    let mut s = crate::session();
    s.execute("file.openAs", json!({"path": write_png(&dir)})).unwrap();
    assert!(!s.active().unwrap().is_dirty());
    s.execute("file.close", json!({"save": "ask"})).unwrap();
}
