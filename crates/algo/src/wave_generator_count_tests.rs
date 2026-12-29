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
