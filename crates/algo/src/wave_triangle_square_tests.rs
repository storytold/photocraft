use super::*;

#[test]
fn triangle_and_square_start_at_the_corner_and_ignore_seed_for_fixed_ranges() {
    let bounds = Rect::new(13, -7, 141, 121);
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: false };
    let mut src = Image::new(bounds, 3);
    for (i, px) in src.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        px[0] = (i % 128) as f32 / 127.0;
        px[1] = (i / 128) as f32 / 127.0;
    }
    for (wave_type, expected) in [(WaveType::Triangle, [-3.91, 0.0, 3.75, 3.91, -3.75, -3.91]), (WaveType::Square, [7.81, 7.81, 7.81, -7.81, -7.81, 7.81])] {
        let render = |seed| {
            let wave = FilterParams::Wave {
                generators: 1,
                wavelength_min: 100.0,
                wavelength_max: 100.0,
                amplitude_min: 10.0,
                amplitude_max: 10.0,
                wave_type,
                undefined: UndefinedAreas::Repeat,
                seed,
            };
            kernel(&wave, &src, bounds, &ctx)
        };
        let result = render(1);
        assert!(result == render(3));
        for (t, shift) in [0, 25, 49, 50, 99, 100].into_iter().zip(expected) {
            let dx = result[(t * 128 + 64) * 3] * 127.0 - 64.0;
            let dy = result[(64 * 128 + t) * 3 + 1] * 127.0 - 64.0;
            assert!((dx - shift).abs() < 0.01 && (dy - shift).abs() < 0.01, "t={t}, dx={dx}, dy={dy}");
        }
    }
}
