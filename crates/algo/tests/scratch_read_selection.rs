//! A selection tile that cannot be read back from the scratch file is not an allocation failure:
//! the entry points that cannot report an error carry on instead of aborting the process, and the
//! unreadable tile stays where it is so the transaction's scratch-health check refuses the edit.
//!
//! This is a binary of its own (not `tests/it`): it damages the process-wide scratch file.
#![cfg(not(target_arch = "wasm32"))]

use std::io::{Read, Seek, SeekFrom, Write};

use photocraft_algo::selection::{Region, SelectionMode, combine, combine_band, combine_region, combine_scaled, mask_from_surface};
use photocraft_color::{PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::{Surface, spill};

#[test]
fn an_unreadable_selection_tile_does_not_abort_the_infallible_entry_points() {
    spill::use_test_volume_space();
    let dir = std::env::temp_dir().join(format!("photocraft-algo-selection-scratch-{}", std::process::id()));
    spill::configure(Some(&dir), 1).unwrap();
    let mut old = Surface::new(PixelFormat::GRAY8);
    old.fill_rect(Rect::new(10, 10, 90, 70), &[0.5]);
    // A selection that is not 8-bit grey is read through the checked region reader.
    let mut unusual = Surface::new(PixelFormat::GRAY8.with_sample(SampleType::F32));
    unusual.fill_rect(Rect::new(10, 10, 90, 70), &[0.5]);
    spill::settle();
    assert_eq!(spill::stats().resident_bytes, 0, "the selection is out in the scratch file");
    let mut file = spill::scratch_handle_for_tests().unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    let mut good = Vec::new();
    file.read_to_end(&mut good).unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&vec![0; good.len()]).unwrap();
    file.sync_all().unwrap();

    let band = Rect::new(0, 0, 100, 80);
    let mask = vec![1.0f32; 100 * 80];
    let region = Region { bbox: band, mask: vec![255; 100 * 80] };
    // The tile object itself is compared: reading its pixels is what fails.
    let same_tiles = |got: &Option<Surface>| {
        got.as_ref()
            .is_some_and(|s| s.tiles().count() == old.tiles().count() && s.tiles().all(|(c, t)| old.tile(*c).is_some_and(|o| std::sync::Arc::ptr_eq(o, t))))
    };
    // Add and Subtract keep what is outside the band, so they copy the unreadable tile.
    for mode in [SelectionMode::Add, SelectionMode::Subtract] {
        // Reaching the next line is the test: an abort would end the process.
        assert!(same_tiles(&combine_band(Some(&old), &mask, band, mode)), "{mode:?} band: the selection is returned as it was");
        assert!(same_tiles(&combine_region(Some(&old), Some(&region), mode)), "{mode:?} region: the selection is returned as it was");
    }
    // Every mode, whatever it reads or leaves alone, gets through.
    for mode in [SelectionMode::Replace, SelectionMode::Add, SelectionMode::Subtract, SelectionMode::Intersect] {
        drop((combine(Some(&old), &mask, band, mode), combine_scaled(Some(&old), &mask, band, mode)));
    }
    assert_eq!(mask_from_surface(Some(&unusual), band).len(), mask.len());
    assert!(old.scratch_health().is_err(), "the unreadable tile is still there for the health check");
    assert!(spill::check_integrity().is_err(), "the failed read is on record, so the edit is refused");

    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(&good).unwrap();
    file.sync_all().unwrap();
    drop((old, unusual, file));
    spill::configure(None, 0).unwrap();
    let _ = std::fs::remove_dir_all(dir);
}
