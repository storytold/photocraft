//! Find Dark & Light Colors (#28043): the ends come from the image's darkest and lightest colours, checked against
//! the ten colours read in the reference application and on images with nothing to stretch.

use super::{Error, Kind, analyze};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::{Interrupt, Surface};

const AREA: Rect = Rect { x0: 0, y0: 0, x1: 340, y1: 120 };

/// The two halves of the measured document: 17 colour strips, and 17 gray ones with one brown among them.
fn strips() -> [Vec<[i32; 3]>; 2] {
    let top = (0..17).map(|i| [60 + 6 * i, 50 + 5 * i, 30 + 4 * i]).collect();
    let bottom = (0..17).map(|i| if i == 8 { [130, 110, 100] } else { [70 + 5 * i; 3] }).collect();
    [top, bottom]
}

fn image(sample: SampleType, halves: &[Vec<[i32; 3]>; 2]) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, sample, true));
    for (half, colours) in halves.iter().enumerate() {
        for (i, c) in colours.iter().enumerate() {
            let (x, y) = (i as i32 * 20, half as i32 * 60);
            let [r, g, b] = c.map(|v| v as f32 / 255.0);
            s.fill_rect(Rect::new(x, y, x + 20, y + 60), &[r, g, b, 1.0]);
        }
    }
    s
}

/// Input black and white of each channel in levels; the gamma must be 1.
fn ends(s: &Surface, area: Rect) -> [[f32; 2]; 3] {
    analyze(s, area, Kind::DarkLight, &Interrupt::NONE).unwrap().map(|[black, white, gamma]| {
        assert_eq!(gamma, 1.0);
        assert!(black >= 0.0 && white <= 1.0 && white - black >= 1.99 / 255.0, "black {black}, white {white}");
        [black * 255.0, white * 255.0]
    })
}

fn stretched(c: [i32; 3], ends: &[[f32; 2]; 3]) -> [i32; 3] {
    std::array::from_fn(|i| (((c[i] as f32 - ends[i][0]) / (ends[i][1] - ends[i][0])).clamp(0.0, 1.0) * 255.0).round() as i32)
}

#[test]
fn the_ten_measured_colours_come_out_within_two_levels() {
    let halves = strips();
    let measured: [(usize, usize, [i32; 3]); 10] = [
        (0, 0, [0, 0, 0]),
        (0, 4, [64, 48, 32]),
        (0, 8, [128, 95, 63]),
        (0, 12, [191, 143, 95]),
        (0, 16, [255, 191, 127]),
        (1, 0, [27, 48, 79]),
        (1, 4, [80, 95, 119]),
        (1, 8, [186, 143, 138]),
        (1, 12, [186, 191, 198]),
        (1, 16, [239, 238, 237]),
    ];
    for sample in SampleType::ALL {
        let found = ends(&image(sample, &halves), AREA);
        for (half, i, want) in measured {
            let got = stretched(halves[half][i], &found);
            assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 2), "{sample:?}, half {half}, strip {i}: {got:?}, want {want:?}");
        }
    }
}

#[test]
fn the_ends_follow_the_image() {
    let found = ends(&image(SampleType::U8, &strips()), AREA);
    let moved = strips().map(|half| half.into_iter().map(|c| c.map(|v| v + 40)).collect());
    let after = ends(&image(SampleType::U8, &moved), AREA);
    for (a, b) in found.iter().zip(after) {
        assert!((b[0] - a[0] - 40.0).abs() < 0.01 && (b[1] - a[1] - 40.0).abs() < 0.01, "40 levels brighter: {found:?}, then {after:?}");
    }
    // The order of the strips is not part of the rule.
    let turned = strips().map(|half| half.into_iter().rev().collect());
    assert_eq!(ends(&image(SampleType::U8, &turned), AREA), found);
}

#[test]
fn darkest_and_lightest_colour_become_neutral_and_no_channel_is_cut() {
    // A bluish shadow, a yellowish light, and a red that is brighter in its channel than the light.
    let (dark, light) = ([20, 25, 45], [200, 190, 150]);
    let halves = [vec![dark, [90, 80, 85], light], vec![[230, 60, 60], [100, 120, 110], [60, 70, 90]]];
    let found = ends(&image(SampleType::U8, &halves), Rect::new(0, 0, 60, 120));
    assert_eq!(stretched(dark, &found), [0, 0, 0]);
    let [r, g, b] = stretched(light, &found);
    assert!((r - g).abs() <= 1 && (g - b).abs() <= 1, "the lightest colour is neutral: {r}, {g}, {b}");
    assert!((found[0][1] - 230.0).abs() < 0.01, "the brightest red is the end of its channel: {found:?}");
    for (channel, [black, white]) in found.iter().enumerate() {
        for c in halves.iter().flatten() {
            assert!((*black..=*white + 0.01).contains(&(c[channel] as f32)), "{c:?} is cut in channel {channel}: {found:?}");
        }
    }
    // The same below the darkest colour: a green with less blue than the shadow lengthens every channel.
    let dark = [80, 85, 105];
    let found = ends(&image(SampleType::U8, &[vec![dark, light], vec![[120, 160, 95], [120, 120, 120]]]), Rect::new(0, 0, 40, 120));
    assert!((found[2][0] - 95.0).abs() < 0.01, "{found:?}");
    let [r, g, b] = stretched(dark, &found);
    assert!(r > 0 && (r - g).abs() <= 2 && (g - b).abs() <= 2, "the darkest colour is neutral, not black: {r}, {g}, {b}");
}

#[test]
fn a_few_stray_pixels_do_not_move_the_ends() {
    let mut s = image(SampleType::U8, &strips());
    let found = ends(&s, AREA);
    // 0.1 % of 40800 pixels are 40.
    s.fill_rect(Rect::new(200, 60, 220, 61), &[1.0, 1.0, 1.0, 1.0]);
    s.fill_rect(Rect::new(200, 70, 220, 71), &[0.0, 0.0, 0.0, 1.0]);
    assert_eq!(ends(&s, AREA), found);
}

/// Two colours of one brightness have no darkest and lightest one, and stray black and white pixels are not taken for them.
#[test]
fn a_few_stray_pixels_do_not_stretch_colours_of_one_brightness() {
    let mut s = image(SampleType::U8, &[vec![[128; 3]; 17], vec![[150, 118, 121]; 17]]);
    let found = ends(&s, AREA);
    assert_eq!(found.map(|channel| channel.map(|v| v.round() as i32)), [[128, 150], [118, 128], [121, 128]], "each channel's own ends");
    s.fill_rect(Rect::new(200, 60, 220, 61), &[1.0, 1.0, 1.0, 1.0]);
    s.fill_rect(Rect::new(200, 70, 220, 71), &[0.0, 0.0, 0.0, 1.0]);
    assert_eq!(ends(&s, AREA), found);
}

#[test]
fn one_colour_and_empty_layers_give_valid_ends() {
    let area = Rect::new(0, 0, 8, 8);
    for colour in [[0.0, 0.0, 0.0], [1.0, 1.0, 1.0], [0.4, 0.2, 0.9], [1.0, 0.0, 0.0]] {
        let mut s = Surface::new(PixelFormat::RGBA8);
        s.fill_rect(area, &[colour[0], colour[1], colour[2], 1.0]);
        ends(&s, area);
        // A second colour one level away is the narrowest image there is.
        s.fill_rect(Rect::new(0, 0, 4, 8), &[colour[0], (colour[1] - 1.0 / 255.0).abs(), colour[2], 1.0]);
        ends(&s, area);
    }
    let empty = Surface::new(PixelFormat::RGBA8);
    assert_eq!(ends(&empty, area), [[0.0, 255.0]; 3]);
    assert_eq!(ends(&empty, Rect::new(0, 0, 0, 0)), [[0.0, 255.0]; 3]);
}

/// Where the darker colour is the brighter one in a channel there is no line to follow in that channel.
#[test]
fn colours_that_cross_in_a_channel_give_valid_ends() {
    for (a, b) in [([0, 0, 255], [255, 255, 0]), ([10, 10, 200], [250, 250, 199]), ([0, 0, 255], [255, 0, 0]), ([200, 0, 0], [0, 200, 1])] {
        ends(&image(SampleType::U8, &[vec![a], vec![b]]), Rect::new(0, 0, 20, 120));
        ends(&image(SampleType::U8, &[vec![a, [255; 3]], vec![b, [0; 3]]]), Rect::new(0, 0, 40, 120));
    }
}

/// A channel that is almost the same in both colours keeps its own ends and doesn't hold back the other two.
#[test]
fn a_channel_with_hardly_any_gap_leaves_the_others_stretched() {
    let (dark, light) = ([20, 25, 45], [200, 210, 46]);
    let halves = [vec![dark, light], vec![[100, 100, 40], [100, 100, 250]]];
    let found = ends(&image(SampleType::U8, &halves), Rect::new(0, 0, 40, 120));
    assert_eq!(stretched(dark, &found)[..2], [0, 0], "{found:?}");
    assert_eq!(stretched(light, &found)[..2], [255, 255], "{found:?}");
    assert_eq!(found[2].map(f32::round), [40.0, 250.0], "blue keeps its own ends");
    // The same where the clip leaves blue one level, although the two colours differ in it.
    let mut s = image(SampleType::U8, &[vec![[20, 20, 100]; 17], vec![[20, 20, 100]; 17]]);
    s.fill_rect(Rect::new(0, 0, 35, 1), &[200.0 / 255.0, 200.0 / 255.0, 200.0 / 255.0, 1.0]);
    s.fill_rect(Rect::new(0, 1, 30, 2), &[1.0, 1.0, 100.0 / 255.0, 1.0]);
    let found = ends(&s, AREA);
    assert!(found[..2].iter().all(|[black, white]| *black > 0.0 && *white < 255.0), "red and green are stretched: {found:?}");
    // The same where red's range is narrow, but one of the two colours lies far outside it.
    let area = Rect::new(0, 0, 100, 20);
    let mut s = Surface::new(PixelFormat::RGBA8);
    let mut fill = |r: Rect, c: [i32; 3]| s.fill_rect(r, &[c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0, 1.0]);
    fill(Rect::new(0, 0, 100, 10), [100, 130, 130]);
    fill(Rect::new(0, 10, 100, 20), [101, 140, 140]);
    fill(Rect::new(0, 0, 2, 1), [100, 0, 0]);
    fill(Rect::new(2, 0, 3, 1), [200, 70, 70]);
    fill(Rect::new(0, 10, 2, 11), [100, 255, 255]);
    fill(Rect::new(2, 10, 3, 11), [204, 160, 160]);
    let found = ends(&s, area);
    assert_eq!([found[1], found[2]].map(|c| c.map(f32::round)), [[70.0, 160.0]; 2], "red doesn't hold back green and blue: {found:?}");
}

#[test]
fn the_other_algorithms_keep_their_ends_on_the_same_image() {
    let s = image(SampleType::U8, &strips());
    let levels = |kind| analyze(&s, AREA, kind, &Interrupt::NONE).unwrap().map(|r| [(r[0] * 255.0).round() as i32, (r[1] * 255.0).round() as i32]);
    assert_eq!(levels(Kind::Tone), [[60, 156], [50, 150], [30, 150]]);
    assert_eq!(levels(Kind::Contrast), [[30, 156]; 3]);
    assert_eq!(levels(Kind::Color), [[60, 156], [50, 150], [30, 150]]);
    assert_eq!(analyze(&s, AREA, Kind::DarkLight, &Interrupt::cancel_only(&|| true)), Err(Error::Cancelled));
}
