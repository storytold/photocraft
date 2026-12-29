//! Disk-backed current pixels and history: lossless undo, and failed reads never commit.
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Layer};
use photocraft_engine::Session;
use photocraft_geom::{Rect, Size, TileCoord};
use photocraft_raster::spill;
use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::Arc;

#[test]
fn scratch_pixels_history_and_failed_save_are_transactional() {
    photocraft_raster::spill::use_test_volume_space();
    let _scratch = crate::lock(&crate::PROCESS);
    let dir = std::env::temp_dir().join(format!("photocraft-engine-scratch-{}", std::process::id()));
    // Open the scratch file under the test setup budget; the production configure below then
    // reuses the open file for the same folder.
    spill::configure_for_tests(&dir, 1).unwrap();
    let mut session = Session::new();
    session.edit_prefs(|p| {
        p.scratch_disks.disks = vec![photocraft_engine::prefs::ScratchDisk { path: dir.to_string_lossy().into(), enabled: true }];
        p.performance.memory_usage_mb = 1;
    });
    assert!(spill::enabled());
    assert_eq!(session.prefs().performance.history_cap_bytes(), 0);
    let mut doc = Document::new("Scratch fixture", Size::new(2048, 256), ColorMode::Rgb, SampleType::U8);
    let mut layer = Layer::raster("Pixels", PixelFormat::RGBA8);
    let id = layer.id;
    for i in 0..8 {
        let mut bytes = layer.surface_mut().unwrap().tile_mut(TileCoord::new(i, 0)).bytes_mut();
        for (j, b) in bytes.iter_mut().enumerate() {
            *b = (j as u32).wrapping_mul(17).wrapping_add(i as u32 * 43) as u8;
        }
    }
    doc.layers.push(layer);
    session.add_document(doc, None);
    session.select_layer(id).unwrap();
    let before = session.active().unwrap().doc.clone();
    session
        .edit("Paint", |d, _| {
            d.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(Rect::from_xywh(0, 0, 4, 4), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    spill::settle();
    assert!(session.undo());
    assert_eq!(*session.active().unwrap().doc, *before);
    assert!(session.redo());
    assert_eq!(session.active().unwrap().doc.layer(id).unwrap().surface().unwrap().pixel(1, 1), vec![1.0, 0.0, 0.0, 1.0]);
    spill::settle();

    // Force the fixture to disk without fighting the session's resident-memory budget.
    spill::evict_all_for_tests();
    assert_eq!(spill::stats().resident_bytes, 0);
    // Damage only this test's scratch file; retain its exact contents to restore the backing.
    let mut file = spill::scratch_handle_for_tests().unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    let mut good = Vec::new();
    file.read_to_end(&mut good).unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&vec![0; good.len()]).unwrap();
    file.sync_all().unwrap();
    let retained = session.active().unwrap().doc.clone();
    let revision = session.active().unwrap().revision;
    let failed = session.edit("Failed paint", |d, active| {
        let discarded = Layer::raster("Discarded", PixelFormat::RGBA8);
        *active = Some(discarded.id);
        d.layers.push(discarded);
        d.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(Rect::from_xywh(1800, 0, 4, 4), &[0.0, 1.0, 0.0, 1.0]);
        Ok(())
    });
    assert!(failed.is_err());
    assert!(Arc::ptr_eq(&session.active().unwrap().doc, &retained));
    assert_eq!(session.active().unwrap().revision, revision);
    assert_eq!(session.active().unwrap().active_layer, Some(id));
    let mut writer = photocraft_format::PcraftWriter::new();
    assert!(writer.save_zip(&retained, &Default::default()).is_err());
    assert!(photocraft_io::export(&retained, "png", &Default::default()).is_err());
    // No failure or recovery happens during a retry, so only the document's own health
    // refuses it.
    let generation = spill::read_error_generation();
    assert!(session.edit("Retry paint", |_, _| Ok(())).is_err());
    assert_eq!(spill::read_error_generation(), generation, "an already-failed tile does not change the generation");
    assert!(Arc::ptr_eq(&session.active().unwrap().doc, &retained));

    // Another document is unaffected: it edits, saves and exports while this one is unreadable.
    assert!(spill::check_integrity().is_err(), "the process-wide status still reports the failure");
    let mut other = Document::new("Healthy", Size::new(512, 256), ColorMode::Rgb, SampleType::U8);
    let mut pixels = Layer::raster("Other", PixelFormat::RGBA8);
    let other_id = pixels.id;
    pixels.surface_mut().unwrap().fill_rect(Rect::from_xywh(0, 0, 512, 256), &[0.0, 0.0, 1.0, 1.0]);
    other.layers.push(pixels);
    session.add_document(other, None);
    session.select_layer(other_id).unwrap();
    session
        .edit("Paint other", |d, _| {
            d.layer_mut(other_id).unwrap().surface_mut().unwrap().fill_rect(Rect::from_xywh(0, 0, 8, 8), &[1.0, 1.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    spill::settle();
    let healthy = session.active().unwrap().doc.clone();
    assert!(healthy.scratch_health().is_ok());
    let (saved, _) = photocraft_format::PcraftWriter::new().save_zip(&healthy, &Default::default()).unwrap();
    assert_eq!(photocraft_format::load_from_bytes(&saved).unwrap().layers, healthy.layers);
    assert!(photocraft_io::export(&healthy, "png", &Default::default()).is_ok());
    assert!(retained.scratch_health().is_err());

    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&good).unwrap();
    file.sync_all().unwrap();
    for d in [&before, &retained] {
        for (_, tile) in d.layer(id).unwrap().surface().unwrap().tiles() {
            tile.try_bytes().unwrap();
        }
    }
    assert!(spill::check_integrity().is_ok());
    let (bytes, _) = writer.save_zip(&retained, &Default::default()).unwrap();
    let loaded = photocraft_format::load_from_bytes(&bytes).unwrap();
    assert_eq!(loaded.layers, retained.layers);
    drop((session, before, retained, healthy, loaded, writer, file));
    spill::configure(None, 0).unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

/// #10126: a canvas refresh through the CPU prefix cache while scratch pixels are unreadable
/// draws their placeholder, but must not keep it: once the tiles read again, the cached refresh
/// shows the real pixels, as the plain render does.
#[test]
fn a_prefix_cache_does_not_keep_composites_of_unreadable_scratch_tiles() {
    spill::use_test_volume_space();
    let _scratch = crate::lock(&crate::PROCESS);
    let dir = std::env::temp_dir().join(format!("photocraft-engine-prefix-scratch-{}", std::process::id()));
    let mut doc = Document::new("Prefix fixture", Size::new(512, 256), ColorMode::Rgb, SampleType::U8);
    let bounds = doc.bounds();
    for (name, color) in [("Bottom", [0.9, 0.2, 0.1, 1.0]), ("Top", [0.1, 0.3, 0.8, 0.5])] {
        let mut layer = Layer::raster(name, PixelFormat::RGBA8);
        layer.surface_mut().unwrap().fill_rect(bounds, &color);
        doc.layers.push(layer);
    }
    let cache = photocraft_compose::PrefixCache::default();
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
    let _ = photocraft_compose::render_cached(&doc, bounds, &cache);
    assert!(doc.scratch_health().is_err(), "the refresh read unreadable tiles");

    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&good).unwrap();
    file.sync_all().unwrap();
    for layer in doc.layers.iter() {
        for (_, tile) in layer.surface().unwrap().tiles() {
            tile.try_bytes().unwrap();
        }
    }
    assert!(doc.scratch_health().is_ok());
    let plain = photocraft_compose::render(&doc, bounds);
    assert!(photocraft_compose::render_cached(&doc, bounds, &cache) == plain, "the cached refresh kept the placeholder composite");
    assert!(photocraft_compose::render_cached(&doc, bounds, &cache) == plain, "the cache refilled from readable tiles");
    drop((doc, file));
    spill::configure(None, 0).unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

/// #28466: a stroke on a spot channel paints a copy of its tiles turned into tone. A tile that can't be read back must
/// refuse the stroke: its placeholder would become real, healthy-looking pixels, which a commit could take once the
/// tile reads again.
#[test]
fn a_live_stroke_on_an_ink_channel_refuses_unreadable_scratch_tiles() {
    use photocraft_engine::brush_cmds::LiveStroke;
    spill::use_test_volume_space();
    let _scratch = crate::lock(&crate::PROCESS);
    let dir = std::env::temp_dir().join(format!("photocraft-engine-ink-scratch-{}", std::process::id()));
    let mut session = Session::new();
    let mut doc = Document::new("Ink fixture", Size::new(512, 256), ColorMode::Rgb, SampleType::U8);
    let mut ink = photocraft_raster::Surface::new(PixelFormat::GRAY8);
    for c in doc.bounds().tiles() {
        ink.tile_mut(c).bytes_mut().iter_mut().enumerate().for_each(|(i, b)| *b = (i as u32).wrapping_mul(17) as u8 | 1);
    }
    let mut channel = photocraft_doc::AlphaChannel::new("Ink", ink);
    channel.spot = Some((photocraft_color::Color::rgb(1.0, 0.0, 0.0), 0.5));
    doc.channels.push(channel);
    session.add_document(doc, None);
    // The document has no layer: the channel is what the stroke paints on, as the Channels panel targets it.
    session.execute("channel.target", serde_json::json!({"channel": {"alpha": 0}})).unwrap();
    let doc = session.active().unwrap().doc.clone();
    spill::configure_for_tests(&dir, 1).unwrap();
    spill::settle();
    spill::evict_all_for_tests();
    let mut file = spill::scratch_handle_for_tests().unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    let mut good = Vec::new();
    file.read_to_end(&mut good).unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&vec![0; good.len()]).unwrap();
    file.sync_all().unwrap();
    let stroke = serde_json::json!({"points": [[40, 40]], "size": 9, "color": "#000000", "target": {"channel": 0}, "seed": 1});
    let refused = LiveStroke::begin(&session, &stroke).err().map(|e| e.to_string());

    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&good).unwrap();
    file.sync_all().unwrap();
    for (_, tile) in doc.channels[0].surface.tiles() {
        tile.try_bytes().unwrap();
    }
    let mut live = LiveStroke::begin(&session, &stroke).unwrap();
    let recovered = live.doc.channels[0].surface.pixel(200, 200);
    let stored = doc.channels[0].surface.pixel(200, 200);

    // The tone the running stroke started from becomes unreadable for one step and reads again after it: what the step
    // painted over placeholders must reach neither a later step nor the commit.
    spill::settle();
    spill::evict_all_for_tests();
    file.seek(SeekFrom::Start(0)).unwrap();
    let mut good = Vec::new();
    file.read_to_end(&mut good).unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&vec![0; good.len()]).unwrap();
    file.sync_all().unwrap();
    let point = |x| [photocraft_paint::StrokePoint::new(x, 40.0, 1.0)];
    let failed = live.push(&point(60.0)).is_err();
    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&good).unwrap();
    file.sync_all().unwrap();
    let after = live.push(&point(80.0)).is_err();
    let offered = live.into_commit().is_ok();
    drop((session, doc, file));
    spill::configure(None, 0).unwrap();
    let _ = std::fs::remove_dir_all(dir);
    assert!(refused.as_ref().is_some_and(|e| e.contains("scratch")), "{refused:?}");
    assert_eq!(recovered, stored, "the pixels around the dab are the channel's own");
    assert!(failed && after, "the failed step {failed} and the one after it {after} are refused");
    assert!(!offered, "a failed live stroke is not offered to the commit");
}

/// Auto Tone and Auto Contrast measure the inks of a Multichannel image before they edit. Unreadable scratch pixels read
/// as blank ones, which look flat, so without their own check the commands report success and change nothing.
#[test]
fn auto_commands_refuse_unreadable_inks() {
    spill::use_test_volume_space();
    let _scratch = crate::lock(&crate::PROCESS);
    let dir = std::env::temp_dir().join(format!("photocraft-engine-auto-inks-scratch-{}", std::process::id()));
    spill::configure_for_tests(&dir, 1).unwrap();
    let mut session = Session::new();
    session.edit_prefs(|p| {
        p.scratch_disks.disks = vec![photocraft_engine::prefs::ScratchDisk { path: dir.to_string_lossy().into(), enabled: true }];
        p.performance.memory_usage_mb = 1;
    });
    session.execute("file.new", serde_json::json!({"width": 512, "height": 512})).unwrap();
    session.execute("image.mode.multichannel", serde_json::json!({})).unwrap();
    // Flat inks that are stored: a white image's inks hold no tile to fail.
    session
        .edit("setup", |d, _| {
            for channel in &mut d.channels {
                channel.surface.fill_rect(Rect::from_xywh(0, 0, 512, 512), &[0.5]);
            }
            Ok(())
        })
        .unwrap();
    let before = session.active().unwrap().doc.clone();
    let steps = session.active().unwrap().history.past_len();
    spill::settle();
    spill::evict_all_for_tests();
    assert_eq!(spill::stats().resident_bytes, 0);
    let mut file = spill::scratch_handle_for_tests().unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    let mut good = Vec::new();
    file.read_to_end(&mut good).unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&vec![0; good.len()]).unwrap();
    file.sync_all().unwrap();

    // The first command meets the failing read; the second finds the tiles already unreadable.
    for command in ["image.autoTone", "image.autoContrast"] {
        assert!(session.execute(command, serde_json::json!({})).is_err(), "{command}");
        assert_eq!(session.active().unwrap().history.past_len(), steps, "{command}");
    }

    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&good).unwrap();
    file.sync_all().unwrap();
    for channel in &before.channels {
        for (_, tile) in channel.surface.tiles() {
            tile.try_bytes().unwrap();
        }
    }
    drop((session, before, file));
    spill::configure(None, 0).unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_scratch_read_during_optional_recovery_keeps_the_open_warning() {
    use photocraft_doc::{Affine, LayerContent, SmartObject, SmartSource};
    use photocraft_engine::jobs::{OpenSource, Started};
    use photocraft_io::memory::{MemorySnapshot, with_mock_memory_provider};

    let _scratch = crate::lock(&crate::PROCESS);
    let dir = tempfile::tempdir().unwrap();
    struct ResetScratch;
    impl Drop for ResetScratch {
        fn drop(&mut self) {
            let _ = spill::configure(None, 0);
        }
    }
    let _reset = ResetScratch;
    let mut session = Session::new();

    let image = photocraft_codecs::Image::from_u8(1, 1, photocraft_codecs::ChannelLayout::Rgba, vec![71, 84, 203, 255]).unwrap();
    let png = photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap();
    let source = SmartSource::Embedded { file_name: "source.png".into(), bytes: Arc::new(png) };
    let mut doc = Document::new("Native fixture", Size::new(1, 1), ColorMode::Rgb, SampleType::U8);
    doc.layers.push(Layer::new("Embedded art", LayerContent::Smart(SmartObject::new(source, Affine::IDENTITY, None))));
    let bundle = Arc::new(photocraft_format::save_to_bytes(&doc, &Default::default()).unwrap());

    spill::use_test_volume_space();
    spill::configure_for_tests(dir.path(), 1).unwrap();
    let mut pixels = photocraft_raster::Surface::new(PixelFormat::RGBA8);
    pixels.tile_mut(TileCoord::new(0, 0)).bytes_mut()[0] = 42;
    spill::settle();
    let tile = pixels.tile(TileCoord::new(0, 0)).unwrap().clone();
    let file = spill::scratch_handle_for_tests().unwrap();
    assert!(file.metadata().unwrap().len() > 0);
    file.set_len(0).unwrap();

    // Native decode needs no memory snapshot. The optional PNG recovery consults it before
    // placing anything. Inject a real tile read failure there and leave the cache absent.
    let generation = spill::read_error_generation();
    let memory = std::rc::Rc::new(move || {
        assert!(tile.try_bytes().is_err());
        MemorySnapshot { available_ram: Some(0), ..Default::default() }
    });
    let report = with_mock_memory_provider(memory, || session.start_open_for_user_with_background("native.pcraft", OpenSource::Bytes(bundle), false));
    assert!(spill::check_since(generation).is_err(), "the optional phase must have advanced the scratch generation");
    let Started::Done(report) = report.unwrap() else { panic!("the open runs inline") };
    let warnings = report["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].as_str().unwrap().contains("Embedded art"));
    assert!(session.active().unwrap().doc.scratch_health().is_ok());
}
