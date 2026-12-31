//! #29377: Raw Options' Retain When Saving as `file.openAs`'s `retain`. With a header above 0 the
//! document keeps the header's bytes, and `file.saveACopy` to a `.raw` path writes them back,
//! unchanged, in front of the pixels.

use super::*;

/// The measured file: 100 header bytes, all 255, then 64 pixel bytes 0, 4, 8, ... 252.
fn measured_file() -> Vec<u8> {
    let mut bytes = vec![255u8; 100];
    bytes.extend((0..64u32).map(|i| (i * 4) as u8));
    bytes
}

/// A fresh folder holding `bytes` as `measured.bin`; returns the folder and the file's path.
fn folder_with(case: &str, bytes: &[u8]) -> (String, String) {
    let dir = std::env::temp_dir().join(format!("photocraft-raw-retain-{}-{case}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dir.to_string_lossy().into_owned();
    let path = join(&dir, "measured.bin");
    std::fs::write(&path, bytes).unwrap();
    (dir, path)
}

/// Open As: 8 × 8, one channel, 8 bits, Header Size 100, with `extra` fields on top.
fn open_measured(s: &mut Session, path: &str, extra: Value) -> Result<Value> {
    let mut p = json!({"path": path, "as": "raw", "width": 8, "height": 8, "channels": 1, "depth": 8, "header": 100});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    s.execute("file.openAs", p)
}

#[test]
fn opened_with_retain_the_164_byte_file_saves_back_to_164_identical_bytes() {
    let file = measured_file();
    assert_eq!(file.len(), 164);
    let (dir, path) = folder_with("ticked", &file);
    let mut s = crate::session();
    open_measured(&mut s, &path, json!({"retain": true})).unwrap();
    let out = join(&dir, "copy.raw");
    s.execute("file.saveACopy", json!({"path": out})).unwrap();
    let saved = std::fs::read(&out).unwrap();
    assert_eq!(saved, file);
    assert_eq!((saved[0], saved[100], saved[101]), (255, 0, 4));
}

#[test]
fn opened_without_retain_it_saves_back_to_exactly_its_last_64_bytes() {
    let file = measured_file();
    for (case, extra) in [("unticked", json!({"retain": false})), ("absent", json!({}))] {
        let (dir, path) = folder_with(case, &file);
        let mut s = crate::session();
        open_measured(&mut s, &path, extra).unwrap();
        assert!(s.active().unwrap().raw_header.is_none(), "{case}");
        let out = join(&dir, "copy.raw");
        s.execute("file.saveACopy", json!({"path": out})).unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), file[100..], "{case}");
    }
}

#[test]
fn after_an_edit_the_kept_header_is_written_unchanged_followed_by_the_new_pixels() {
    // A header that is not all one value, to see every byte kept in its place.
    let mut file = measured_file();
    for (i, b) in file[..100].iter_mut().enumerate() {
        *b = (i as u8).wrapping_mul(7);
    }
    let (dir, path) = folder_with("edited", &file);
    let mut s = crate::session();
    open_measured(&mut s, &path, json!({"retain": true})).unwrap();
    s.execute("image.imageRotation.180", json!({})).unwrap();
    let out = join(&dir, "copy.raw");
    s.execute("file.saveACopy", json!({"path": out})).unwrap();
    let saved = std::fs::read(&out).unwrap();
    assert_eq!(saved.len(), 164);
    assert_eq!(saved[..100], file[..100], "the header as it was in the file");
    let turned: Vec<u8> = file[100..].iter().rev().copied().collect();
    assert_eq!(saved[100..], turned[..], "the pixels turned by 180 degrees");
}

#[test]
fn with_a_header_of_0_retain_has_no_effect() {
    let pixels = &measured_file()[100..];
    let (dir, path) = folder_with("no-header", pixels);
    let mut s = crate::session();
    s.execute("file.openAs", json!({"path": path, "as": "raw", "width": 8, "height": 8, "header": 0, "retain": true})).unwrap();
    assert!(s.active().unwrap().raw_header.is_none());
    let out = join(&dir, "copy.raw");
    s.execute("file.saveACopy", json!({"path": out})).unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), pixels);
}

#[test]
fn retain_must_be_true_or_false_and_alone_it_still_needs_a_size() {
    let (_, path) = folder_with("bad", &measured_file());
    let mut s = crate::session();
    let err = open_measured(&mut s, &path, json!({"retain": "yes"})).unwrap_err().to_string();
    assert!(err.contains("retain"), "{err}");
    // `retain` is a Raw Options field: with it the file is read as raw pixels, which need a size.
    let err = s.execute("file.openAs", json!({"path": path, "as": "raw", "retain": true})).unwrap_err().to_string();
    assert!(err.contains("width"), "{err}");
    assert_eq!(s.documents().len(), 0);
}

#[test]
fn a_header_size_named_on_top_of_a_kept_header_is_refused_and_nothing_is_written() {
    let (dir, path) = folder_with("both", &measured_file());
    let mut s = crate::session();
    open_measured(&mut s, &path, json!({"retain": true})).unwrap();
    let out = join(&dir, "copy.raw");
    let err = s.execute("file.saveACopy", json!({"path": out, "rawHeader": 12})).unwrap_err().to_string();
    assert!(err.contains("100-byte header") && err.contains("rawHeader"), "{err}");
    assert!(!std::path::Path::new(&out).exists());
}

/// Unchanged by this item: the document opened from raw pixels has no file of its own, so Save
/// asks for a name and never writes over the source; the kept header does not change that.
#[test]
fn the_document_keeps_no_path_so_save_never_writes_over_the_source() {
    let file = measured_file();
    let (dir, path) = folder_with("source", &file);
    let mut s = crate::session();
    open_measured(&mut s, &path, json!({"retain": true})).unwrap();
    let st = s.active().unwrap();
    assert!(st.path.is_none() && st.source_read_only);
    s.execute("file.saveACopy", json!({"path": join(&dir, "copy.raw")})).unwrap();
    assert!(s.active().unwrap().path.is_none(), "a copy gives the document no file either");
    assert_eq!(std::fs::read(&path).unwrap(), file, "the source is untouched");
}
