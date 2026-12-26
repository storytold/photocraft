use super::*;

#[test]
fn two_in_phase_square_generators_double_the_displacement() {
    let bounds = Rect::new(0, 0, 64, 64);
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: false };
    let mut src = Image::new(bounds, 3);
    for (i, px) in src.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        px[0] = (i % 64) as f32 / 63.0;
        px[1] = (i / 64) as f32 / 63.0;
    }
    // Both generators are in the positive half of their cycle here.
    let render = |generators| {
        let wave = FilterParams::Wave {
            generators,
            wavelength_min: 999.0,
            wavelength_max: 999.0,
            amplitude_min: 10.0,
            amplitude_max: 10.0,
            wave_type: WaveType::Square,
            undefined: UndefinedAreas::Repeat,
            seed: 7,
        };
        kernel(&wave, &src, Rect::new(32, 32, 33, 33), &ctx)
    };
    let single = render(1);
    let both = render(2);
    for axis in 0..2 {
        let origin = src.px(32, 32)[axis];
        let shift = single[axis] - origin;
        assert!(shift > 0.0);
        assert!((both[axis] - origin - 2.0 * shift).abs() < 1e-5);
    }
}
