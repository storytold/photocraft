//! Load Files into Stack reads the files it is given, not the active document: a document whose
//! scratch tiles can't be read doesn't keep other files from loading.
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Layer};
use photocraft_engine::Session;
use photocraft_geom::{Rect, Size, TileCoord};
use photocraft_raster::spill;
use serde_json::json;
use std::io::{Read, Seek, SeekFrom, Write};

#[test]
fn a_stack_loads_beside_a_document_with_unreadable_scratch_tiles() {
    photocraft_raster::spill::use_test_volume_space();
    let _scratch = crate::lock(&crate::PROCESS);
    let root = std::env::temp_dir().join(format!("photocraft-load-stack-scratch-{}", std::process::id()));
    let scratch = root.join("scratch");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let mut session = Session::new();
    session.edit_prefs(|p| {
        p.scratch_disks.disks = vec![photocraft_engine::prefs::ScratchDisk { path: scratch.to_string_lossy().into(), enabled: true }];
        p.performance.memory_usage_mb = 1;
    });
    let paths = [("a.png", "#ff0000"), ("b.png", "#0000ff")].map(|(name, color)| {
        let path = root.join(name).to_string_lossy().into_owned();
        session.execute("file.new", json!({"width": 12, "height": 8, "background": color})).unwrap();
        session.execute("file.saveACopy", json!({"path": path})).unwrap();
        session.execute("file.close", json!({"force": true})).unwrap();
        path
    });
    let mut doc = Document::new("Unrelated", Size::new(2048, 256), ColorMode::Rgb, SampleType::U8);
    let mut pixels = Layer::raster("Pixels", PixelFormat::RGBA8);
    for i in 0..8 {
        let mut bytes = pixels.surface_mut().unwrap().tile_mut(TileCoord::new(i, 0)).bytes_mut();
        for (j, b) in bytes.iter_mut().enumerate() {
            *b = (j as u32).wrapping_mul(17).wrapping_add(i as u32 * 43) as u8;
        }
    }
    doc.layers.push(pixels);
    session.add_document(doc, None);
    // Force every tile to disk, then damage only this test's scratch file, as
    // `artboard_export_scratch` does (see there for why the budget is set again until it holds).
    for _ in 0..20 {
        spill::configure(Some(&scratch), 1).unwrap();
        spill::settle();
        if spill::stats().resident_bytes == 0 {
            break;
        }
    }
    assert_eq!(spill::stats().resident_bytes, 0);
    let mut file = spill::scratch_handle_for_tests().unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    let mut good = Vec::new();
    file.read_to_end(&mut good).unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&vec![0; good.len()]).unwrap();
    file.sync_all().unwrap();
    let open = &session.active().unwrap().doc;
    open.layers[0].surface().unwrap().rgba(300, 5);
    assert!(open.scratch_health().is_err(), "a read of the open document has failed");

    let result = session.execute("file.scripts.loadFilesIntoStack", json!({"paths": paths})).unwrap();
    assert_eq!(result["layers"], json!(2));
    let top = photocraft_compose::render(&session.active().unwrap().doc, Rect::new(1, 1, 2, 2)).px[0];
    assert!(top[0] > 0.9 && top[2] < 0.1, "the first file is on top: {top:?}");

    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&good).unwrap();
    file.sync_all().unwrap();
    drop((session, file));
    spill::configure(None, 0).unwrap();
    let _ = std::fs::remove_dir_all(root);
}
