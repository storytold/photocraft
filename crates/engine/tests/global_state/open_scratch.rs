//! Opening a file does not depend on the document in front: when its pixels can't be read back
//! from the scratch disk, another file still opens, and one that is open already is still found.
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Layer};
use photocraft_engine::Session;
use photocraft_engine::jobs::{OpenSource, Started};
use photocraft_geom::{Rect, Size, TileCoord};
use photocraft_raster::spill;
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom, Write};

#[test]
fn a_file_opens_while_the_active_document_has_unreadable_scratch_tiles() {
    spill::use_test_volume_space();
    let _scratch = crate::lock(&crate::PROCESS);
    let root = std::env::temp_dir().join(format!("photocraft-open-scratch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let scratch = root.join("scratch");
    std::fs::create_dir_all(&root).unwrap();
    let image = photocraft_codecs::Image::from_u8(2, 2, photocraft_codecs::ChannelLayout::Rgba, [32, 64, 128, 255].repeat(4)).unwrap();
    let png = root.join("other.png").to_string_lossy().into_owned();
    std::fs::write(&png, photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap()).unwrap();

    let mut session = Session::new();
    session.edit_prefs(|p| {
        p.scratch_disks.disks = vec![photocraft_engine::prefs::ScratchDisk { path: scratch.to_string_lossy().into(), enabled: true }];
        p.performance.memory_usage_mb = 1;
    });
    let mut doc = Document::new("Damaged", Size::new(1024, 256), ColorMode::Rgb, SampleType::U8);
    let mut pixels = Layer::raster("Pixels", PixelFormat::RGBA8);
    for i in 0..4 {
        let mut bytes = pixels.surface_mut().unwrap().tile_mut(TileCoord::new(i, 0)).bytes_mut();
        for (j, b) in bytes.iter_mut().enumerate() {
            *b = (j as u32).wrapping_mul(17).wrapping_add(i as u32 * 43) as u8;
        }
    }
    doc.layers.push(pixels);
    session.add_document(doc, None);
    // The session's memory worker can raise the budget again between the two calls (see
    // `artboard_export_scratch`), so repeat them until memory is empty.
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
    let damaged = session.active().unwrap().doc.clone();
    let _ = damaged.layers[0].surface().unwrap().to_interleaved(Rect::new(0, 0, 1024, 256));
    assert!(damaged.scratch_health().is_err(), "the active document can't be read");

    let mut open = |background: bool, found: Option<&str>| -> Result<Value, String> {
        let damaged_index = session.documents().iter().position(|st| st.doc.id == damaged.id).unwrap();
        session.set_active(damaged_index);
        let found = found.map(str::to_owned);
        let started = session.start_open_for_user_with_background("other.png", OpenSource::Path(png.clone()), background, Some(Box::new(move || found)));
        match started.map_err(|e| e.to_string())? {
            Started::Done(v) => Ok(v),
            Started::Job(id) => session.wait_job(id).map_err(|e| e.to_string()),
        }
    };
    // Gathered first, so that a failure still leaves the scratch file as it was.
    let results: Vec<_> = [true, false].into_iter().map(|background| (background, open(background, Some("link.png")), open(background, None))).collect();

    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&good).unwrap();
    file.sync_all().unwrap();
    let count = session.documents().len();
    drop((damaged, session, file));
    spill::configure(None, 0).unwrap();
    let _ = std::fs::remove_dir_all(root);

    for (background, found, opened) in results {
        assert_eq!(found.map(|v| v["alreadyOpen"].clone()), Ok("link.png".into()), "background {background}");
        assert!(opened.as_ref().is_ok_and(|v| v["document"].is_u64()), "background {background}: {opened:?}");
    }
    assert_eq!(count, 3);
}
