//! A dot can cover a visible pixel even when all five samples are transparent (#27312).
use super::*;
use photocraft_color::{PixelFormat, SampleType};

#[test]
fn dots_at_transparent_edges_match_a_solid_fill_and_keep_alpha() {
    let area = Rect::new(0, 0, 96, 80);
    let square = Rect::new(20, 10, 80, 70);
    let params = FilterParams::ColorHalftone { max_radius: 8.0, angles: [108.0, 162.0, 90.0, 45.0] };
    for mode in [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Cmyk, ColorMode::Lab] {
        let mut solid = Surface::new(PixelFormat::new(mode, SampleType::U8, true));
        let n = solid.channels();
        let mut grey = vec![128; n];
        grey[n - 1] = 255;
        solid.write_interleaved(area, &grey.repeat(area.size().area() as usize));
        let expected = apply(&solid, &params, area, area, None).read_region(area);
        for hidden in [0, 255] {
            let mut shape = solid.clone();
            let mut pixels = Vec::new();
            for y in area.y0..area.y1 {
                for x in area.x0..area.x1 {
                    if square.contains(x, y) {
                        pixels.extend_from_slice(&grey);
                    } else if (x, y) == (6, 40) {
                        // A single, partly visible pixel with no opaque neighbours.
                        pixels.extend_from_slice(&grey[..n - 1]);
                        pixels.push(96);
                    } else {
                        pixels.extend(std::iter::repeat_n(hidden, n - 1));
                        pixels.push(0);
                    }
                }
            }
            shape.write_interleaved(area, &pixels);
            let tile = if hidden == 0 { 128 } else { 13 };
            let actual = apply_tiled(&shape, &params, area, area, None, tile, None).read_region(area);
            for (i, ((got, want), input)) in actual.chunks_exact(n).zip(expected.chunks_exact(n)).zip(pixels.chunks_exact(n)).enumerate() {
                let alpha = input[n - 1];
                assert_eq!((got[n - 1] * 255.0).round() as u8, alpha, "{mode:?} alpha at {i}");
                if alpha != 0 {
                    assert_eq!(&got[..n - 1], &want[..n - 1], "{mode:?} pixel {i}, hidden {hidden}");
                }
            }
        }
    }
}
