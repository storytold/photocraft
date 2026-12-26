use super::*;

#[test]
fn wave_wrap_repeats_the_last_pixel_at_each_seam() {
    let bounds = Rect::new(10, -5, 14, -1);
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: false };
    let mut src = Image::new(bounds, 3);
    for (i, pixel) in src.data.chunks_exact_mut(3).enumerate() {
        pixel[0] = (i % 4) as f32 / 3.0;
        pixel[1] = (i / 4) as f32 / 3.0;
    }
    // This square wave samples a quarter pixel left and a quarter pixel down throughout.
    let render = |undefined, amplitude| {
        let wave = FilterParams::Wave {
            generators: 1,
            wavelength_min: 999.0,
            wavelength_max: 999.0,
            amplitude_min: amplitude,
            amplitude_max: amplitude,
            wave_type: WaveType::Square,
            undefined,
            seed: 1,
        };
        kernel(&wave, &src, bounds, &ctx)
    };
    let wrapped = render(UndefinedAreas::Wrap, 0.25);
    let repeated = render(UndefinedAreas::Repeat, 0.25);
    let last = src.px(13, -2);
    for (i, pixel) in wrapped.chunks_exact(3).enumerate() {
        let ordinary = &repeated[i * 3..][..3];
        assert_eq!(pixel[0], if i % 4 == 0 { last[0] } else { ordinary[0] });
        assert_eq!(pixel[1], if i / 4 == 3 { last[1] } else { ordinary[1] });
    }
    // One representable step before the first column is a rounding error.
    let almost_stationary = render(UndefinedAreas::Wrap, 1.0e-6);
    assert_eq!(almost_stationary[0], src.data[0]);
}
