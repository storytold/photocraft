use super::*;

/// Filters the centre of a flat image of `background` whose centre pixel is `speck`; the last
/// channel is alpha.
fn centre(mode: ColorMode, radius: f32, background: &[f32], speck: &[f32]) -> Vec<f32> {
    let rect = Rect::new(0, 0, 7, 7);
    let out = Rect::new(3, 3, 4, 4);
    let n = background.len();
    let mut src = Image::new(rect, n);
    for pixel in src.data.chunks_exact_mut(n) {
        pixel.copy_from_slice(background);
    }
    src.data[(3 * 7 + 3) * n..][..n].copy_from_slice(speck);
    let ctx = Ctx { bounds: rect, mode, alpha: true };
    kernel(&FilterParams::DustAndScratches { radius, threshold: 25.0 }, &src, out, &ctx)
}

#[test]
fn one_channel_beyond_the_threshold_replaces_every_colour_channel() {
    for radius in [1.0, 2.0] {
        for (mode, colours) in [(ColorMode::Rgb, 3), (ColorMode::Lab, 3), (ColorMode::Cmyk, 4)] {
            let mut background = vec![0.5; colours];
            background.push(1.0);
            // The first colour channel is an outlier; the others and alpha are close.
            let mut speck = vec![0.52; colours];
            speck[0] = 0.9;
            speck.push(0.98);
            let mut expected = background.clone();
            expected[colours] = 0.98;
            assert_eq!(centre(mode, radius, &background, &speck), expected, "{mode:?} radius {radius}");

            speck[0] = 0.52;
            assert_eq!(centre(mode, radius, &background, &speck), speck, "{mode:?} radius {radius}");

            // Alpha alone beyond the threshold leaves the colour channels as they were.
            speck[colours] = 0.2;
            let mut expected = speck.clone();
            expected[colours] = 1.0;
            assert_eq!(centre(mode, radius, &background, &speck), expected, "{mode:?} radius {radius}");
        }
    }
}

#[test]
fn multichannel_channels_still_decide_alone() {
    let result = centre(ColorMode::Multichannel, 1.0, &[0.5, 0.5, 1.0], &[0.9, 0.52, 1.0]);
    assert_eq!(result, [0.5, 0.52, 1.0]);
}
