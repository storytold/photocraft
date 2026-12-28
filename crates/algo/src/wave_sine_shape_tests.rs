use super::*;

#[test]
fn sine_wave_repeats_after_two_wavelengths_on_both_axes() {
    let bounds = Rect::new(0, 0, 256, 256);
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: false };
    let mut src = Image::new(bounds, 3);
    for (i, pixel) in src.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        pixel[0] = (i % 256) as f32 / 255.0;
        pixel[1] = (i / 256) as f32 / 255.0;
    }
    for (length, amplitude) in [(100, 10.0), (50, 20.0)] {
        let wave = FilterParams::Wave {
            generators: 1,
            wavelength_min: length as f32,
            wavelength_max: length as f32,
            amplitude_min: amplitude,
            amplitude_max: amplitude,
            wave_type: WaveType::Sine,
            undefined: UndefinedAreas::Repeat,
            seed: 1,
        };
        let result = kernel(&wave, &src, bounds, &ctx);
        // Read the two ramps through the centre, away from edge clamping.
        for axis in 0..2 {
            let shift = |t: usize| {
                let i = if axis == 0 { t * 256 + 128 } else { 128 * 256 + t };
                result[i * 3 + axis] * 255.0 - 128.0
            };
            let peak = (0..2 * length).map(|t| shift(t).abs()).fold(0.0, f32::max);
            assert!((peak - amplitude * 25.0 / 32.0).abs() < 0.05, "peak {peak}");
            for t in 0..length {
                assert!((shift(t) + shift(t + length)).abs() < 0.05);
            }
            for t in 0..256 - 2 * length {
                assert!((shift(t) - shift(t + 2 * length)).abs() < 0.05);
            }
        }
    }
}
