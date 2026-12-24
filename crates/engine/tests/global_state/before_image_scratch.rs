//! The "before" of a compare view is not made from scratch tiles that failed to read (#28251): its new tiles would hold
//! their placeholder pixels as real ones, also after the scratch disk reads again.

use std::io::{Read, Seek, SeekFrom, Write};

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Layer};
use photocraft_geom::{Rect, Size};
use photocraft_raster::spill;
use serde_json::json;

#[test]
fn before_is_refused_while_its_pixels_are_unreadable_and_right_afterwards() {
    spill::use_test_volume_space();
    let _scratch = crate::lock(&crate::PROCESS);
    let dir = std::env::temp_dir().join(format!("photocraft-before-image-scratch-{}", std::process::id()));
    let mut doc = Document::new("Before", Size::new(300, 200), ColorMode::Rgb, SampleType::U8);
    let mut layer = Layer::raster("Pixels", PixelFormat::RGBA8);
    layer.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 300, 200), &[1.0, 0.0, 0.0, 1.0]);
    doc.layers.push(layer);
    // One whose canvas stays as it was opened: its "before" is the opened document itself.
    let mut unchanged = photocraft_engine::Session::new();
    unchanged.add_document(doc.clone(), None);
    let mut s = photocraft_engine::Session::new();
    s.add_document(doc, None);
    s.execute("image.canvasSize", json!({"width": 260, "height": 180})).unwrap();

    spill::configure_for_tests(&dir, 1).unwrap();
    spill::settle();
    assert_eq!(spill::stats().resident_bytes, 0, "every tile is on the scratch disk");
    let mut file = spill::scratch_handle_for_tests().unwrap();
    let mut good = Vec::new();
    file.seek(SeekFrom::Start(0)).unwrap();
    file.read_to_end(&mut good).unwrap();
    let mut write = |bytes: &[u8]| {
        file.seek(SeekFrom::Start(0)).unwrap();
        file.write_all(bytes).unwrap();
        file.sync_all().unwrap();
    };
    write(&vec![0; good.len()]);
    let st = s.active().unwrap();
    assert!(s.before_image().is_err(), "the reads fail while it is made");
    assert!(s.before_image().is_err(), "and nothing was kept");
    assert!(unchanged.before_image().is_err(), "the opened document itself is as unreadable");

    write(&good);
    for doc in [st.opened_document(), &st.doc] {
        for (_, tile) in doc.layers[0].surface().unwrap().tiles() {
            tile.try_bytes().unwrap();
        }
    }
    assert!(unchanged.before_image().is_ok());
    let before = s.before_image().unwrap();
    let pixel = photocraft_compose::render(&before, Rect::from_xywh(100, 100, 1, 1)).px[0];
    assert_eq!(pixel, [1.0, 0.0, 0.0, 1.0]);
    drop((before, s, unchanged, file));
    spill::configure(None, 0).unwrap();
    let _ = std::fs::remove_dir_all(dir);
}
