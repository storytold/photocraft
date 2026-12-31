//! #31049: `file.saveACopy` to a `.raw` path writes headerless raw pixels without a dialog, with
//! the header size (`rawHeader`) and the channel order (`rawInterleaved`) as parameters.

use super::*;

/// A fresh folder, removed when the guard is dropped, and its path.
fn folder() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_string_lossy().into_owned();
    (dir, path)
}

/// A session whose document is `w` × `h` px in `mode` at `depth` bits, filled with `color`.
fn filled(w: u32, h: u32, mode: &str, depth: u32, color: [f32; 3]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h, "mode": mode, "depth": depth, "background": "backgroundColor", "backgroundColor": color})).unwrap();
    s
}

/// The measured document: 64 × 48 px, RGB at 8 bits; filled with a colour whose channels differ.
fn rgb() -> Session {
    filled(64, 48, "rgb", 8, [1.0, 0.0, 0.0])
}

/// A save that must fail and leave no file: returns the error's text.
fn refused(s: &mut Session, out: &str, extra: Value) -> String {
    let mut p = json!({"path": out});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    let err = s.execute("file.saveACopy", p).expect_err("the copy was written").to_string();
    assert!(!std::path::Path::new(out).exists(), "{err}");
    err
}

#[test]
fn the_measured_rgb_document_with_a_32768_byte_header_is_41984_bytes() {
    let (_keep, dir) = folder();
    let mut s = rgb();
    let out = join(&dir, "copy.raw");
    s.execute("file.saveACopy", json!({"path": out, "rawHeader": 32768, "rawInterleaved": true})).unwrap();
    let bytes = std::fs::read(&out).unwrap();
    assert_eq!(bytes.len(), 41984);
    assert!(bytes[32768..].chunks(3).all(|px| px == [255, 0, 0]), "9216 bytes of interleaved R, G, B");
}

#[test]
fn an_rgb_document_writes_9216_bytes_plus_the_header_in_both_orders() {
    let (_keep, dir) = folder();
    let mut s = rgb();
    for header in [0usize, 100] {
        let interleaved = join(&dir, &format!("interleaved-{header}.raw"));
        // Interleaved Order is the default, as in the dialog.
        s.execute("file.saveACopy", json!({"path": interleaved, "rawHeader": header})).unwrap();
        let bytes = std::fs::read(&interleaved).unwrap();
        assert_eq!(bytes.len(), 9216 + header);
        assert!(bytes[..header].iter().all(|b| *b == 0));
        assert!(bytes[header..].chunks(3).all(|px| px == [255, 0, 0]), "R, G, B per pixel");

        let planar = join(&dir, &format!("planar-{header}.raw"));
        s.execute("file.saveACopy", json!({"path": planar, "rawHeader": header, "rawInterleaved": false})).unwrap();
        let bytes = std::fs::read(&planar).unwrap();
        assert_eq!(bytes.len(), 9216 + header);
        let (r, rest) = bytes[header..].split_at(3072);
        assert!(r.iter().all(|v| *v == 255) && rest.iter().all(|v| *v == 0), "all R, then all G, then all B");
    }
}

#[test]
fn a_grayscale_document_comes_back_exactly_through_open_as_with_the_same_size_and_header() {
    let (_keep, dir) = folder();
    // 100 header bytes and 64 distinct gray values, opened as a Grayscale document at 8 bits.
    let pixels: Vec<u8> = (0..64u32).map(|i| (i * 4) as u8).collect();
    let source = join(&dir, "source.bin");
    std::fs::write(&source, &pixels).unwrap();
    let mut s = crate::session();
    s.execute("file.openAs", json!({"path": source, "as": "raw", "width": 16, "height": 4})).unwrap();
    for header in [0u64, 100] {
        let out = join(&dir, &format!("copy-{header}.raw"));
        s.execute("file.saveACopy", json!({"path": out, "rawHeader": header})).unwrap();
        let bytes = std::fs::read(&out).unwrap();
        assert_eq!(bytes.len() as u64, header + 64);
        let mut back = crate::session();
        back.execute("file.openAs", json!({"path": out, "as": "raw", "width": 16, "height": 4, "header": header})).unwrap();
        let doc = &back.active().unwrap().doc;
        assert_eq!((doc.size.width, doc.size.height, doc.mode, doc.depth), (16, 4, photocraft_color::ColorMode::Grayscale, photocraft_doc::SampleType::U8));
        let surface = doc.layers[0].surface().unwrap();
        let read: Vec<u8> = (0..4).flat_map(|y| (0..16).map(move |x| (x, y))).map(|(x, y)| (surface.pixel(x, y)[0] * 255.0).round() as u8).collect();
        assert_eq!(read, pixels, "header {header}");
    }
}

#[test]
fn a_header_outside_0_to_32768_or_a_wrong_type_is_refused_with_the_range() {
    let (_keep, dir) = folder();
    let mut s = rgb();
    let out = join(&dir, "copy.raw");
    for header in [json!(32769), json!(99999999), json!(-1), json!(1.5), json!("12")] {
        let err = refused(&mut s, &out, json!({"rawHeader": header}));
        assert!(err.contains("rawHeader") && err.contains("0 to 32768"), "{header}: {err}");
    }
    let err = refused(&mut s, &out, json!({"rawInterleaved": "planar"}));
    assert!(err.contains("rawInterleaved"), "{err}");
}

/// What the measurement did not cover is refused with a message, and no file is written: 16 and
/// 32 bits (the byte order), the other modes, alpha channels and transparency.
#[test]
fn documents_the_writer_cannot_hold_yet_are_refused_and_no_file_is_written() {
    let (_keep, dir) = folder();
    let out = join(&dir, "copy.raw");
    for (mode, depth, expect) in
        [("rgb", 16, "8 bits"), ("grayscale", 16, "8 bits"), ("rgb", 32, "8 bits"), ("cmyk", 8, "Grayscale and RGB"), ("lab", 8, "Grayscale and RGB")]
    {
        let mut s = filled(8, 8, mode, depth, [1.0, 0.0, 0.0]);
        let err = refused(&mut s, &out, json!({}));
        assert!(err.contains("raw pixels can't hold this document yet") && err.contains(expect), "{mode}/{depth}: {err}");
    }
    let mut with_alpha = rgb();
    with_alpha.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    let err = refused(&mut with_alpha, &out, json!({}));
    assert!(err.contains("alpha and spot channels"), "{err}");
    let mut transparent = crate::session();
    transparent.execute("file.new", json!({"width": 8, "height": 8, "background": "transparent"})).unwrap();
    let err = refused(&mut transparent, &out, json!({}));
    assert!(err.contains("transparent pixels"), "{err}");
}

/// The 8-bit documents the writer holds, beside the 16-bit ones it refuses.
#[test]
fn grayscale_and_rgb_at_8_bits_are_written() {
    let (_keep, dir) = folder();
    for (mode, bytes_per_pixel) in [("grayscale", 1usize), ("rgb", 3)] {
        let mut s = filled(8, 8, mode, 8, [1.0, 1.0, 1.0]);
        let out = join(&dir, &format!("{mode}.raw"));
        s.execute("file.saveACopy", json!({"path": out})).unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), vec![255u8; 64 * bytes_per_pixel], "{mode}");
    }
}

/// A recorded Save a Copy names a folder and an extension instead of a path.
#[test]
fn a_folder_and_the_raw_extension_write_the_documents_own_name() {
    let (_keep, dir) = folder();
    let mut s = filled(4, 4, "grayscale", 8, [0.0, 0.0, 0.0]);
    let saved = s.execute("file.saveACopy", json!({"folder": dir, "extension": "raw", "rawHeader": 3})).unwrap();
    let path = saved["path"].as_str().unwrap();
    assert!(path.ends_with(".raw"), "{path}");
    assert_eq!(std::fs::read(path).unwrap(), vec![0u8; 3 + 16]);
}

/// The two parameters change nothing for another format.
#[test]
fn the_raw_parameters_leave_other_formats_alone() {
    let (_keep, dir) = folder();
    let mut s = rgb();
    let plain = join(&dir, "plain.png");
    let with = join(&dir, "with.png");
    s.execute("file.saveACopy", json!({"path": plain})).unwrap();
    s.execute("file.saveACopy", json!({"path": with, "rawHeader": 16, "rawInterleaved": false})).unwrap();
    assert_eq!(std::fs::read(&plain).unwrap(), std::fs::read(&with).unwrap());
}

/// The type is read from the file name, in any case, not from a folder that happens to be named like it.
#[test]
fn the_raw_type_is_the_file_names_extension() {
    for (path, raw) in
        [("a/copy.raw", true), ("copy.RAW", true), ("C:\\out\\copy.Raw", true), ("/tmp/v1.0/raw", false), ("raw", false), ("copy.raw.png", false)]
    {
        assert_eq!(is_raw_pixels_path(path), raw, "{path}");
    }
    let (_keep, dir) = folder();
    let inside = join(&dir, "v1.0");
    std::fs::create_dir_all(&inside).unwrap();
    let out = join(&inside, "raw");
    let mut s = rgb();
    let err = refused(&mut s, &out, json!({}));
    assert!(err.contains("unknown file format"), "{err}");
}
