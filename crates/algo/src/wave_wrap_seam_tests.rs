use super::*;

#[test]
fn wave_wrap_repeats_the_last_pixel_at_each_seam() {
    let bounds = Rect::new(10, 1_048_576, 14, 1_048_580);
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: false };
    let mut src = Image::new(bounds, 3);
    for (i, pixel) in src.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        pixel[0] = (i % 4) as f32 / 3.0;
        pixel[1] = (i / 4) as f32 / 3.0;
    }
    // Both axes are in the positive half of the square wave throughout.
    let render = |undefined, amplitude| {
        let wave = FilterParams::Wave {
            generators: 1,
            wavelength_min: 999.0,
            wavelength_max: 999.0,
            amplitude_min: amplitude,
            amplitude_max: amplitude,
            wave_type: WaveType::Square,
            undefined,
            seed: 7,
        };
        kernel(&wave, &src, bounds, &ctx)
    };
    let wrapped = render(UndefinedAreas::Wrap, 0.25);
    let repeated = render(UndefinedAreas::Repeat, 0.25);
    let last = src.px(13, bounds.y1 - 1);
    for (i, pixel) in wrapped.as_chunks::<3>().0.iter().enumerate() {
        let ordinary = &repeated[i * 3..][..3];
        assert_eq!(pixel[0], if i % 4 == 3 { last[0] } else { ordinary[0] });
        assert_eq!(pixel[1], if i / 4 == 3 { last[1] } else { ordinary[1] });
    }
    let reversed = render(UndefinedAreas::Wrap, -0.25);
    assert_eq!(reversed[0], last[0]);
    assert_eq!(reversed[1], last[1]);
    // At a large origin the first representable position inside the row
    // still interpolates, even though its offset is within the snap tolerance.
    let inside = render(UndefinedAreas::Wrap, 0.125);
    assert!(inside[1] > src.data[1] && inside[1] < src.px(10, bounds.y0 + 1)[1]);
    // One representable step before the first column is a rounding error.
    let almost_stationary = render(UndefinedAreas::Wrap, -1.0e-6);
    assert_eq!(almost_stationary[0], src.data[0]);
}
