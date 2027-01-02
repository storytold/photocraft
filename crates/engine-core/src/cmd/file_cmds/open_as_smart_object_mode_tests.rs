//! File › Open as Smart Object: a file whose mode cannot hold layers opens in a document that can (#28385).
//!
//! Measured against the reference: Indexed (GIF, Indexed layered document) and Multichannel files give an RGB document,
//! a 1-bit Bitmap file a Grayscale 8-bit one; RGB, CMYK, Lab and Grayscale keep their mode and depth. The embedded file
//! stays as it was.

use super::*;
use photocraft_color::SampleType;

fn dir() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("photocraft-open-as-so-mode-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A 100 x 60 file in `mode` at `depth` whose Background is `rgb` (red by default), reached through `Image > Mode`.
fn write(name: &str, mode: &str, depth: u32, steps: &[(&str, Value)]) -> String {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 60, "mode": mode, "depth": depth, "background": "backgroundColor", "backgroundColor": [200.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0]})).unwrap();
    for (command, params) in steps {
        s.execute(command, params.clone()).unwrap();
    }
    let path = dir().join(name).to_string_lossy().into_owned();
    save_doc(&s.active().unwrap().doc, &path, None).unwrap();
    path
}

fn open(path: &str) -> Session {
    let mut s = crate::session();
    s.execute("edit.colorSettings", json!({"askOnMismatch": false})).unwrap();
    s.execute("file.openAsSmartObject", json!({"path": path})).unwrap();
    s
}

fn indexed() -> [(&'static str, Value); 1] {
    [("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": false}))]
}

fn check(path: &str, mode: ColorMode, depth: SampleType) {
    let bytes = std::fs::read(path).unwrap();
    let mut s = open(path);
    let st = s.active().unwrap();
    assert_eq!((st.doc.mode, st.doc.depth), (mode, depth), "{path}");
    assert!(st.doc.color_table.is_none(), "{path}: no colour table");
    assert_eq!(st.history.entries(), ["Open As Smart Object"], "{path}: one history state");
    assert_eq!(st.snapshots().first().unwrap().doc.mode, mode, "{path}: the opening snapshot");
    let layer = st.doc.layers.first().unwrap();
    let LayerContent::Smart(so) = &layer.content else { panic!("a smart object") };
    let SmartSource::Embedded { bytes: embedded, .. } = &so.source else { panic!("embedded") };
    assert_eq!(embedded.as_slice(), bytes.as_slice(), "{path}: the embedded file is unchanged");
    // New Layer works in the new document.
    s.execute("layer.new.layer", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.layers.len(), 2, "{path}: a layer was added");
}

#[test]
fn indexed_files_open_as_rgb() {
    check(&write("one.gif", "rgb", 8, &indexed()), ColorMode::Rgb, SampleType::U8);
    check(&write("one-indexed.psd", "rgb", 8, &indexed()), ColorMode::Rgb, SampleType::U8);
}

#[test]
fn indexed_colours_read_the_same() {
    let path = write("colours.psd", "rgb", 8, &indexed());
    let s = open(&path);
    let LayerContent::Smart(so) = &s.active().unwrap().doc.layers.first().unwrap().content else { panic!("a smart object") };
    let px = so.cache.as_ref().unwrap().pixel(10, 10);
    let rgb: Vec<u8> = px.iter().take(3).map(|v| (v * 255.0).round() as u8).collect();
    assert_eq!(rgb, [200, 30, 30]);
}

#[test]
fn multichannel_opens_as_rgb() {
    check(&write("multi.psd", "rgb", 8, &[("image.mode.multichannel", json!({}))]), ColorMode::Rgb, SampleType::U8);
}

#[test]
fn bitmap_opens_as_grayscale() {
    let steps = [("image.mode.grayscale", json!({})), ("image.mode.bitmap", json!({"method": "threshold"}))];
    check(&write("bitmap.psd", "rgb", 8, &steps), ColorMode::Grayscale, SampleType::U8);
}

/// Pins unchanged behaviour: modes that hold layers keep their mode and depth.
#[test]
fn other_modes_keep_mode_and_depth() {
    for (mode, depth, want, sample) in [
        ("rgb", 8, ColorMode::Rgb, SampleType::U8),
        ("rgb", 16, ColorMode::Rgb, SampleType::U16),
        ("rgb", 32, ColorMode::Rgb, SampleType::F32),
        ("cmyk", 8, ColorMode::Cmyk, SampleType::U8),
        ("lab", 8, ColorMode::Lab, SampleType::U8),
        ("grayscale", 8, ColorMode::Grayscale, SampleType::U8),
    ] {
        check(&write(&format!("keep-{mode}-{depth}.psd"), mode, depth, &[]), want, sample);
    }
}

fn smart_pixel(s: &Session) -> Vec<u8> {
    let layer = s.active().unwrap().doc.layers.first().unwrap().clone();
    let LayerContent::Smart(so) = &layer.content else { panic!("a smart object") };
    so.cache.as_ref().unwrap().pixel(10, 10).iter().take(3).map(|v| (v * 255.0).round() as u8).collect()
}

#[test]
fn a_transform_renders_an_indexed_file_the_same_and_edit_contents_keeps_its_mode() {
    let path = write("transform.gif", "rgb", 8, &indexed());
    let mut s = open(&path);
    assert_eq!(smart_pixel(&s), [200, 30, 30]);
    s.execute("edit.transform.flipHorizontal", json!({})).unwrap();
    assert_eq!(smart_pixel(&s), [200, 30, 30], "after the transform rendered it again");
    s.execute("layer.smartObjects.editContents", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Indexed, "the contents open in their own mode");
}
