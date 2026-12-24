//! A tile whose scratch copy can't be read back doesn't take the colour conversion of the other tiles
//! with it: a caller that can't refuse gets a placeholder for that tile alone, one that can gets the
//! error. The scratch disk is process-wide, so this runs in the `global_state` binary and holds its lock.

use craft_cms::{Builtin, Intent, Transform};
use photocraft_color::{ColorMode, PixelFormat};
use photocraft_engine::color_cmds::{convert_surface, try_convert_surface};
use photocraft_geom::{Rect, TileCoord};
use photocraft_raster::{Surface, spill};
use std::io::{Read, Seek, SeekFrom, Write};

#[test]
fn an_unreadable_tile_leaves_the_conversion_of_the_others() {
    spill::use_test_volume_space();
    let _scratch = crate::lock(&crate::PROCESS);
    let dir = std::env::temp_dir().join(format!("photocraft-convert-scratch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let t = Transform::new(Builtin::Srgb.profile(), Builtin::AdobeRgbCompat.profile(), Intent::RelativeColorimetric, true).unwrap();
    let to = PixelFormat::RGBA8;
    let (first, second) = (TileCoord::new(0, 0), TileCoord::new(1, 0));
    let mut healthy = Surface::new(to);
    healthy.fill_rect(Rect::from_xywh(0, 0, 256, 256), &[0.9, 0.2, 0.1, 1.0]);
    let mut surface = healthy.clone();
    healthy.fill_rect(Rect::from_xywh(256, 0, 256, 256), &[0.2, 0.8, 0.3, 1.0]);
    let converted = convert_surface(&healthy, ColorMode::Rgb, to, &t);
    assert_ne!(converted.pixel(300, 10), healthy.pixel(300, 10), "the profiles differ in this colour");
    let mut blank = healthy.clone();
    blank.tile_mut(first).bytes_mut().fill(0);
    let with_placeholder = convert_surface(&blank, ColorMode::Rgb, to, &t);
    assert!(with_placeholder.tile(second) == converted.tile(second));

    // Tiles of the surface alone: the expected ones above stay in memory shared with nothing spilled.
    drop((healthy, blank));
    let expected: Vec<Vec<u8>> = [first, second].iter().map(|c| with_placeholder.tile(*c).unwrap().bytes().to_vec()).collect();
    let restored: Vec<Vec<u8>> = [first, second].iter().map(|c| converted.tile(*c).unwrap().bytes().to_vec()).collect();
    drop((with_placeholder, converted));
    let bytes = |s: &Surface| [first, second].iter().map(|c| s.tile(*c).unwrap().bytes().to_vec()).collect::<Vec<_>>();

    spill::configure_for_tests(&dir, 1).unwrap();
    spill::settle();
    assert_eq!(spill::stats().resident_bytes, 0, "the first tile is on the scratch disk");
    let mut file = spill::scratch_handle_for_tests().unwrap();
    let mut good = Vec::new();
    file.seek(SeekFrom::Start(0)).unwrap();
    file.read_to_end(&mut good).unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&vec![0; good.len()]).unwrap();
    file.sync_all().unwrap();
    // Written after the damage, so this tile reads.
    surface.fill_rect(Rect::from_xywh(256, 0, 256, 256), &[0.2, 0.8, 0.3, 1.0]);

    let drawn = bytes(&convert_surface(&surface, ColorMode::Rgb, to, &t));
    let refused = try_convert_surface(&surface, ColorMode::Rgb, to, &t).is_err();
    let unreadable = surface.tile(first).unwrap().scratch_health().is_err();

    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&good).unwrap();
    file.sync_all().unwrap();
    surface.tile(first).unwrap().try_bytes().map(drop).unwrap();
    let again = bytes(&convert_surface(&surface, ColorMode::Rgb, to, &t));
    drop((surface, file));
    spill::configure(None, 0).unwrap();
    let _ = std::fs::remove_dir_all(&dir);

    assert!(unreadable && refused, "a caller that can refuse gets the read error");
    assert!(drawn[1] == expected[1], "the readable tile is converted");
    assert!(drawn[0] == expected[0], "the unreadable one is a converted placeholder");
    assert!(again == restored, "once it reads again, nothing is left of the failure");
}
