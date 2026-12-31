//! Crop and Straighten Photos on scans with different contrasts (#29945).

use crate::scancrop::{FoundPhoto, find_photos};

fn scan(background: u8, light: u8, widths: [usize; 2]) -> Vec<FoundPhoto> {
    let grey = |level: u8| {
        let v = f32::from(level) / 255.0;
        [v, v, v, 1.0]
    };
    let [a, b] = widths;
    let mut px = vec![grey(background); 240 * 100];
    for y in 20..80 {
        let row = &mut px[y * 240..][..240];
        row[10..10 + a].fill(grey(light));
        if b > 0 {
            // A soft edge on the dark print, well above the minimum contrast.
            row[129..131 + b].fill(grey(216));
            row[130..130 + b].fill(grey(72));
        }
    }
    find_photos(240, 100, &px)
}

#[test]
fn each_print_keeps_its_own_edges_beside_one_of_another_contrast() {
    for [a, b] in [[40, 90], [90, 40]] {
        for level in [185, 196] {
            let light = scan(236, level, [a, 0]);
            let dark = scan(236, level, [0, b]);
            assert_eq!((light.len(), dark.len()), (1, 1));
            assert_eq!(dark[0].width, b as f64, "the fringe is outside the photo");
            let together = scan(236, level, [a, b]);
            assert_eq!(together.len(), 2, "{a} and {b}: {together:?}");
            for (photo, alone) in together.iter().zip([light[0], dark[0]]) {
                assert_eq!((photo.center, photo.width, photo.height), (alone.center, alone.width, alone.height));
            }
        }
    }
    assert!(scan(240, 235, [90, 0]).is_empty());
    assert_eq!(scan(240, 235, [90, 40]), scan(240, 235, [0, 40]));
}

fn rect(px: &mut [[f32; 4]], w: usize, [x, y, rw, rh]: [usize; 4], level: f32) {
    for row in y..y + rh {
        px[row * w + x..][..rw].fill([level, level, level, 1.0]);
    }
}

fn white(w: usize, h: usize) -> Vec<[f32; 4]> {
    vec![[1.0; 4]; w * h]
}

/// Prints joined by a soft margin at the minimum contrast stay apart (the scan-wide threshold excludes the margin).
#[test]
fn a_soft_margin_does_not_join_prints_or_cost_the_lighter_one() {
    let mut px = white(800, 600);
    rect(&mut px, 800, [100, 100, 200, 150], 0.83);
    rect(&mut px, 800, [308, 100, 2, 150], 0.92);
    rect(&mut px, 800, [310, 100, 200, 150], 0.55);
    rect(&mut px, 800, [100, 280, 300, 300], 0.83);
    let found = find_photos(800, 600, &px);
    assert_eq!(found.len(), 3, "{found:?}");
    assert!(found.iter().all(|p| p.width < 305.0 && p.height < 305.0), "{found:?}");
}

#[test]
fn dust_outside_the_prints_does_not_erase_them() {
    let mut px = white(800, 600);
    rect(&mut px, 800, [100, 200, 100, 100], 0.83);
    rect(&mut px, 800, [500, 200, 100, 100], 0.83);
    for y in (20..580).step_by(14) {
        for x in (20..780).step_by(14) {
            if y + 14 > 200 && y < 314 && ((x + 14 > 100 && x < 214) || (x + 14 > 500 && x < 614)) {
                continue;
            }
            px[y * 800 + x] = [0.0, 0.0, 0.0, 1.0];
        }
    }
    assert_eq!(find_photos(800, 600, &px).len(), 2);
}

#[test]
fn a_faint_band_at_the_edge_stays_out_of_the_crop() {
    let mut px = white(800, 600);
    rect(&mut px, 800, [0, 0, 3, 600], 0.83);
    rect(&mut px, 800, [8, 225, 200, 150], 0.70);
    rect(&mut px, 800, [450, 225, 200, 150], 0.50);
    let found = find_photos(800, 600, &px);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found.iter().all(|p| p.width < 205.0 && p.height < 155.0), "{found:?}");
}

#[test]
fn a_soft_margin_does_not_merge_a_print_missed_by_the_scan_wide_cut() {
    let (w, h) = (800, 600);
    let mut px = white(w, h);
    rect(&mut px, w, [100, 100, 200, 150], 0.83);
    rect(&mut px, w, [310, 100, 200, 150], 0.20);
    let clean = find_photos(w, h, &px);
    assert_eq!(clean.len(), 2, "{clean:?}");
    rect(&mut px, w, [308, 100, 2, 150], 0.92);
    assert_eq!(find_photos(w, h, &px), clean);
}

#[test]
fn a_faint_band_stays_out_of_a_print_missed_by_the_scan_wide_cut() {
    for (h, x, y, scale) in [(600, 8, 225, 1), (600, 0, 225, 1), (500, 0, 225, 1), (1600, 0, 533, 2)] {
        let w = 800 * scale;
        let mut px = white(w, h);
        rect(&mut px, w, [x, y, 200 * scale, 150 * scale], 0.83);
        rect(&mut px, w, [450 * scale, y, 200 * scale, 150 * scale], 0.20);
        let clean = find_photos(w, h, &px);
        assert_eq!(clean.len(), 2, "{clean:?}");
        for row in px.chunks_exact_mut(w) {
            for p in &mut row[..3 * scale] {
                if p[0] == 1.0 {
                    *p = [0.83, 0.83, 0.83, 1.0];
                }
            }
        }
        assert_eq!(find_photos(w, h, &px), clean, "print starts at ({x}, {y}) on {w} × {h}");
    }
}

#[test]
fn a_dark_interior_does_not_replace_the_light_print_around_it() {
    for (w, h, light, interior, dark) in [
        (800, 600, ([50, 50, 400, 300], 0.83), ([150, 100, 100, 50], 0.20), ([550, 400, 200, 150], 0.20)),
        (400, 200, ([20, 30, 120, 140], 0.75), ([65, 60, 30, 80], 0.30), ([240, 30, 120, 140], 0.10)),
    ] {
        let mut px = white(w, h);
        rect(&mut px, w, light.0, light.1);
        rect(&mut px, w, interior.0, interior.1);
        let alone = find_photos(w, h, &px);
        assert_eq!(alone.len(), 1, "{alone:?}");
        assert_eq!((alone[0].width, alone[0].height), (light.0[2] as f64, light.0[3] as f64));
        rect(&mut px, w, dark.0, dark.1);
        let together = find_photos(w, h, &px);
        assert_eq!(together.len(), 2, "{together:?}");
        assert_eq!(together[0], alone[0]);
    }
}

/// A soft edge whose distance lies in the upper half of the background bin is no part of the print.
#[test]
fn a_fringe_in_the_upper_half_of_the_background_bin_is_left_out() {
    for fringe in [0.82f32, 0.825, 0.83] {
        let mut px = white(240, 100);
        rect(&mut px, 240, [129, 20, 42, 60], fringe);
        rect(&mut px, 240, [130, 20, 40, 60], 0.20);
        let alone = find_photos(240, 100, &px);
        assert_eq!(alone.len(), 1);
        assert_eq!(alone[0].width, 40.0, "fringe {fringe}");
        rect(&mut px, 240, [10, 20, 40, 60], 0.68);
        let pair = find_photos(240, 100, &px);
        assert_eq!(pair.len(), 2, "fringe {fringe}");
        assert_eq!(pair[1].width, 40.0, "fringe {fringe}");
    }
}

#[test]
fn a_soft_gap_between_prints_of_a_scan_stays_open() {
    let g = |v: f32| v / 255.0;
    let mut px = vec![[g(236.0); 4]; 400 * 150];
    for (x, w, level) in [(20, 60, 72.0), (80, 10, 220.0), (90, 80, 90.0), (240, 120, 185.0)] {
        for y in 30..120 {
            px[y * 400 + x..][..w].fill([g(level), g(level), g(level), 1.0]);
        }
    }
    let mut widths: Vec<f64> = find_photos(400, 150, &px).iter().map(|p| p.width).collect();
    widths.sort_by(f64::total_cmp);
    assert_eq!(widths, [60.0, 80.0, 120.0]);
}

fn sorted_widths(found: &[FoundPhoto]) -> Vec<f64> {
    let mut widths: Vec<f64> = found.iter().map(|p| p.width).collect();
    widths.sort_by(f64::total_cmp);
    widths
}

/// The dots of one half of a print stay with it when a soft margin makes closing bridge the gap to another print.
#[test]
fn the_dotted_half_of_a_print_beside_a_soft_margin_stays_in_the_print() {
    let mut px = white(800, 600);
    rect(&mut px, 800, [200, 100, 100, 150], 0.83);
    for (x, y) in (100..250).step_by(3).flat_map(|y| (100..200).step_by(3).map(move |x| (x, y))) {
        px[y * 800 + x] = [0.83, 0.83, 0.83, 1.0];
    }
    rect(&mut px, 800, [308, 100, 2, 150], 0.92);
    rect(&mut px, 800, [310, 100, 200, 150], 0.55);
    rect(&mut px, 800, [100, 280, 300, 300], 0.83);
    let found = find_photos(800, 600, &px);
    assert_eq!(sorted_widths(&found), [200.0, 200.0, 300.0], "{found:?}");
}

/// Narrow gaps inside one print do not split it, even beside a print of another contrast.
#[test]
fn a_white_line_inside_a_print_does_not_split_it() {
    let mut px = white(800, 600);
    rect(&mut px, 800, [100, 100, 400, 300], 0.2);
    rect(&mut px, 800, [299, 100, 2, 300], 1.0);
    let found = find_photos(800, 600, &px);
    assert_eq!(sorted_widths(&found), [400.0], "{found:?}");
    rect(&mut px, 800, [560, 450, 200, 100], 0.83);
    let found = find_photos(800, 600, &px);
    assert_eq!(sorted_widths(&found), [200.0, 400.0], "{found:?}");
}

#[test]
fn a_faint_wider_band_stays_out_of_the_crop_of_a_nearby_print() {
    let mut px = white(800, 600);
    rect(&mut px, 800, [0, 0, 7, 600], 0.83);
    rect(&mut px, 800, [12, 225, 200, 150], 0.70);
    rect(&mut px, 800, [450, 225, 200, 150], 0.50);
    let found = find_photos(800, 600, &px);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found.iter().all(|p| p.width < 205.0 && p.height < 155.0), "{found:?}");
}

#[test]
fn a_gap_that_is_a_little_lighter_does_not_join_the_prints_beside_a_darker_one() {
    let mut px = white(800, 600);
    rect(&mut px, 800, [100, 100, 90, 150], 0.83);
    rect(&mut px, 800, [100, 100, 40, 150], 0.70);
    rect(&mut px, 800, [150, 100, 40, 150], 0.70);
    rect(&mut px, 800, [450, 300, 200, 150], 0.50);
    let found = find_photos(800, 600, &px);
    assert_eq!(sorted_widths(&found), [40.0, 40.0, 200.0], "{found:?}");
}

#[test]
fn a_soft_margin_that_touches_a_light_print_does_not_cost_the_print() {
    let mut px = white(800, 600);
    rect(&mut px, 800, [100, 100, 200, 150], 0.83);
    rect(&mut px, 800, [300, 100, 10, 150], 0.92);
    rect(&mut px, 800, [310, 100, 200, 150], 0.55);
    let found = find_photos(800, 600, &px);
    assert_eq!(sorted_widths(&found), [200.0, 200.0], "{found:?}");
}

#[test]
fn a_light_patch_inside_a_dark_print_is_no_print() {
    let mut px = white(800, 600);
    rect(&mut px, 800, [100, 100, 400, 300], 0.20);
    rect(&mut px, 800, [200, 150, 150, 100], 0.83);
    rect(&mut px, 800, [560, 450, 200, 100], 0.83);
    let found = find_photos(800, 600, &px);
    assert_eq!(sorted_widths(&found), [200.0, 400.0], "{found:?}");
}

#[test]
fn a_wide_soft_strip_between_prints_is_no_print() {
    let mut px = white(800, 600);
    rect(&mut px, 800, [100, 100, 150, 400], 0.50);
    rect(&mut px, 800, [250, 0, 20, 600], 0.92);
    rect(&mut px, 800, [270, 100, 150, 400], 0.50);
    rect(&mut px, 800, [500, 100, 150, 400], 0.83);
    let found = find_photos(800, 600, &px);
    assert_eq!(sorted_widths(&found), [150.0, 150.0, 150.0], "{found:?}");
}
