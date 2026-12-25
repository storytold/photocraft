//! Measure real packed scratch reads during only the Reduce Noise stage of a normal enlargement.

use photocraft_algo::resample::{Resample, resize_surface_in_canvas};
use photocraft_algo::resize_noise::{packed_reload_bytes, reduce_noise, workspace_bytes};
use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::{Interrupt, Surface, spill, stored_tiles_bytes};

fn digest(surface: &Surface, area: Rect) -> blake3::Hash {
    let mut hash = blake3::Hasher::new();
    for y in (area.y0..area.y1).step_by(64) {
        let rect = Rect::new(area.x0, y, area.x1, (y + 64).min(area.y1));
        hash.update(&surface.try_to_interleaved(rect).unwrap());
    }
    hash.finalize()
}

#[test]
fn resize_noise_packed_scratch_reload_fits_its_separate_forecast() {
    let _process = crate::lock(&crate::PROCESS);
    let dir = tempfile::tempdir().unwrap();
    spill::configure(None, 0).unwrap();
    struct RestoreScratch;
    impl Drop for RestoreScratch {
        fn drop(&mut self) {
            let _ = spill::configure(None, 0);
        }
    }

    let source_area = Rect::new(0, 0, 1536, 1024);
    let resized_area = Rect::new(0, 0, 2048, 1536);
    let mut source = Surface::new(PixelFormat::RGBA8);
    for y0 in (0..source_area.y1).step_by(64) {
        let mut band = Vec::new();
        for y in y0..y0 + 64 {
            for x in 0..source_area.x1 {
                let noise = ((x * 17 + y * 13) % 53) as f32 / 255.0;
                band.extend_from_slice(&[0.2 + noise, 0.4 + noise, 0.6 + noise, 1.0]);
            }
        }
        source.try_write_region(Rect::new(0, y0, source_area.x1, y0 + 64), &band).unwrap();
    }
    let intermediate = resize_surface_in_canvas(&source, 4.0 / 3.0, 1.5, Resample::PreserveDetails, source_area);
    drop(source);
    let tiles = intermediate.tile_count();
    let worker = workspace_bytes(tiles, usize::try_from(resized_area.tile_count()).unwrap(), intermediate.format()).unwrap();
    let predicted = packed_reload_bytes(tiles, intermediate.format()).unwrap();
    let source_capacity = stored_tiles_bytes(tiles as u64, &intermediate.format());
    let resident = reduce_noise(intermediate.clone(), resized_area, 50, worker, &Interrupt::NONE).unwrap();
    let expected = digest(&resident, resized_area);
    assert_ne!(expected, digest(&intermediate, resized_area), "the fixture must actually exercise smoothing");
    drop(resident);

    // Mock only the process-local free-space query; the scratch file and I/O are real. Like the other
    // scratch tests, leave the mock in place: another test may have set it while waiting for the lock.
    spill::use_test_volume_space();
    let _scratch = RestoreScratch;
    let start = spill::stats();
    spill::configure_for_tests(dir.path(), 4 << 20).unwrap();
    spill::settle();
    let spilled = spill::stats();
    assert!(spilled.evictions > start.evictions && spilled.scratch_bytes > 0, "real scratch evictions before smoothing");
    assert!(spilled.resident_bytes < source_capacity as usize, "some of the resized source is actually on disk");
    let meter = spill::PackedReloadMeter::start().unwrap();
    let actual = reduce_noise(intermediate, resized_area, 50, worker, &Interrupt::NONE).unwrap();
    let after = spill::stats();
    let (peak, live) = meter.peak_and_live();
    drop(meter);

    assert!(after.reloads > spilled.reloads, "the noise phase itself performed real reloads");
    assert!(peak > 0 && peak as u64 <= predicted, "packed length peak {peak} exceeds forecast {predicted} or did not measure a read");
    assert_eq!(live, 0, "all packed reload buffers have been dropped");
    assert_eq!(digest(&actual, resized_area), expected, "spilling preserves visible pixel bytes");
    eprintln!(
        "RGBA8 {}x{} → {}x{}, {tiles} source tiles ({source_capacity} B physical capacity): {} evictions, {} noise-phase reloads; packed peak {peak} B / forecast {predicted} B",
        source_area.width(),
        source_area.height(),
        resized_area.width(),
        resized_area.height(),
        spilled.evictions - start.evictions,
        after.reloads - spilled.reloads,
    );
}
