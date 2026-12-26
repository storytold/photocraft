//! File › Automate › Lens Correction hands back a Grayscale 8-bit source as RGB 8-bit, as
//! Photoshop does; 16- and 32-bit Grayscale and RGB up to 16 bits keep their mode and depth
//! (#13990). A file in a mode or depth Lens Correction refuses is reported (#30206).
#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use photocraft_color::{ColorMode, SampleType};
use serde_json::json;

use super::LENS_BATCH;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pc-lens-gray-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("in")).unwrap();
    dir
}

/// Writes a 40 x 30 source in `mode` and `depth` to `<dir>/in/<file>`.
fn source(dir: &Path, file: &str, mode: &str, depth: u32) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "mode": mode, "depth": depth})).unwrap();
    let path = dir.join("in").join(file);
    crate::file_cmds::save_doc(&s.active().unwrap().doc, path.to_str().unwrap(), None).unwrap();
}

/// Runs the batch on `<dir>/in` with `format` and returns the mode and depth of `<dir>/out/<file>`.
fn run(dir: &Path, format: &str, file: &str) -> (ColorMode, SampleType) {
    let mut s = crate::session();
    let r = s.execute(LENS_BATCH, json!({"input": dir.join("in").to_str().unwrap(), "output": dir.join("out").to_str().unwrap(), "format": format})).unwrap();
    assert!(r["errors"].as_array().unwrap().is_empty(), "{r}");
    let path = dir.join("out").join(file);
    let doc = photocraft_io::import(file, &std::fs::read(&path).unwrap()).unwrap().document;
    (doc.mode, doc.depth)
}

#[test]
fn a_grayscale_8_bit_source_comes_out_rgb_8_bit_in_every_file_type() {
    for format in ["psd", "tif", "png", "jpg"] {
        let dir = temp_dir(format);
        source(&dir, "gray.psd", "grayscale", 8);
        assert_eq!(run(&dir, format, &format!("gray.{format}")), (ColorMode::Rgb, SampleType::U8), "{format}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn rgb_sources_keep_their_depth() {
    for (format, depth, sample) in [("psd", 8, SampleType::U8), ("psd", 16, SampleType::U16), ("tif", 8, SampleType::U8), ("tif", 16, SampleType::U16)] {
        let dir = temp_dir(&format!("rgb{depth}-{format}"));
        source(&dir, "rgb.psd", "rgb", depth);
        assert_eq!(run(&dir, format, &format!("rgb.{format}")), (ColorMode::Rgb, sample), "{format} {depth}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn other_modes_and_depths_keep_their_mode() {
    for (mode, depth, expected) in [("grayscale", 16, (ColorMode::Grayscale, SampleType::U16)), ("grayscale", 32, (ColorMode::Grayscale, SampleType::F32))] {
        let dir = temp_dir(&format!("{mode}{depth}"));
        source(&dir, "src.psd", mode, depth);
        assert_eq!(run(&dir, "psd", "src.psd"), expected, "{mode} {depth}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The batch runs `filter.lensCorrection` on each file, so a file in a mode or depth that command refuses (#30206) is
/// reported and not written, and the other files are still corrected.
#[test]
fn files_in_refused_modes_are_reported_and_the_others_are_corrected() {
    let dir = temp_dir("refused");
    let refused = [("cmyk", 8, "CMYK"), ("lab", 8, "Lab"), ("rgb", 32, "32-bit")];
    for (mode, depth, _) in refused {
        source(&dir, &format!("{mode}{depth}.psd"), mode, depth);
    }
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "mode": "rgb", "depth": 8})).unwrap();
    s.edit("paint", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surf.fill_rect(photocraft_geom::Rect::new(0, 0, 10, 10), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    crate::file_cmds::save_doc(&s.active().unwrap().doc, dir.join("in").join("ok.psd").to_str().unwrap(), None).unwrap();

    let r = crate::session()
        .execute(LENS_BATCH, json!({"input": dir.join("in").to_str().unwrap(), "output": dir.join("out").to_str().unwrap(), "format": "psd", "distortion": 60}))
        .unwrap();
    let errors = r["errors"].as_array().unwrap();
    assert_eq!(errors.len(), refused.len(), "{r}");
    for (mode, depth, word) in refused {
        let file = format!("{mode}{depth}.psd");
        let error = errors.iter().find(|e| e["file"].as_str().unwrap().ends_with(&file)).unwrap_or_else(|| panic!("{file}: {r}"));
        assert!(error["error"].as_str().unwrap().contains(word), "{file}: {r}");
        assert!(!dir.join("out").join(&file).exists(), "{file}");
    }
    let pixels = |folder: &str| {
        let doc = photocraft_io::import("ok.psd", &std::fs::read(dir.join(folder).join("ok.psd")).unwrap()).unwrap().document;
        let surf = doc.layers[0].surface().unwrap();
        (0..30).flat_map(|y| (0..40).map(move |x| (x, y))).map(|(x, y)| surf.rgba(x, y)).collect::<Vec<_>>()
    };
    assert!(pixels("in") != pixels("out"), "the RGB 8-bit file is corrected");
    let _ = std::fs::remove_dir_all(&dir);
}
