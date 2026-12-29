//! De-Interlace with Interpolation (#27976): each removed row comes from the four nearest kept rows.

use crate::image::Image;
use crate::video::interpolate_field;
use crate::{Ctx, FilterParams, apply, apply_tiled};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

const FIELDS: [bool; 2] = [false, true];

fn params(eliminate_even: bool) -> FilterParams {
    FilterParams::DeInterlace { eliminate_even, interpolate: true }
}

/// The largest stored value of an integer depth.
fn stored_max(depth: SampleType) -> f64 {
    if depth == SampleType::U8 { 255.0 } else { 65535.0 }
}

/// `value(x, y, channel)`, a stored integer, at every pixel of `area`.
fn image(mode: ColorMode, depth: SampleType, alpha: bool, area: Rect, value: impl Fn(i32, i32, usize) -> i64) -> Surface {
    let format = PixelFormat::new(mode, depth, alpha);
    let mut out = Surface::new(format);
    for y in area.y0..area.y1 {
        for x in area.x0..area.x1 {
            let px: Vec<f32> = (0..format.channels()).map(|c| (value(x, y, c) as f64 / stored_max(depth)) as f32).collect();
            out.fill_rect(Rect::new(x, y, x + 1, y + 1), &px);
        }
    }
    out
}

/// One channel of a pixel column, top to bottom, as stored integers.
fn column(s: &Surface, x: i32, rows: std::ops::Range<i32>, channel: usize) -> Vec<i64> {
    rows.map(|y| (f64::from(s.pixel(x, y)[channel]) * stored_max(s.format().sample)).round() as i64).collect()
}

fn noise(x: i32, y: i32, channel: usize) -> i64 {
    let mut v = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77) ^ (channel as u32 + 1).wrapping_mul(0xC2B2_AE3D);
    v = (v ^ (v >> 15)).wrapping_mul(0x2C1B_3C6D);
    i64::from((v ^ (v >> 13)) & 0xFFFF)
}

/// The rules of the issue for one opaque column on the scale `0..=max`, written out apart from the filter.
fn by_the_rules(rows: &[i64], eliminate_even: bool, max: f64) -> Vec<i64> {
    let kept: Vec<usize> = (0..rows.len()).filter(|r| (r % 2 == 0) == eliminate_even).collect();
    let mut out = rows.to_vec();
    if kept.is_empty() || rows.len() < 2 {
        return out;
    }
    let last = *kept.last().unwrap();
    // Below the last kept row, that row is repeated.
    let k = |row: usize| rows[row.min(last)] as f64;
    let round = |v: f64| (v + 0.5).floor().clamp(0.0, max) as i64;
    for y in (0..rows.len()).filter(|y| !kept.contains(y)) {
        out[y] = match y {
            0 => rows[1],
            _ if y >= 3 => round((-k(y - 3) + 6.0 * k(y - 1) + 6.0 * k(y + 1) - k(y + 3)) / 10.0),
            // Its own original stands in for the row below it.
            2 if rows.len() == 3 => round((rows[1] + rows[2]) as f64 / 2.0),
            _ => round((k(y - 1) + k(y + 1)) / 2.0),
        };
    }
    if last + 1 == rows.len() && rows.len() > 2 {
        out[last] = round((-k(last - 2) + 11.0 * k(last)) / 10.0);
    }
    out
}

fn assert_follows_the_rules(src: &Surface, out: &Surface, bounds: Rect, eliminate_even: bool, what: &str) {
    for x in bounds.x0..bounds.x1 {
        for channel in 0..src.format().channels() - usize::from(src.format().alpha) {
            let before = column(src, x, bounds.y0..bounds.y1, channel);
            let expected = if src.format().sample == SampleType::U8 {
                by_the_rules(&before, eliminate_even, 255.0)
            } else {
                let to_scale = |v: &i64| (*v as f64 * 32768.0 / 65535.0).round() as i64;
                let scaled = by_the_rules(&before.iter().map(to_scale).collect::<Vec<_>>(), eliminate_even, 32768.0);
                // A row no rule touches keeps its stored value, also one between two steps of the scale; a copy does too.
                let recomputed = |y: usize| y > 0 && (y.is_multiple_of(2) != eliminate_even || (y + 1 == before.len() && before.len() > 2));
                (0..before.len())
                    .map(|y| match y {
                        0 if !eliminate_even && before.len() > 1 => before[1],
                        1 if eliminate_even && before.len() == 2 => before[0],
                        _ if recomputed(y) => (scaled[y] as f64 * 65535.0 / 32768.0).round() as i64,
                        _ => before[y],
                    })
                    .collect()
            };
            assert_eq!(column(out, x, bounds.y0..bounds.y1, channel), expected, "{what}: even={eliminate_even}, x={x}, channel={channel}");
        }
    }
}

#[test]
fn a_ramp_keeps_its_slope_down_to_the_last_row() {
    let b = Rect::new(0, 0, 1, 21);
    let src = image(ColorMode::Grayscale, SampleType::U8, false, b, |_, y, _| i64::from(y) * 10 + 7);
    let odd = column(&apply(&src, &params(false), b, b, None), 0, 0..21, 0);
    assert_eq!(odd[..4], [17, 17, 27, 37]);
    assert_eq!(odd[17..], [177, 189, 197, 199]);
    let even = column(&apply(&src, &params(true), b, b, None), 0, 0..21, 0);
    assert_eq!(even[..3], [7, 17, 27]);
    assert_eq!(even[18..], [187, 199, 209]);
}

#[test]
fn opaque_8_bit_noise_follows_the_four_row_formula_at_every_height() {
    for mode in [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Lab] {
        for height in 1..=23 {
            let b = Rect::new(0, 0, 5, height);
            let src = image(mode, SampleType::U8, false, b, |x, y, c| noise(x, y, c) & 0xFF);
            for even in FIELDS {
                assert_follows_the_rules(&src, &apply(&src, &params(even), b, b, None), b, even, &format!("{mode:?}, {height} rows"));
            }
        }
    }
}

#[test]
fn opaque_16_bit_noise_follows_the_formula_on_the_32768_scale() {
    for height in [1, 2, 3, 4, 20, 21] {
        let b = Rect::new(0, 0, 6, height);
        let src = image(ColorMode::Rgb, SampleType::U16, false, b, noise);
        for even in FIELDS {
            assert_follows_the_rules(&src, &apply(&src, &params(even), b, b, None), b, even, &format!("{height} rows"));
        }
    }
}

#[test]
fn rows_at_tile_borders_equal_the_formula() {
    let b = Rect::new(0, 0, 3, 530);
    let src = image(ColorMode::Grayscale, SampleType::U8, false, b, |x, y, c| noise(x, y, c) & 0xFF);
    for even in FIELDS {
        for tile in [1, 2, 7, 256] {
            let out = apply_tiled(&src, &params(even), b, b, None, tile, None);
            assert_follows_the_rules(&src, &out, b, even, &format!("tiles of {tile}"));
        }
        assert_follows_the_rules(&src, &apply(&src, &params(even), b, b, None), b, even, "default tiles");
    }
}

#[test]
fn a_selection_is_rebuilt_as_an_image_of_its_own() {
    let area = Rect::new(0, 0, 4, 24);
    let src = image(ColorMode::Rgb, SampleType::U8, false, area, |x, y, c| noise(x, y, c) & 0xFF);
    // Both parities of the first row; the rows just outside must neither be read nor change.
    for bounds in [Rect::new(1, 3, 3, 20), Rect::new(1, 4, 3, 20), Rect::new(0, 5, 4, 8), Rect::new(0, 6, 4, 8), Rect::new(0, 7, 4, 8)] {
        for even in FIELDS {
            let out = apply(&src, &params(even), area, bounds, None);
            assert_follows_the_rules(&src, &out, bounds, even, &format!("{bounds:?}"));
            for y in area.y0..area.y1 {
                for x in (area.x0..area.x1).filter(|x| !bounds.contains(*x, y)) {
                    assert_eq!(out.pixel(x, y), src.pixel(x, y), "{bounds:?}: outside at {x},{y}");
                }
            }
        }
    }
}

#[test]
fn selections_of_up_to_three_rows_follow_their_own_rules() {
    let rebuilt = |rows: &[i64], even: bool| {
        let b = Rect::new(0, 0, 1, rows.len() as i32);
        let src = image(ColorMode::Grayscale, SampleType::U8, false, b, |_, y, _| rows[y as usize]);
        column(&apply(&src, &params(even), b, b, None), 0, b.y0..b.y1, 0)
    };
    for even in FIELDS {
        assert_eq!(rebuilt(&[40], even), [40], "one row stays");
    }
    assert_eq!(rebuilt(&[40, 90], false), [90, 90]);
    assert_eq!(rebuilt(&[40, 90], true), [40, 40]);
    // The last of three rows is the average of the last two, rounded half up.
    assert_eq!(rebuilt(&[40, 90, 201], false), [90, 90, 146]);
}

#[test]
fn alpha_follows_the_same_formula() {
    let b = Rect::new(0, 0, 1, 21);
    let src = image(ColorMode::Rgb, SampleType::U8, true, b, |_, y, c| if c == 3 { [255, 128, 51][y as usize % 3] } else { 200 });
    let out = apply(&src, &params(false), b, b, None);
    let alpha = column(&out, 0, 0..21, 3);
    assert_eq!([alpha[2], alpha[4], alpha[18], alpha[20]], [192, 158, 69, 136]);
    assert_eq!(column(&out, 0, 0..21, 0), [200; 21], "one colour stays that colour whatever its alpha");
}

#[test]
fn partly_transparent_rows_weight_colour_by_alpha_and_stay_in_range() {
    // Red shows only in rows with little or no alpha, so an unweighted mix would bring it into the rebuilt rows.
    let b = Rect::new(0, 0, 1, 12);
    let src = image(ColorMode::Rgb, SampleType::U8, true, b, |_, y, c| match (c, y % 4 == 3) {
        (0, true) => 255,
        (3, true) => 0,
        (0 | 2, _) => 0,
        _ => 255,
    });
    let out = apply(&src, &params(false), b, b, None);
    // Row 4 is rebuilt from the kept rows 1 and 5 (green, opaque) and 3 and 7 (red, clear): (-1 + 6) / 10.
    assert_eq!(out.pixel(0, 4)[..3], [0.0, 1.0, 0.0]);
    assert_eq!(column(&out, 0, 4..5, 3), [128]);
    let area = Rect::new(0, 0, 40, 40);
    for depth in [SampleType::U8, SampleType::U16] {
        let src = image(ColorMode::Rgb, depth, true, area, |x, y, c| {
            let v = noise(x, y, c);
            // Every third alpha is empty: the outer rows can then outweigh the inner ones.
            if c == 3 && v % 3 == 0 { 0 } else { v & stored_max(depth) as i64 }
        });
        for even in FIELDS {
            let out = apply(&src, &params(even), area, area, None).read_region(area);
            assert!(out.iter().all(|v| (0.0..=1.0).contains(v)), "{depth:?}, even={even}");
        }
    }
}

/// With the transparency locked the old alpha is put back over a rebuilt row, so its colour shows even where the
/// formula gives little alpha or none: outer rows more solid than the inner ones must not turn it black or push it to
/// the limit. The colour is the one the formula gives where every row has the same alpha.
#[test]
fn solid_outer_rows_leave_a_faint_row_the_colour_of_an_opaque_image() {
    let b = Rect::new(0, 0, 1, 8);
    // Rows 1, 3, 5 and 7 are kept, and row 4 is rebuilt from them.
    let rebuilt = |alpha: [i64; 4], red: [i64; 4]| {
        let src = image(ColorMode::Rgb, SampleType::U8, true, b, |_, y, c| match (c, y % 2) {
            (0, 1) => red[y as usize / 2],
            (3, 1) => alpha[y as usize / 2],
            _ => 0,
        });
        let out = apply(&src, &params(false), b, b, None);
        (column(&out, 0, 4..5, 0)[0], column(&out, 0, 4..5, 3)[0])
    };
    // (6 * 255) / 10, and (6 * 100 + 6 * 100) / 10.
    for (red, expected) in [([0, 0, 255, 0], 153), ([0, 100, 100, 0], 120)] {
        assert_eq!(rebuilt([255; 4], red), (expected, 255), "opaque");
        assert_eq!(rebuilt([55, 10, 10, 55], red), (expected, 1), "an alpha of 10 / 10");
        assert_eq!(rebuilt([255, 10, 10, 255], red), (expected, 0), "an alpha below 0");
    }
}

#[test]
fn a_32_bit_image_keeps_the_average_of_two_rows() {
    let b = Rect::new(0, 0, 1, 9);
    let mut src = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, false));
    for y in b.y0..b.y1 {
        src.fill_rect(Rect::new(0, y, 1, y + 1), &[(y * y) as f32 / 16.0; 3]);
    }
    let out = apply(&src, &params(false), b, b, None);
    assert_eq!(out.pixel(0, 4), [(9.0 + 25.0) / 32.0; 3]);
    assert_eq!(out.pixel(0, 8), src.pixel(0, 7), "a removed last row copies the one above");
}

/// Rows are counted from the top of the bounds, which can be further away than an `i32` holds.
#[test]
fn bounds_taller_than_an_i32_give_the_same_last_rows() {
    let values: Vec<f32> = (0..8).map(|y| (noise(0, y, 0) & 0xFF) as f32 / 255.0).collect();
    let last_rows = |top: i32, bounds: Rect, eliminate_even: bool| {
        let src = Image { rect: Rect::new(0, top, 1, top + 8), ch: 1, data: values.clone() };
        let ctx = Ctx { bounds, mode: ColorMode::Grayscale, alpha: false };
        interpolate_field(&src, Rect::new(0, top + 4, 1, top + 8), &ctx, eliminate_even, SampleType::U8)
    };
    for even in FIELDS {
        let near = last_rows(0, Rect::new(0, 0, 1, 8), even);
        assert_eq!(last_rows(i32::MAX - 8, Rect::new(0, -1, 1, i32::MAX), even), near, "even={even}");
    }
}
