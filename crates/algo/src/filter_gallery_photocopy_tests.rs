use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const BLACK: [f32; 3] = [0.0; 3];
const WHITE: [f32; 3] = [1.0; 3];
/// Red of the Background the tests use; the Foreground is black, so red runs from 0 (full ink) to this.
const PAPER: f32 = 0.2;

/// `left` and `right` meet in the middle of a 128 px wide image: the red channel along a row.
fn across_edge(left: [f32; 3], right: [f32; 3], detail: f32, darkness: f32) -> Vec<f32> {
    let b = Rect::new(0, 0, 128, 16);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    for y in b.y0..b.y1 {
        for x in b.x0..b.x1 {
            let [r, g, b] = if x < 64 { left } else { right };
            s.write_pixel(x, y, &[r, g, b, 1.0]);
        }
    }
    let mut e = GalleryEffect::new(GalleryFilter::Photocopy);
    e.set("detail", detail);
    e.set("darkness", darkness);
    e.background = [PAPER, 0.6, 0.8, 1.0];
    let fp = FilterParams::FilterGallery { effects: vec![e] };
    let out = apply_tiled(&s, &fp, b, b, None, 256, Some(b)).read_region(b);
    out.as_chunks::<4>().0.iter().skip(8 * 128).take(128).map(|p| p[0]).collect()
}

fn is_paper(v: f32) -> bool {
    (v - PAPER).abs() < 1e-6
}

#[test]
fn photocopy_inks_only_the_darker_side_of_edges() {
    for darkness in [1.0, 8.0, 50.0] {
        let row = across_edge(BLACK, WHITE, 7.0, darkness);
        assert!(is_paper(row[0]), "flat black stays paper at {darkness}: {}", row[0]);
        assert!(row[64..].iter().all(|&v| is_paper(v)), "the lighter side stays paper at {darkness}");
        // At least 40 % ink; Darkness 1 keeps even this strongest band light.
        assert!(row[63] < 0.6 * PAPER, "a band beside the edge at {darkness}: {}", row[63]);
    }
    assert!(across_edge(BLACK, WHITE, 7.0, 1.0).iter().all(|&v| v > 0.01), "Darkness 1 never reaches the Foreground");
}

#[test]
fn photocopy_detail_sets_the_width_of_the_bands() {
    let width = |detail: f32| across_edge(BLACK, WHITE, detail, 8.0).iter().filter(|&&v| !is_paper(v)).count();
    let (thin, medium, wide) = (width(1.0), width(7.0), width(24.0));
    assert!((1..=2).contains(&thin), "Detail 1 draws a thin outline: {thin}");
    assert!(thin < medium && medium < wide, "{thin} {medium} {wide}");
}

#[test]
fn photocopy_draws_nothing_between_colors_of_equal_average() {
    let row = across_edge([0.8, 0.2, 0.2], [0.2, 0.8, 0.2], 7.0, 50.0);
    assert!(row.iter().all(|&v| is_paper(v)), "{row:?}");
}

/// The test image of #28812, 256 x 256: a gray ramp, four flat patches, black and white halves
/// with a gray square across the border, and an 8 px checker, each 64 rows high.
fn test_image(st: SampleType) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, st, true));
    let patches = [[200.0, 50.0, 50.0], [50.0, 200.0, 50.0], [50.0, 50.0, 200.0], [255.0, 128.0, 0.0]];
    for y in 0..256i32 {
        for x in 0..256i32 {
            let v: [f32; 3] = match y / 64 {
                0 => [x as f32; 3],
                1 => patches[(x / 64) as usize],
                2 if (112..144).contains(&x) && (144..176).contains(&y) => [128.0; 3],
                2 => [if x < 128 { 0.0 } else { 255.0 }; 3],
                _ => [if (x / 8 + y / 8) % 2 == 0 { 0.0 } else { 255.0 }; 3],
            };
            s.write_pixel(x, y, &[v[0] / 255.0, v[1] / 255.0, v[2] / 255.0, 1.0]);
        }
    }
    s
}

/// Photocopy of the test image in black on white: the red channel at 0..=255.
fn photocopy(st: SampleType, detail: f32, darkness: f32) -> impl Fn(i32, i32) -> f32 {
    let b = Rect::new(0, 0, 256, 256);
    let mut e = GalleryEffect::new(GalleryFilter::Photocopy);
    e.set("detail", detail);
    e.set("darkness", darkness);
    e.foreground = [0.0, 0.0, 0.0, 1.0];
    e.background = [1.0, 1.0, 1.0, 1.0];
    let fp = FilterParams::FilterGallery { effects: vec![e] };
    let out = apply_tiled(&test_image(st), &fp, b, b, None, 256, Some(b));
    move |x, y| {
        let mut p = [0.0; 4];
        out.read_pixel(x, y, &mut p);
        p[0] * 255.0
    }
}

/// The black area of the test image below the patches of average 100, `k` rows in from its top edge.
fn black_area(px: &impl Fn(i32, i32) -> f32, k: i32) -> f32 {
    px(32, 128 + k)
}

#[test]
fn photocopy_band_beside_a_mid_tone_is_solid_at_the_defaults() {
    // Reference: 0, 103, 183, 239 at 2, 5, 8, 11 px in, paper from 16 px and in the middle.
    for st in SampleType::ALL {
        let px = photocopy(st, 7.0, 8.0);
        let at = |k| black_area(&px, k);
        assert!(at(2) <= 26.0, "{st:?}: solid at 2 px: {}", at(2));
        assert!((60.0..=160.0).contains(&at(5)), "{st:?}: 5 px: {}", at(5));
        assert!(at(8) <= 215.0, "{st:?}: clearly visible at 8 px: {}", at(8));
        assert!(at(8) > at(5) && at(11) > at(8), "{st:?}: the band fades into the area");
        assert!(at(16) >= 254.0 && at(32) >= 254.0, "{st:?}: paper from 16 px: {} {}", at(16), at(32));
    }
}

#[test]
fn photocopy_wide_bands_meet_in_the_middle_at_detail_24() {
    // Reference: solid to 8 px, 31 at 11 px, 87 at 16 px, 151 in the middle.
    for st in SampleType::ALL {
        let px = photocopy(st, 24.0, 8.0);
        let at = |k| black_area(&px, k);
        assert!(at(8) <= 26.0, "{st:?}: solid at 8 px: {}", at(8));
        assert!(at(16) <= 130.0, "{st:?}: 16 px: {}", at(16));
        assert!((100.0..=200.0).contains(&at(32)), "{st:?}: the middle is visibly gray: {}", at(32));
    }
}

#[test]
fn photocopy_darkness_50_is_solid_with_a_hard_fade() {
    // Reference: solid to 8 px, 155 at 11 px, paper at 16 px.
    for st in SampleType::ALL {
        let px = photocopy(st, 7.0, 50.0);
        let at = |k| black_area(&px, k);
        assert!([2, 5, 8].iter().all(|&k| at(k) <= 10.0), "{st:?}: solid to 8 px: {} {} {}", at(2), at(5), at(8));
        assert!(at(11) > 60.0 && at(16) >= 254.0, "{st:?}: hard fade: {} {}", at(11), at(16));
    }
}

#[test]
fn photocopy_darkness_1_stays_light_and_flat_areas_stay_paper() {
    for st in SampleType::ALL {
        let px = photocopy(st, 7.0, 1.0);
        let darkest = (0..256).flat_map(|y| (0..256).map(move |x| (x, y))).map(|(x, y)| px(x, y)).fold(255.0f32, f32::min);
        assert!(darkest >= 60.0, "{st:?}: Darkness 1 never gets dark: {darkest}");
        assert!(black_area(&px, 2) >= 200.0, "{st:?}: light band at 2 px: {}", black_area(&px, 2));
        for darkness in [1.0, 8.0, 50.0] {
            let px = photocopy(st, 7.0, darkness);
            // The middle of the black area, the white half, and the border between the red and green
            // patches (both of average 100), away from the brighter ramp above and the white half below.
            let flat = [(32, 160), (200, 160)].into_iter().chain((88..120).flat_map(|y| (40..120).map(move |x| (x, y))));
            for (x, y) in flat {
                assert!(px(x, y) >= 254.5, "{st:?} Darkness {darkness}: paper at {x},{y}: {}", px(x, y));
            }
        }
    }
}

#[test]
fn photocopy_wide_strong_bands_do_not_depend_on_the_tiling() {
    // The widest bands with the strongest gain: tiles read far enough around themselves.
    let b = Rect::new(0, 0, 256, 256);
    let mut e = GalleryEffect::new(GalleryFilter::Photocopy);
    e.set("detail", 24.0);
    e.set("darkness", 50.0);
    let fp = FilterParams::FilterGallery { effects: vec![e] };
    let s = test_image(SampleType::F32);
    let whole = apply_tiled(&s, &fp, b, b, None, 256, Some(b)).read_region(b);
    let tiled = apply_tiled(&s, &fp, b, b, None, 32, Some(b)).read_region(b);
    let worst = whole.iter().zip(&tiled).map(|(a, t)| (a - t).abs()).fold(0.0f32, f32::max);
    assert!(worst < 1e-3, "differs across tilings by {worst}");
}
