//! Small Uniform amounts in RGB8 (#27282), measured on a flat middle gray.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{Distribution, FilterParams, apply_tiled, paint, with_one_channel};

const BOUNDS: Rect = Rect::new(-16, 5, 144, 105);

fn noisy(source: &Surface, amount: f32, mono: bool, tile: i32) -> Vec<f32> {
    let params = FilterParams::AddNoise { amount, distribution: Distribution::Uniform, monochromatic: mono, seed: 31 };
    apply_tiled(source, &params, BOUNDS, BOUNDS, None, tile, Some(BOUNDS)).read_region(BOUNDS)
}

fn gray() -> Surface {
    Surface::with_default(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true), &[128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0])
}

#[test]
fn the_smallest_amount_reaches_the_next_level_without_tinting_monochrome_noise() {
    let source = gray();
    let input = source.read_region(BOUNDS);
    for mono in [false, true] {
        let out = noisy(&source, 0.1, mono, 256);
        assert!(out == noisy(&source, 0.1, mono, 23), "the seed follows the document across tiles");
        let pixels = out.as_chunks::<4>().0;
        let mut raised = 0;
        for &[r, g, b, a] in pixels {
            assert_eq!(a, 1.0);
            if mono {
                assert!(r == g && g == b);
            }
            for value in [r, g, b] {
                assert!(value == input[0] || (value * 255.0).round() == 129.0, "{value}");
                raised += usize::from(value > input[0]);
            }
        }
        let fraction = raised as f32 / (pixels.len() * 3) as f32;
        assert!((0.47..0.53).contains(&fraction), "{fraction}");
    }
}

#[test]
fn one_percent_has_half_as_many_samples_at_either_end() {
    let out = noisy(&gray(), 1.0, false, 64);
    let mut counts = [0; 8];
    for pixel in out.as_chunks::<4>().0 {
        for &sample in &pixel[..3] {
            let level = (sample * 255.0).round() as usize;
            assert!((125..=132).contains(&level), "{level}");
            counts[level - 125] += 1;
        }
    }
    let full = counts.iter().sum::<usize>() as f32 / 7.0;
    for (i, n) in counts.iter().enumerate() {
        let expected = if i == 0 || i == 7 { full * 0.5 } else { full };
        assert!((*n as f32 - expected).abs() < 0.1 * expected, "{counts:?}");
    }
}

#[test]
fn no_extra_level_on_one_channel_a_mask_or_a_non_rgb_documents_rgb_surface() {
    let rgb = gray();
    let input = rgb.read_region(BOUNDS);
    assert!(with_one_channel(|| noisy(&rgb, 0.1, false, 16)) == input);
    assert!(paint::in_document_mode(Some(ColorMode::Indexed), || noisy(&rgb, 0.1, false, 16)) == input);
    let mask = Surface::with_default(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false), &[128.0 / 255.0]);
    assert!(noisy(&mask, 0.1, false, 16) == mask.read_region(BOUNDS));
    assert!(noisy(&rgb, 0.0, false, 16) == input);
}
