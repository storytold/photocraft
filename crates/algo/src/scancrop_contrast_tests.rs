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
