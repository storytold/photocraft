//! `document.before` never shows zeros for a scratch tile that can't be read: the Background it rebuilds from such a
//! tile has no failed tile of its own, so a second try must look at the opened document.
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, LayerContent};
use photocraft_engine::Session;
use photocraft_geom::{Size, TileCoord};
use photocraft_raster::{Surface, spill};
use serde_json::json;
use std::io::{Read, Seek, SeekFrom, Write};

#[test]
fn before_refuses_unreadable_scratch_tiles_again_on_a_retry() {
    photocraft_raster::spill::use_test_volume_space();
    let _scratch = crate::lock(&crate::PROCESS);
    let root = std::env::temp_dir().join(format!("photocraft-before-scratch-{}", std::process::id()));
    let scratch = root.join("scratch");
    let _ = std::fs::remove_dir_all(&root);
    let mut session = Session::new();
    session.edit_prefs(|p| {
        p.scratch_disks.disks = vec![photocraft_engine::prefs::ScratchDisk { path: scratch.to_string_lossy().into(), enabled: true }];
        p.performance.memory_usage_mb = 1;
    });
    assert!(spill::enabled());
    // A Background without alpha, which "before" rebuilds as a layer with one.
    let mut doc = Document::with_background("Scratch before", Size::new(2048, 256), ColorMode::Rgb, SampleType::U8, photocraft_doc::Color::WHITE);
    let mut pixels = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    for i in 0..8 {
        let mut bytes = pixels.tile_mut(TileCoord::new(i, 0)).bytes_mut();
        for (j, b) in bytes.iter_mut().enumerate() {
            *b = (j as u32).wrapping_mul(17).wrapping_add(i as u32 * 43) as u8;
        }
    }
    let Some(LayerContent::Raster(surface)) = doc.layers.iter_mut().next().map(|l| &mut l.content) else { panic!("no Background") };
    *surface = pixels;
    session.add_document(doc, None);
    session.execute("image.imageRotation.180", json!({})).unwrap();

    // Force every tile to disk, then damage only this test's scratch file. The session's memory worker refreshes the
    // budget from the preferences every two seconds, so set the one-byte budget again until a settle has emptied memory.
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

    for attempt in ["first", "second"] {
        let r = session.execute("document.before", json!({"x": 100, "y": 100}));
        assert!(r.is_err(), "the {attempt} try showed an unreadable tile: {r:?}");
    }

    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&good).unwrap();
    file.sync_all().unwrap();
    drop((session, file));
    spill::configure(None, 0).unwrap();
    let _ = std::fs::remove_dir_all(root);
}
