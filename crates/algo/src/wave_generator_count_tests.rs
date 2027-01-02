//! Wave draws every generator the setting asks for (#32441).

use super::*;

#[test]
fn every_generator_up_to_the_limit_moves_the_picture() {
    let bounds = Rect::new(0, 0, 48, 32);
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: false };
    let mut src = Image::new(bounds, 3);
    for (i, px) in src.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        *px = [(i % 48) as f32 / 47.0, (i / 48) as f32 / 31.0, 0.0];
    }
    let render = |generators, out| {
        let wave = FilterParams::Wave {
            generators,
            wavelength_min: 10.0,
            wavelength_max: 120.0,
            amplitude_min: 1.0,
            amplitude_max: 2.0,
            wave_type: WaveType::Sine,
            undefined: UndefinedAreas::Wrap,
            seed: 7,
        };
        kernel(&wave, &src, out, &ctx)
    };
    for more in [2, 65, MAX_WAVE_GENERATORS] {
        assert_ne!(render(more, bounds), render(more - 1, bounds), "generator {more} counts");
    }
    // A tile is shifted by its own rows and columns, not by those at the picture's corner.
    let tile = Rect::new(17, 9, 31, 20);
    let whole = render(65, bounds);
    let cut: Vec<f32> = (tile.y0..tile.y1).flat_map(|y| &whole[(y * 48 + tile.x0) as usize * 3..(y * 48 + tile.x1) as usize * 3]).copied().collect();
    assert_eq!(render(65, tile), cut);
}

/// Past 8 388 608 px a pixel's centre is no `f32` any more and rounds to the next pixel.
#[test]
fn a_tile_far_from_the_origin_takes_its_own_shifts() {
    let far = 8_388_608;
    let bounds = Rect::new(far, 0, far + 48, 32);
    let ctx = Ctx { bounds, mode: ColorMode::Grayscale, alpha: false };
    let mut src = Image::new(bounds, 1);
    for (i, v) in src.data.iter_mut().enumerate() {
        *v = (i / 48) as f32 / 31.0;
    }
    let wave = FilterParams::Wave {
        generators: 1,
        wavelength_min: 999.0,
        wavelength_max: 999.0,
        amplitude_min: 10.0,
        amplitude_max: 10.0,
        wave_type: WaveType::Square,
        undefined: UndefinedAreas::Repeat,
        seed: 0,
    };
    let whole = kernel(&wave, &src, bounds, &ctx);
    let tile = Rect::new(far + 17, 9, far + 18, 10);
    assert_eq!(kernel(&wave, &src, tile, &ctx), [whole[9 * 48 + 17]]);
}
