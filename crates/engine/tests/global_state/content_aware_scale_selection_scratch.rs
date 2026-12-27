//! Content-Aware Scale's selection follows the scaled box while another document has an
//! unreadable scratch tile (#30949).
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Layer};
use photocraft_engine::Session;
use photocraft_geom::{Rect, Size};
use photocraft_raster::{Surface, spill};
use serde_json::json;
use std::io::{Read, Seek, SeekFrom, Write};

#[test]
fn the_selection_follows_the_scaled_box_beside_an_unreadable_document() {
    spill::use_test_volume_space();
    let _scratch = crate::lock(&crate::PROCESS);
    let dir = std::env::temp_dir().join(format!("photocraft-engine-cas-selection-scratch-{}", std::process::id()));
    let mut broken = Surface::new(PixelFormat::RGBA8);
    broken.fill_rect(Rect::new(0, 0, 256, 256), &[0.9, 0.2, 0.1, 1.0]);
    let mut session = Session::new();
    let mut doc = Document::new("Healthy", Size::new(200, 100), ColorMode::Rgb, SampleType::U8);
    let mut layer = Layer::raster("Pixels", PixelFormat::RGBA8);
    let id = layer.id;
    layer.surface_mut().unwrap().fill_rect(doc.bounds(), &[0.0, 0.0, 1.0, 1.0]);
    doc.layers.push(layer);
    session.add_document(doc, None);
    session.select_layer(id).unwrap();
    // One selection from before the failure, one made during it.
    session.execute("select.rect", json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap();

    // Make a tile outside the document unreadable.
    spill::configure_for_tests(&dir, 1).unwrap();
    spill::settle();
    assert_eq!(spill::stats().resident_bytes, 0);
    let mut file = spill::scratch_handle_for_tests().unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    let mut good = Vec::new();
    file.read_to_end(&mut good).unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&vec![0; good.len()]).unwrap();
    file.sync_all().unwrap();
    // Only this tile is read while the file is damaged.
    assert!(broken.tiles().all(|(_, tile)| tile.try_bytes().is_err()));
    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&good).unwrap();
    file.sync_all().unwrap();
    assert!(spill::check_integrity().is_err(), "the failure stays until the tile is read again");

    let bounds = |s: &Session| s.active().unwrap().doc.selection.as_ref().map(|m| m.content_bounds());
    let scale = |s: &mut Session, x: i32| s.execute("edit.contentAwareScale", json!({"scaleX": 50, "x": x})).unwrap();
    scale(&mut session, 25);
    assert_eq!(bounds(&session), Some(Rect::new(25, 0, 75, 100)));
    // The replacement is itself a rectangle that follows the next scale.
    scale(&mut session, 100);
    assert_eq!(bounds(&session), Some(Rect::new(100, 0, 125, 100)));
    session.execute("select.rect", json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap();
    scale(&mut session, 50);
    assert_eq!(bounds(&session), Some(Rect::new(50, 0, 100, 100)));
    assert!(spill::check_integrity().is_err(), "the other tile was unreadable throughout");

    for (_, tile) in broken.tiles() {
        tile.try_bytes().unwrap();
    }
    assert!(spill::check_integrity().is_ok());
    drop((session, broken, file));
    spill::configure(None, 0).unwrap();
    let _ = std::fs::remove_dir_all(dir);
}
