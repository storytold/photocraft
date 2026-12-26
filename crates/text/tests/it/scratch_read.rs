//! A tile of an imported type layer's pixels that cannot be read back from the scratch file reads as clear. Once it
//! recovers, the layer is classified by its real pixels again, not by the clear ones read while it was unreadable.
#![cfg(not(target_arch = "wasm32"))]

use std::io::{Read, Seek, SeekFrom, Write};

use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::{Surface, spill};

#[test]
fn imported_type_is_classified_by_its_pixels_again_after_a_scratch_read_recovers() {
    spill::use_test_volume_space();
    let dir = std::env::temp_dir().join(format!("photocraft-text-scratch-read-{}", std::process::id()));
    spill::configure(Some(&dir), 1).unwrap();
    let mut cache = Surface::new(PixelFormat::RGBA8);
    cache.fill_rect(Rect::new(0, 0, 40, 20), &[1.0, 1.0, 1.0, 1.0]);
    let layer = photocraft_doc::TextLayer { text: "Text".into(), cache: Some(cache), cache_from_file: Some(true), ..Default::default() };
    spill::settle();
    assert_eq!(spill::stats().resident_bytes, 0, "the pixels are out in the scratch file");
    let mut file = spill::scratch_handle_for_tests().unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    let mut good = Vec::new();
    file.read_to_end(&mut good).unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&vec![0; good.len()]).unwrap();
    file.sync_all().unwrap();
    // With no layout to compare, pixels that show are off it; unreadable pixels show nothing.
    assert!(!photocraft_text::warp::shown_off_layout(&layer, None), "unreadable pixels read as clear");
    assert!(!photocraft_text::warp::shown_off_layout(&layer, None), "and still do while they stay unreadable");
    for _ in 0..2 {
        assert!(!photocraft_text::warp::covers_imported_line(&layer, None, 5.0, 5.0), "unreadable pixels have no line bands");
    }
    assert!(spill::check_integrity().is_err());

    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&good).unwrap();
    file.sync_all().unwrap();
    assert!(photocraft_text::warp::covers_imported_line(&layer, None, 5.0, 5.0), "bands scanned while unreadable are not kept");
    for (_, tile) in layer.cache.as_ref().unwrap().tiles() {
        tile.try_bytes().unwrap();
    }
    assert!(spill::check_integrity().is_ok());
    assert!(photocraft_text::warp::shown_off_layout(&layer, None), "the recovered pixels show again");
    drop((layer, file));
    spill::configure(None, 0).unwrap();
    let _ = std::fs::remove_dir_all(dir);
}
