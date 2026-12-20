use super::*;
use crate::selection::{Region, combine, combine_region, mask_from_surface, surface_from_masks};
use photocraft_color::{ColorMode, SampleType};

const MODES: [SelectionMode; 4] = [SelectionMode::Replace, SelectionMode::Add, SelectionMode::Subtract, SelectionMode::Intersect];

// The pre-refactor float formulas, including quantization before the binary operation.
fn reference(old: Option<&Surface>, mask: &[f32], area: Rect, mode: SelectionMode) -> Option<Surface> {
    if area.is_empty() {
        return None;
    }
    if mode == SelectionMode::Replace {
        let s = surface_from_masks(area, mask, None, |_, v| v);
        return (s.tile_count() > 0).then_some(s);
    }
    let prev = mask_from_surface(old, area);
    let s = surface_from_masks(area, mask, Some(&prev), |p, v| {
        let q = f32::from(coverage8(v)) / 255.0;
        match mode {
            SelectionMode::Replace => v,
            SelectionMode::Add => p.max(q),
            SelectionMode::Subtract => (p - q).max(0.0),
            SelectionMode::Intersect => p.min(q),
        }
    });
    (s.tile_count() > 0).then_some(s)
}

fn reference_band(old: Option<&Surface>, mask: &[f32], area: Rect, mode: SelectionMode) -> Option<Surface> {
    let inside = reference(old, mask, area, mode);
    let Some(old) = old.filter(|_| matches!(mode, SelectionMode::Add | SelectionMode::Subtract)) else { return inside };
    if area.is_empty() {
        return Some(old.clone());
    }
    let values = inside.map_or_else(|| vec![0.0; area.width() as usize * area.height() as usize], |s| s.read_region(area));
    let mut out = old.clone();
    out.write_region(area, &values);
    out.prune();
    selects_something(&out).then_some(out)
}

#[test]
fn every_byte_pair_matches_float_combining() {
    let area = Rect::new(0, 0, 256, 256);
    let prev: Vec<f32> = (0..65536).map(|i| (i / 256) as f32 / 255.0).collect();
    let mask: Vec<f32> = (0..65536).map(|i| (i % 256) as f32 / 255.0).collect();
    let old = crate::selection::mask_to_surface(&prev, area);
    for mode in MODES {
        assert_eq!(combine(Some(&old), &mask, area, mode), reference(Some(&old), &mask, area, mode), "{mode:?}");
    }
}

#[test]
fn cropped_bands_match_dense_writeback_with_defaults_and_short_masks() {
    let values = [f32::NAN, f32::NEG_INFINITY, -0.2, 0.0, 0.49 / 255.0, 0.5 / 255.0, 0.51 / 255.0, 0.5, 1.0, 1.2, f32::INFINITY];
    for area in [Rect::new(-259, -2, 259, 3), Rect::new(255, 255, 258, 259), Rect::new(0, 0, 512, 256), Rect::EMPTY] {
        let n = area.width() as usize * area.height() as usize;
        let mask: Vec<f32> = (0..n).map(|i| values[i % values.len()]).collect();
        for default in [0.0, 0.5, 1.0] {
            let mut old = Surface::with_default(PixelFormat::GRAY8, &[default]);
            old.fill_rect(Rect::new(-300, -20, 300, 270), &[0.75]);
            old.write_pixel(1024, 1024, &[1.0]);
            old.write_pixel(-257, 0, &[0.0]);
            let snapshot = old.clone();
            for prev in [None, Some(&old)] {
                for len in [0, n / 2, n] {
                    for mode in MODES {
                        let mask = &mask[..len];
                        assert_eq!(combine(prev, mask, area, mode), reference(prev, mask, area, mode), "{area:?} {mode:?} {default} {len}");
                        assert_eq!(combine_band(prev, mask, area, mode), reference_band(prev, mask, area, mode), "band {area:?} {mode:?} {default} {len}");
                    }
                }
            }
            assert_eq!(old, snapshot, "combining must leave undo snapshots unchanged");
        }
    }
}

#[test]
fn scaled_combining_narrows_partial_coverage_and_keeps_hard_edges() {
    use crate::selection::combine_scaled;
    let area = Rect::new(0, 0, 256, 256);
    let prev: Vec<f32> = (0..65536).map(|i| (i / 256) as f32 / 255.0).collect();
    let mask: Vec<f32> = (0..65536).map(|i| (i % 256) as f32 / 255.0).collect();
    let gray8 = crate::selection::mask_to_surface(&prev, area);
    // An unusual (float) selection surface takes the float path; it must agree with the byte path everywhere.
    let mut float = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
    float.write_region(area, &prev);
    for mode in MODES {
        let scaled = combine_scaled(Some(&gray8), &mask, area, mode);
        assert_eq!(scaled, combine_scaled(Some(&float), &mask, area, mode), "{mode:?}: float and byte paths");
        let scaled = mask_from_surface(scaled.as_ref(), area);
        let tools = mask_from_surface(combine(Some(&gray8), &mask, area, mode).as_ref(), area);
        for (i, ((&p, &m), (&s, &t))) in prev.iter().zip(&mask).zip(scaled.iter().zip(&tools)).enumerate() {
            if m == 0.0 || m == 1.0 {
                assert_eq!(s, t, "{mode:?} {i}: a fully selected or unselected pixel combines as the tools do");
                continue;
            }
            match mode {
                SelectionMode::Add => assert!(s >= t, "{mode:?} {i}: adding partial coverage keeps at least the larger one"),
                SelectionMode::Subtract => assert!(s >= t, "{mode:?} {i}: subtracting scales the selection, never below the difference"),
                SelectionMode::Intersect if p == m && p > 0.0 => assert!(s < p, "{mode:?} {i}: intersecting a partial selection with itself narrows it"),
                SelectionMode::Intersect => assert!(s <= t, "{mode:?} {i}: intersecting keeps no more than the smaller one"),
                SelectionMode::Replace => assert_eq!(s, t),
            }
        }
    }
}

#[test]
fn unusual_selection_formats_keep_their_float_behavior() {
    let area = Rect::new(-2, -1, 3, 2);
    for sample in SampleType::ALL {
        for color in [ColorMode::Grayscale, ColorMode::Rgb] {
            let mut old = Surface::with_default(PixelFormat::new(color, sample, false), &vec![0.123; if color == ColorMode::Rgb { 3 } else { 1 }]);
            old.write_pixel(0, 0, &vec![0.754; old.channels()]);
            for mode in MODES {
                let mask = [0.5; 15];
                assert_eq!(combine(Some(&old), &mask, area, mode), reference(Some(&old), &mask, area, mode));
                if color == ColorMode::Grayscale {
                    assert_eq!(combine_band(Some(&old), &mask, area, mode), reference_band(Some(&old), &mask, area, mode));
                } else {
                    let out = combine_band(Some(&old), &mask, area, mode).unwrap();
                    let inside = reference(Some(&old), &mask, area, mode).unwrap();
                    let expected = inside.pixel(0, 0)[0];
                    let encoded = Surface::with_default(out.format(), &vec![expected; out.channels()]);
                    assert_eq!(out.pixel(0, 0), encoded.pixel(0, 0));
                    if matches!(mode, SelectionMode::Add | SelectionMode::Subtract) {
                        assert_eq!(out.pixel(20, 20), old.pixel(20, 20));
                    }
                }
            }
        }
    }
}

#[test]
fn region_bytes_match_float_bands() {
    let bbox = Rect::new(-257, 255, 258, 258);
    let mask: Vec<u8> = (0..bbox.width() * bbox.height()).map(|i| (i % 256) as u8).collect();
    let floats: Vec<f32> = mask.iter().map(|b| f32::from(*b) / 255.0).collect();
    let region = Region { bbox, mask };
    let mut old = Surface::new(PixelFormat::GRAY8);
    old.fill_rect(Rect::new(-300, 250, 300, 270), &[0.75]);
    for prev in [None, Some(&old)] {
        for mode in MODES {
            assert_eq!(combine_region(prev, Some(&region), mode), reference_band(prev, &floats, bbox, mode));
            assert_eq!(combine_region(prev, None, mode), reference_band(prev, &[], Rect::EMPTY, mode));
        }
    }
}

#[test]
fn tiles_stay_shared_or_are_pruned() {
    let area = Rect::new(0, 0, 768, 256);
    let mut old = Surface::new(PixelFormat::GRAY8);
    old.fill_rect(area, &[1.0]);
    let tc = TileCoord::new(0, 0);
    let unchanged = combine(Some(&old), &[], area, SelectionMode::Add).unwrap();
    assert!(Arc::ptr_eq(unchanged.tile(tc).unwrap(), old.tile(tc).unwrap()));
    let band = Rect::new(257, 1, 260, 3);
    let changed = combine_band(Some(&old), &[1.0; 6], band, SelectionMode::Subtract).unwrap();
    assert!(Arc::ptr_eq(changed.tile(tc).unwrap(), old.tile(tc).unwrap()));
    assert_eq!(changed.pixel(256, 1), vec![1.0]);
    assert_eq!(changed.pixel(257, 1), vec![0.0]);
    assert_eq!(changed.pixel(260, 1), vec![1.0]);
    let full = combine(None, &vec![1.0; 768 * 256], area, SelectionMode::Replace).unwrap();
    assert!(Arc::ptr_eq(full.tile(tc).unwrap(), full.tile(TileCoord::new(1, 0)).unwrap()));
    assert!(combine_band(Some(&old), &vec![1.0; 768 * 256], area, SelectionMode::Subtract).is_none());
    assert!(combine(None, &[], area, SelectionMode::Replace).is_none());
}

#[test]
fn a_scaled_band_matches_scaled_combining_over_the_whole_area() {
    // A layer's transparency loads as a band; with a partial old selection inside the area it
    // must come out as the channel arithmetic over the whole area with zeros outside the band.
    let area = Rect::new(0, 0, 600, 300);
    let band = Rect::new(250, 40, 470, 280);
    let mut old = Surface::new(PixelFormat::GRAY8);
    old.fill_rect(Rect::new(20, 15, 400, 200), &[0.6]);
    let (aw, bw) = (area.width() as usize, band.width() as usize);
    let mask: Vec<f32> = (0..bw * band.height() as usize).map(|i| (i % 97) as f32 / 96.0).collect();
    let mut full = vec![0.0; aw * area.height() as usize];
    for (r, row) in mask.chunks(bw).enumerate() {
        let start = (band.y0 as usize + r) * aw + band.x0 as usize;
        full[start..start + bw].copy_from_slice(row);
    }
    for mode in MODES {
        let want = crate::selection::combine_scaled(Some(&old), &full, area, mode);
        assert_eq!(combine_band_scaled(Some(&old), &mask, band, mode), want, "{mode:?}");
        if matches!(mode, SelectionMode::Add | SelectionMode::Subtract) {
            assert_ne!(combine_band(Some(&old), &mask, band, mode), want, "{mode:?}: min / max differ where both are partial");
        }
    }
}

// A full selection with no tiles: every pixel reads selected, `content_bounds()` is empty.
fn full_tileless() -> Surface {
    Surface::with_default(PixelFormat::GRAY8, &[1.0])
}

#[test]
fn add_to_a_full_tileless_selection_keeps_it_selected() {
    let old = full_tileless();
    let bbox = Rect::new(10, 20, 300, 40);
    let region = Region { bbox, mask: vec![255; (bbox.width() * bbox.height()) as usize] };
    let out = combine_region(Some(&old), Some(&region), SelectionMode::Add).expect("Add must not deselect a full selection");
    for (x, y) in [(0, 0), (15, 25), (299, 39), (1000, 1000), (-5, -5)] {
        assert_eq!(out.pixel(x, y), vec![1.0], "({x}, {y})");
    }
    let floats = vec![1.0; region.mask.len()];
    let banded = combine_band(Some(&old), &floats, bbox, SelectionMode::Add).expect("Add band must not deselect a full selection");
    assert_eq!(banded.pixel(1000, 1000), vec![1.0]);
    let scaled = combine_band_scaled(Some(&old), &floats, bbox, SelectionMode::Add).expect("a scaled Add band must not deselect a full selection");
    assert_eq!(scaled.pixel(1000, 1000), vec![1.0]);
}

#[test]
fn nothing_added_or_subtracted_keeps_a_full_tileless_selection() {
    let old = full_tileless();
    for mode in [SelectionMode::Add, SelectionMode::Subtract] {
        let out = combine_region(Some(&old), None, mode).expect("an empty region must leave the selection as it was");
        assert_eq!(out.pixel(7, 7), vec![1.0], "{mode:?}");
        assert!(combine_band(Some(&old), &[], Rect::EMPTY, mode).is_some(), "band {mode:?}");
    }
    assert!(combine_region(Some(&old), None, SelectionMode::Intersect).is_none());
}

#[test]
fn subtract_from_a_full_tileless_selection_removes_only_the_region() {
    let old = full_tileless();
    let bbox = Rect::new(10, 20, 300, 40);
    let region = Region { bbox, mask: vec![255; (bbox.width() * bbox.height()) as usize] };
    let out = combine_region(Some(&old), Some(&region), SelectionMode::Subtract).expect("the rest stays selected");
    assert_eq!(out.pixel(10, 20), vec![0.0]);
    assert_eq!(out.pixel(299, 39), vec![0.0]);
    for (x, y) in [(9, 20), (300, 39), (10, 40), (0, 0), (1000, 1000)] {
        assert_eq!(out.pixel(x, y), vec![1.0], "({x}, {y})");
    }
    // Intersect keeps only the region.
    let out = combine_region(Some(&old), Some(&region), SelectionMode::Intersect).expect("the region stays selected");
    assert_eq!(out.pixel(10, 20), vec![1.0]);
    assert_eq!(out.pixel(0, 0), vec![0.0]);
}

#[test]
fn unusual_full_tileless_selection_keeps_the_rest_on_add() {
    let old = Surface::with_default(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false), &[1.0]);
    let bbox = Rect::new(0, 0, 4, 4);
    let region = Region { bbox, mask: vec![255; 16] };
    let out = combine_region(Some(&old), Some(&region), SelectionMode::Add).expect("Add must not deselect a full selection");
    assert_eq!(out.pixel(100, 100), vec![1.0]);
    assert!(combine_region(Some(&old), None, SelectionMode::Subtract).is_some());
    assert!(combine_band(Some(&old), &[1.0; 16], bbox, SelectionMode::Add).is_some());
}

/// Run only in release on CI: compares the former implementation, including dense reads and
/// band writeback, against the byte path with identical 36 MP inputs and exact output checks.
#[test]
#[ignore = "36 MP release performance comparison; run on GitHub Actions"]
fn gray8_combining_release_comparison() {
    use std::{hint::black_box, time::Instant};
    let area = Rect::new(0, 0, 6000, 6000);
    let mut old = Surface::new(PixelFormat::GRAY8);
    old.fill_rect(Rect::new(100, 100, 5900, 5900), &[0.75]);
    println!("36 MP; median of three release runs including allocation; exact output checks; previous dense mask alone = 144000000 bytes");
    for (case, size) in [("sparse", 50), ("dense", 4000), ("full", 6000)] {
        let mut mask = vec![0.0; 6000 * 6000];
        let start = (6000 - size) / 2;
        for row in mask.as_chunks_mut::<6000>().0.iter_mut().skip(start).take(size) {
            row[start..start + size].fill(0.5);
        }
        for mode in MODES {
            for band in [false, true] {
                let baseline = if band { reference_band } else { reference };
                let direct = if band { combine_band } else { combine };
                assert_eq!(direct(Some(&old), &mask, area, mode), baseline(Some(&old), &mask, area, mode));
                let mut medians = [0.0; 2];
                for (median, op) in medians.iter_mut().zip([baseline, direct]) {
                    let mut runs = [0.0; 3];
                    for ms in &mut runs {
                        let start = Instant::now();
                        let out = black_box(op(Some(black_box(&old)), black_box(&mask), area, mode));
                        *ms = start.elapsed().as_secs_f64() * 1000.0;
                        drop(out);
                    }
                    runs.sort_by(f64::total_cmp);
                    *median = runs[1];
                }
                println!("{case} {mode:?} band={band}: old={:.2}ms new={:.2}ms speedup={:.2}x exact=true", medians[0], medians[1], medians[0] / medians[1]);
            }
        }
    }
}

/// A band no machine has the memory for is an error in every mode and for every kind of earlier
/// selection, not an abort and not a half-built selection (#13052).
#[test]
fn a_band_that_cannot_be_had_is_an_error_not_an_abort() {
    use crate::selection::try_combine_band;
    let band = Rect::new(-1_500_000_000, -1_500_000_000, 1_500_000_000, 1_500_000_000);
    let mut grey = Surface::new(PixelFormat::GRAY8);
    grey.fill_rect(Rect::new(10, 10, 60, 40), &[1.0]);
    let mut unusual = Surface::new(PixelFormat::GRAY8.with_sample(SampleType::F32));
    unusual.fill_rect(Rect::new(10, 10, 60, 40), &[1.0]);
    for old in [None, Some(&grey), Some(&unusual)] {
        for mode in MODES {
            let got = try_combine_band(old, &[], band, mode);
            if old.is_none() && matches!(mode, SelectionMode::Subtract | SelectionMode::Intersect) {
                // Nothing to subtract from or intersect with: nothing is built.
                assert_eq!(got, Ok(None), "{mode:?}");
                continue;
            }
            assert!(
                matches!(got, Err(AllocationError::NotEnoughMemory { .. } | AllocationError::SizeOverflow)),
                "{mode:?} with {}: {:?}",
                old.map_or("no selection", |s| if s.format() == PixelFormat::GRAY8 { "an 8-bit grey one" } else { "an unusual one" }),
                got.map(|s| s.map(|s| s.tile_count()))
            );
        }
    }
    assert_eq!(grey.content_bounds(), Rect::new(10, 10, 60, 40), "the earlier selection is untouched");
}

/// The fallible entry point gives what the aborting one gives when the memory is there.
#[test]
fn the_fallible_band_matches_the_aborting_one() {
    use crate::selection::try_combine_band;
    let band = Rect::new(-300, -20, 400, 90);
    let mask: Vec<f32> = (0..band.width() * band.height()).map(|i| (i % 7) as f32 / 6.0).collect();
    let mut grey = Surface::new(PixelFormat::GRAY8);
    grey.fill_rect(Rect::new(-500, 10, 100, 60), &[0.6]);
    for mode in MODES {
        assert_eq!(try_combine_band(Some(&grey), &mask, band, mode), Ok(combine_band(Some(&grey), &mask, band, mode)), "{mode:?}");
    }
}
