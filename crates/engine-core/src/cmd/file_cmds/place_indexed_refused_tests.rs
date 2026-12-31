//! #19764: File › Place Embedded, Place Linked and a place of a file's bytes (a canvas drop, the
//! headless place) are refused in an Indexed Color document, as measured in the reference
//! application: no new layer, no history state, and the refusal says why. RGB, Grayscale, CMYK and
//! Lab documents keep placing.

use super::*;

/// A grey `w` × `h` PNG.
fn png(w: u32, h: u32) -> Vec<u8> {
    let img = photocraft_codecs::Image::from_u8(w, h, photocraft_codecs::ChannelLayout::Rgb, vec![128; (w * h * 3) as usize]).unwrap();
    photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap()
}

/// That PNG written to a fresh folder, for the commands that read a path.
fn png_file(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("photocraft-place-indexed-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("src.png");
    std::fs::write(&path, png(40, 30)).unwrap();
    path
}

/// An Indexed Color document with only its Background.
fn indexed() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "forced": "none"})).unwrap();
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Indexed, "the setup made an Indexed Color document");
    s
}

/// Runs `f`, which must fail naming Indexed Color, and checks it left the document and its
/// History as they were.
fn refused(s: &mut Session, what: &str, f: impl FnOnce(&mut Session) -> Result<Value>) {
    let doc = Arc::clone(&s.active().unwrap().doc);
    let history = s.active().unwrap().history.entries();
    let err = f(s).expect_err(what).to_string();
    assert!(err.contains("Indexed Color"), "{what}: the refusal says why, got {err:?}");
    assert!(Arc::ptr_eq(&doc, &s.active().unwrap().doc), "{what}: the document changed");
    assert_eq!(s.active().unwrap().history.entries(), history, "{what}: History changed");
}

#[test]
fn place_embedded_and_linked_are_refused_in_an_indexed_document() {
    let path = png_file("cmds");
    let mut s = indexed();
    for cmd in ["file.placeEmbedded", "file.placeLinked"] {
        refused(&mut s, cmd, |s| s.execute(cmd, json!({"path": path.to_string_lossy()})));
    }
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// A dropped file's bytes, inline and as the background job the window starts.
#[test]
fn placing_bytes_is_refused_in_an_indexed_document() {
    let mut s = indexed();
    refused(&mut s, "place_bytes", |s| place_bytes(s, "src.png", png(40, 30), None, &json!({})));
    refused(&mut s, "start_place_bytes", |s| s.start_place_bytes("src.png", png(40, 30), None, json!({})).map(|_| Value::Null));
}

#[test]
fn other_modes_and_depths_keep_placing() {
    let path = png_file("others");
    for (mode, depths) in [("rgb", &[8, 16, 32][..]), ("grayscale", &[8, 16, 32]), ("cmyk", &[8, 16]), ("lab", &[8, 16])] {
        for &depth in depths {
            for cmd in ["file.placeEmbedded", "file.placeLinked"] {
                let mut s = crate::session();
                s.execute("file.new", json!({"width": 200, "height": 100, "mode": mode, "depth": depth, "background": "white"})).unwrap();
                let layers = s.active().unwrap().doc.layer_count();
                s.execute(cmd, json!({"path": path.to_string_lossy()})).unwrap_or_else(|e| panic!("{mode} {depth}-bit {cmd}: {e}"));
                assert!(s.active().unwrap().doc.layer_count() > layers, "{mode} {depth}-bit {cmd}: a layer was placed");
            }
        }
    }
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}
