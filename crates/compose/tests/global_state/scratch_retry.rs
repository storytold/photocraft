#![cfg(not(target_arch = "wasm32"))]

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Effect, Layer};
use photocraft_geom::{Rect, Size};
use photocraft_raster::spill;
use std::io::{Read, Seek, SeekFrom, Write};

static SCRATCH: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn failed_effect_build_is_not_reused_after_original_pixels_recover() {
    let _guard = SCRATCH.lock().unwrap_or_else(|e| e.into_inner());
    photocraft_raster::spill::use_test_volume_space();
    let dir = std::env::temp_dir().join(format!("photocraft-compose-scratch-retry-{}", std::process::id()));
    spill::configure(Some(&dir), 1).unwrap();
    let mut doc = Document::new("Shadow", Size::new(64, 64), ColorMode::Rgb, SampleType::U8);
    let mut background = Layer::raster("Background", PixelFormat::RGBA8);
    background.surface_mut().unwrap().fill_rect(Rect::from_xywh(0, 0, 64, 64), &[1.0; 4]);
    let mut foreground = Layer::raster("Shadow", PixelFormat::RGBA8);
    foreground.surface_mut().unwrap().fill_rect(Rect::new(16, 16, 48, 48), &[1.0, 0.0, 0.0, 1.0]);
    foreground.effects.items.push(Effect::default_drop_shadow());
    doc.layers.extend([background, foreground]);
    let expected = photocraft_compose::flatten(&doc).px.clone();
    // Keep the known-good bounds, but force a new effect-map build from the damaged source.
    photocraft_compose::purge_effect_cache();
    spill::settle();
    assert_eq!(spill::stats().resident_bytes, 0);
    let mut file = spill::scratch_handle_for_tests().unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    let mut good = Vec::new();
    file.read_to_end(&mut good).unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&vec![0; good.len()]).unwrap();
    file.sync_all().unwrap();
    drop(photocraft_compose::flatten(&doc));
    assert!(spill::check_integrity().is_err());

    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&good).unwrap();
    file.sync_all().unwrap();
    for layer in &doc.layers {
        for (_, tile) in layer.surface().unwrap().tiles() {
            tile.try_bytes().unwrap();
        }
    }
    assert!(spill::check_integrity().is_ok());
    assert_eq!(photocraft_compose::flatten(&doc).px, expected);
    photocraft_compose::purge_effect_cache();
    drop((doc, file));
    spill::configure(None, 0).unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

/// With no room for tiles, sources and finished result tiles leave memory while others are filled.
#[test]
fn reduced_copy_keeps_its_pixels_when_every_tile_is_evicted() {
    let _guard = SCRATCH.lock().unwrap_or_else(|e| e.into_inner());
    spill::use_test_volume_space();
    let mut source = photocraft_raster::Surface::with_default(PixelFormat::RGBA8, &[1.0; 4]);
    let area = Rect::new(-300, -40, 1300, 900);
    let bytes: Vec<u8> = (0..area.width() as usize * area.height() as usize * 4).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
    source.write_interleaved(area, &bytes);
    let reduced = || {
        let copy = photocraft_compose::proxy::downsample(&source, 2);
        copy.to_interleaved(copy.tile_bounds())
    };
    let expected = reduced();
    let dir = std::env::temp_dir().join(format!("photocraft-reduced-copy-{}", std::process::id()));
    spill::configure(Some(&dir), 1).unwrap();
    spill::settle();
    assert_eq!(spill::stats().resident_bytes, 0);
    let spilled = reduced();
    let health = spill::check_integrity();
    drop(source);
    spill::configure(None, 0).unwrap();
    let _ = std::fs::remove_dir_all(dir);
    assert!(health.is_ok());
    assert!(spilled == expected, "the copy differs when its tiles are on the scratch disk");
}

#[test]
fn split_retries_an_already_unreadable_pattern_after_recovery() {
    use photocraft_compose::{pattern::PatternSpace, shape_split};
    use photocraft_doc::vector::{Path, ShapeLayer, ShapeStroke, StrokeAlign, Subpath};
    use photocraft_doc::{Fill, Pattern};

    let _guard = SCRATCH.lock().unwrap_or_else(|e| e.into_inner());
    spill::use_test_volume_space();
    let dir = std::env::temp_dir().join(format!("photocraft-stroke-retry-{}", std::process::id()));
    spill::configure(Some(&dir), 1).unwrap();
    let mut pixels = photocraft_raster::Surface::new(PixelFormat::RGBA8);
    pixels.fill_rect(Rect::new(0, 0, 2, 2), &[0.0, 0.0, 1.0, 1.0]);
    let pattern = Pattern::new("blue", pixels, 2, 2);
    let paint = Fill::Pattern { name: pattern.name.clone(), id: pattern.id.clone(), scale: 1.0, angle: 0.0, link: true, phase: (0.0, 0.0) };
    let stroke = ShapeStroke { width: 4.0, align: StrokeAlign::Inside, paint, ..ShapeStroke::default() };
    let path = Path::new(vec![Subpath::polygon(&[(10.0, 10.0), (30.0, 10.0), (30.0, 30.0), (10.0, 30.0)])]);
    let shape = ShapeLayer { path, fill: Some(Fill::Solid(photocraft_color::Color::BLACK)), stroke: Some(stroke), ..ShapeLayer::default() };
    let edge = || {
        let patterns = std::slice::from_ref(&pattern);
        let (_, stroke) =
            shape_split::split_with_patterns(&shape, Rect::new(0, 0, 40, 40), SampleType::U8, patterns, PatternSpace::Mode(ColorMode::Rgb)).unwrap();
        stroke.pixel(11, 20)
    };
    let expected = edge();
    assert!(expected[3] > 0.0);
    shape_split::purge_cache();
    spill::settle();
    let mut file = spill::scratch_handle_for_tests().unwrap();
    file.rewind().unwrap();
    let mut good = Vec::new();
    file.read_to_end(&mut good).unwrap();
    file.rewind().unwrap();
    file.write_all(&vec![0; good.len()]).unwrap();
    file.sync_all().unwrap();
    let tile = pattern.surface.tiles().next().unwrap().1;
    assert!(tile.try_bytes().is_err());
    let damaged = edge();
    file.rewind().unwrap();
    file.write_all(&good).unwrap();
    file.sync_all().unwrap();
    tile.try_bytes().unwrap();
    let recovered = edge();
    shape_split::purge_cache();
    drop((pattern, file));
    spill::configure(None, 0).unwrap();
    let _ = std::fs::remove_dir_all(dir);
    assert_ne!(damaged, expected);
    assert_eq!(recovered, expected);
}
