//! A Photomerge result is named "Untitled_Panorama-N", N being the first number no open
//! document uses (#14093).

#![cfg(not(target_arch = "wasm32"))]

use super::*;

#[test]
fn a_panorama_takes_the_first_number_no_open_document_uses() {
    let blank = |name: &str| Document::new(name, Size::new(8, 8), ColorMode::Rgb, SampleType::U8);
    let dir = tempfile::tempdir().unwrap();
    // Too small to align, which the name does not depend on.
    let paths = ["a.png", "b.png"].map(|file| {
        let path = dir.path().join(file);
        std::fs::write(&path, photocraft_io::export(&blank(file), file, &Default::default()).unwrap().bytes).unwrap();
        path.to_string_lossy().into_owned()
    });
    let mut s = crate::session();
    s.add_document(blank("Untitled_Panorama-2"), None);
    // The free number below the taken one first, then the one after it.
    for name in ["Untitled_Panorama-1", "Untitled_Panorama-3"] {
        s.execute("file.automate.photomerge", json!({"paths": paths})).unwrap();
        assert_eq!(s.active().unwrap().doc.name, name);
    }
}
