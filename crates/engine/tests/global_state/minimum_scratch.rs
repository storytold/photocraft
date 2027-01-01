//! Minimum on a painted layer whose only tile cannot be read back from the scratch file reports the storage failure,
//! not an empty layer, and leaves the document and its history alone (#30898).
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Layer};
use photocraft_engine::Session;
use photocraft_engine::filters::MINIMUM_EMPTY;
use photocraft_geom::{Rect, Size};
use photocraft_raster::spill;
use serde_json::json;
use std::io::{Read, Seek, SeekFrom, Write};

#[test]
fn an_unreadable_tile_is_a_storage_error_not_an_empty_layer() {
    spill::use_test_volume_space();
    let _scratch = crate::lock(&crate::PROCESS);
    let dir = std::env::temp_dir().join(format!("photocraft-engine-minimum-scratch-{}", std::process::id()));
    let mut session = Session::new();
    let mut doc = Document::new("Painted", Size::new(100, 100), ColorMode::Rgb, SampleType::U8);
    let mut layer = Layer::raster("Pixels", PixelFormat::RGBA8);
    let id = layer.id;
    layer.surface_mut().unwrap().fill_rect(Rect::new(10, 10, 60, 60), &[0.9, 0.2, 0.1, 1.0]);
    doc.layers.push(layer);
    session.add_document(doc, None);
    session.select_layer(id).unwrap();

    // Put the layer's only tile out in the scratch file and damage it.
    spill::configure_for_tests(&dir, 1).unwrap();
    spill::settle();
    assert_eq!(spill::stats().resident_bytes, 0, "the tile is out in the scratch file");
    let mut file = spill::scratch_handle_for_tests().unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    let mut good = Vec::new();
    file.read_to_end(&mut good).unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&vec![0; good.len()]).unwrap();
    file.sync_all().unwrap();

    let before = session.active().unwrap().doc.clone();
    let steps = session.active().unwrap().history.past_len();
    let error = session.execute("filter.other.minimum", json!({"radius": 1})).expect_err("the pixels cannot be read").to_string();
    assert!(!error.ends_with(MINIMUM_EMPTY), "the layer is painted, not empty: {error}");
    assert!(error.contains("scratch"), "the storage failure is the reason: {error}");
    let state = session.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&state.doc, &before), "the document is as it was");
    assert_eq!(state.history.past_len(), steps, "no history step");

    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&good).unwrap();
    file.sync_all().unwrap();
    drop((session, file));
    spill::configure(None, 0).unwrap();
    let _ = std::fs::remove_dir_all(dir);
}
