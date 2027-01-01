//! #30161: Reduce Noise can smooth each colour channel on its own.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{ChannelNoise, FilterParams, NoiseChannels, apply, apply_tiled};

const SIDE: i32 = 96;
const AREA: Rect = Rect { x0: 0, y0: 0, x1: SIDE, y1: SIDE };

/// A flat picture with its own noise in every channel; the alpha channel, if any, is opaque.
fn noisy(mode: ColorMode, alpha: bool) -> Surface {
    let format = PixelFormat::new(mode, SampleType::U8, alpha);
    let n = format.channels();
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let data: Vec<f32> = (0..(SIDE * SIDE) as usize * n)
        .map(|i| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            if alpha && i % n == n - 1 { 1.0 } else { 0.5 + ((state >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * 0.35 }
        })
        .collect();
    let mut surface = Surface::new(format);
    surface.write_region(AREA, &data);
    surface
}

fn settings(strength: f32, preserve_details: f32, channels: NoiseChannels) -> FilterParams {
    FilterParams::ReduceNoise { strength, preserve_details, reduce_color_noise: 0.0, sharpen_details: 0.0, remove_jpeg_artifact: false, channels }
}

fn filtered(src: &Surface, params: &FilterParams) -> Surface {
    apply(src, params, AREA, AREA, None)
}

fn channel(surface: &Surface, c: usize) -> Vec<f32> {
    let n = surface.channels();
    surface.read_region(AREA).chunks_exact(n).map(|px| px[c]).collect()
}

fn deviation(values: &[f32]) -> f32 {
    let mean = values.iter().sum::<f32>() / values.len() as f32;
    (values.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / values.len() as f32).sqrt()
}

const TEN: ChannelNoise = ChannelNoise { strength: 10.0, preserve_details: 60.0 };

#[test]
fn a_channels_strength_smooths_that_channel_alone() {
    let mut red = NoiseChannels::default();
    red.rgb[0] = TEN;
    let mut black = NoiseChannels::default();
    black.cmyk[3] = TEN;
    let mut lightness = NoiseChannels::default();
    lightness.lab[0] = TEN;
    for (mode, channels, smoothed) in [(ColorMode::Rgb, red, 0), (ColorMode::Cmyk, black, 3), (ColorMode::Lab, lightness, 0)] {
        for alpha in [false, true] {
            let src = noisy(mode, alpha);
            let out = filtered(&src, &settings(0.0, 0.0, channels));
            for c in 0..src.channels() {
                let (before, after) = (channel(&src, c), channel(&out, c));
                if c == smoothed {
                    assert!(deviation(&after) < deviation(&before) * 0.5, "{mode:?} channel {c}");
                } else {
                    assert!(before == after, "{mode:?} channel {c} is left as it was");
                }
            }
        }
    }
}

#[test]
fn a_channel_of_another_mode_or_without_strength_changes_nothing() {
    let src = noisy(ColorMode::Rgb, true);
    let mut channels = NoiseChannels::default();
    channels.cmyk[0] = TEN;
    channels.rgb[1] = ChannelNoise { strength: 0.0, preserve_details: 0.0 };
    for strength in [0.0, 6.0] {
        let [with, without] = [channels, NoiseChannels::default()].map(|channels| filtered(&src, &settings(strength, 60.0, channels)).read_region(AREA));
        assert!(with == without, "strength {strength}");
    }
}

#[test]
fn preserve_details_keeps_more_of_a_channel() {
    let src = noisy(ColorMode::Rgb, false);
    let left = |preserve_details| {
        let mut channels = NoiseChannels::default();
        channels.rgb[2] = ChannelNoise { strength: 4.0, preserve_details };
        deviation(&channel(&filtered(&src, &settings(0.0, 0.0, channels)), 2))
    };
    assert!(left(0.0) < left(60.0) && left(60.0) < left(100.0));
}

/// The colour a transparent pixel still stores does not reach the pixels beside it, and it stays itself.
#[test]
fn transparent_pixels_add_no_rim() {
    let format = PixelFormat::new(ColorMode::Rgb, SampleType::U8, true);
    let data: Vec<f32> = (0..SIDE * SIDE).flat_map(|i| if i % SIDE < SIDE / 2 { [0.8, 0.8, 0.8, 1.0] } else { [0.0, 0.0, 0.0, 0.0] }).collect();
    let mut src = Surface::new(format);
    src.write_region(AREA, &data);
    let mut channels = NoiseChannels::default();
    channels.rgb[0] = TEN;
    assert!(channel(&filtered(&src, &settings(0.0, 0.0, channels)), 0) == channel(&src, 0));
}

/// A channel reads the result of the other settings around it, so the tiles must see far enough.
#[test]
fn tiles_give_the_same_pixels_as_the_whole_picture() {
    let src = noisy(ColorMode::Rgb, true);
    let channels = NoiseChannels { rgb: [TEN; 3], ..NoiseChannels::NONE };
    let params = FilterParams::ReduceNoise {
        strength: 10.0,
        preserve_details: 0.0,
        reduce_color_noise: 100.0,
        sharpen_details: 50.0,
        remove_jpeg_artifact: true,
        channels,
    };
    let [whole, tiled] = [256, 16].map(|tile| apply_tiled(&src, &params, AREA, AREA, None, tile, None).read_region(AREA));
    let furthest = whole.iter().zip(&tiled).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
    assert!(furthest < 1.5 / 255.0, "rounding at most, not {furthest}");
}
