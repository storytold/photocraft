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

/// Filters `visible` pixels (white, opaque) on a transparent white layer and a solid white fill over the
/// layer `extent`, with the screen anchored at `canvas`, and compares every visible pixel.
fn assert_white_shape_matches_solid(extent: Rect, canvas: Rect, visible: &[Rect], max_radius: f32, tiles: &[i32]) {
    let params = FilterParams::ColorHalftone { max_radius, angles: [0.0; 4] };
    let format = PixelFormat::new(ColorMode::Rgb, SampleType::U8, true);
    let n = format.channels();
    let mut solid = Surface::new(format);
    solid.write_interleaved(extent, &[255u8].repeat(extent.size().area() as usize * n));
    let mut shape = Surface::new(format);
    let mut pixels = Vec::new();
    for y in extent.y0..extent.y1 {
        for x in extent.x0..extent.x1 {
            let on = visible.iter().any(|r| r.contains(x, y));
            pixels.extend_from_slice(&[255, 255, 255, if on { 255 } else { 0 }]);
        }
    }
    shape.write_interleaved(extent, &pixels);
    let expected = apply_tiled(&solid, &params, extent, canvas, None, 64, Some(extent)).read_region(extent);
    for &tile in tiles {
        let actual = apply_tiled(&shape, &params, extent, canvas, None, tile, Some(extent)).read_region(extent);
        for (i, ((got, want), input)) in actual.chunks_exact(n).zip(expected.chunks_exact(n)).zip(pixels.chunks_exact(n)).enumerate() {
            let on = input[3] != 0;
            assert_eq!((got[3] * 255.0).round() as u8, input[3], "alpha at {i}, tile {tile}");
            if on {
                assert_eq!(&got[..3], &want[..3], "pixel {i}, tile {tile}");
            }
        }
    }
}

#[test]
fn dots_reaching_layer_pixels_off_the_canvas_match_a_solid_fill() {
    // The layer starts left of the canvas; the opaque patch around (-6, 5) lies in the part that
    // the screen bounds do not cover, and every tap of the dot near (-5.66, 5.66) is transparent.
    let extent = Rect::new(-40, -30, 60, 50);
    let canvas = Rect::new(0, 0, 60, 50);
    assert_white_shape_matches_solid(extent, canvas, &[Rect::new(-8, 4, -4, 7)], 8.0, &[16, 37, 256]);
}

#[test]
fn fallback_prefers_the_nearest_real_pixel_at_an_off_canvas_layer_edge() {
    let canvas = Rect::new(0, 0, 40, 30);
    let extent = Rect::new(-3, 0, 40, 30);
    let white = Rect::new(-2, 6, 2, 7);
    let dark = Rect::new(-3, 9, -2, 10);
    let format = PixelFormat::new(ColorMode::Rgb, SampleType::U8, true);
    let mut solid = Surface::new(format);
    solid.fill_rect(extent, &[1.0; 4]);
    let mut shape = Surface::new(format);
    shape.fill_rect(extent, &[1.0, 1.0, 1.0, 0.0]);
    shape.fill_rect(white, &[1.0; 4]);
    shape.fill_rect(dark, &[0.0, 0.0, 0.0, 1.0]);
    let mut selection = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    selection.fill_rect(white, &[0.5]);
    let params = FilterParams::ColorHalftone { max_radius: 8.0, angles: [0.0; 4] };
    // Every tap of the dot near (-5.66, 5.66) misses the shape. The real white pixel is
    // closer than the dark edge pixel, but the repeated dark pixels would be closer still.
    let expected = apply_in(&solid, &params, extent, canvas, None, extent).read_region(white);
    for tile in [1, 16, 37, 256] {
        for mask in [None, Some(&selection)] {
            let actual = apply_tiled(&shape, &params, extent, canvas, mask, tile, Some(extent));
            assert_eq!(actual.read_region(white), expected, "tile {tile}, selected {}", mask.is_some());
            if mask.is_some() {
                assert_eq!(actual.read_region(dark), shape.read_region(dark));
            }
        }
    }
}

/// Filters a transparent black layer holding `pixels` the way the engine runs a layer: the extent and
/// the output area follow the pixels that differ from the default, hidden colours included.
/// Returns the results at the visible pixels.
fn screen_layer(canvas: Rect, pixels: &[(i32, i32, [u8; 4])], tile: i32) -> Vec<Vec<f32>> {
    let params = FilterParams::ColorHalftone { max_radius: 8.0, angles: [0.0; 4] };
    let mut layer = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    for &(x, y, value) in pixels {
        layer.write_interleaved(Rect::new(x, y, x + 1, y + 1), &value);
    }
    let content = layer.content_bounds();
    let extent = canvas.union(&content);
    let area = output_area(&params, content, canvas, None).intersect(&extent);
    let out = apply_tiled(&layer, &params, area, canvas, None, tile, Some(extent));
    pixels.iter().filter(|p| p.2[3] != 0).map(|&(x, y, _)| out.read_region(Rect::new(x, y, x + 1, y + 1))).collect()
}

#[test]
fn off_canvas_dots_ignore_tile_size_and_hidden_colours() {
    let canvas = Rect::new(0, 0, 200, 100);
    let grey = [128, 128, 128, 255];
    let visible = [(170, 5, grey), (265, 5, grey)];
    let mut solid = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    let extent = Rect::new(0, 0, 300, 100);
    solid.write_interleaved(extent, &grey.repeat(extent.size().area() as usize));
    let params = FilterParams::ColorHalftone { max_radius: 8.0, angles: [0.0; 4] };
    let filled = apply_in(&solid, &params, extent, canvas, None, extent);
    let expected: Vec<_> = visible.iter().map(|&(x, y, _)| filled.read_region(Rect::new(x, y, x + 1, y + 1))).collect();
    // A hidden colour at (0, 5) moves the tile grid so that the tile holding (265, 5) has its
    // whole halo off the canvas; one at (400, 90) widens the extent.
    for hidden in [None, Some((0, 5)), Some((400, 90))] {
        let mut pixels = visible.to_vec();
        pixels.extend(hidden.map(|(x, y)| (x, y, [255, 255, 255, 0])));
        for tile in [13, 37, 256] {
            assert_eq!(screen_layer(canvas, &pixels, tile), expected, "hidden {hidden:?}, tile {tile}");
        }
    }

    // A dot off the left edge: a small tile misses the canvas and a large one reaches it.
    let canvas = Rect::new(0, 0, 40, 30);
    let pixels = [(-51, 5, [255; 4]), (-49, 5, [0, 0, 0, 255]), (20, 5, [255; 4])];
    assert_eq!(screen_layer(canvas, &pixels, 1), screen_layer(canvas, &pixels, 256));
}

#[test]
fn off_canvas_samples_skip_the_repeated_edge_of_the_layer_extent() {
    let canvas = Rect::new(0, 0, 200, 100);
    // One sample of the dot near (265.87, 5.66) falls past the black pixel, where the source
    // repeats it unless a hidden colour further out widens the extent.
    let mut pixels = vec![(263, 2, [255; 4]), (265, 8, [0, 0, 0, 255])];
    let narrow = screen_layer(canvas, &pixels, 256);
    pixels.push((400, 90, [255, 255, 255, 0]));
    assert_eq!(screen_layer(canvas, &pixels, 256), narrow);
}

#[test]
fn dots_at_an_offset_screen_origin_still_reach_a_pixel_inside_their_coverage() {
    // The first dot's centre is about (70.00357, 70.00357) from the origin, which an f32 sum with
    // 65536 rounds to 65606; pixel (65705, 70) is still inside the 99.5 pixel coverage radius.
    let extent = Rect::new(65_536, 0, 65_536 + 212, 212);
    assert_white_shape_matches_solid(extent, extent, &[Rect::new(65_705, 70, 65_706, 71)], 99.0, &[256]);
}

#[test]
fn opaque_layers_keep_their_edge_dots_when_the_bounds_reach_past_the_canvas() {
    // The bounds start left of the canvas, so the dot near (-3, 5.7) clamps its samples there.
    // On an opaque layer they read the repeated edge column, as they do without alpha.
    let canvas = Rect::new(0, 0, 40, 30);
    let bounds = Rect::new(-20, 0, 40, 30);
    let params = FilterParams::ColorHalftone { max_radius: 8.0, angles: [0.0; 4] };
    let rgba = PixelFormat::new(ColorMode::Rgb, SampleType::U8, true);
    let rgb = PixelFormat::new(ColorMode::Rgb, SampleType::U8, false);
    let mut layer = Surface::new(rgba);
    layer.fill_rect(canvas, &[0.0, 0.0, 0.0, 1.0]);
    layer.fill_rect(Rect::new(0, 5, 1, 6), &[1.0; 4]);
    let mut plain = Surface::new(rgb);
    plain.fill_rect(canvas, &[0.0; 3]);
    plain.fill_rect(Rect::new(0, 5, 1, 6), &[1.0; 3]);
    for tile in [16, 256] {
        let got = apply_tiled(&layer, &params, canvas, bounds, None, tile, Some(canvas)).read_region(canvas);
        let want = apply_tiled(&plain, &params, canvas, bounds, None, tile, Some(canvas)).read_region(canvas);
        let (got, want) = (got.as_chunks::<4>().0, want.as_chunks::<3>().0);
        for (i, (g, w)) in got.iter().zip(want).enumerate() {
            assert_eq!(&g[..3], w, "tile {tile}, pixel {i}");
        }
    }
}

#[test]
fn invisible_pixels_off_the_canvas_do_not_move_where_samples_clamp() {
    // The bounds reach past the canvas. An invisible white pixel far to the left widens the extent,
    // which must not change the dot near (-3, 5.7) that covers the white pixel.
    let canvas = Rect::new(0, 0, 40, 30);
    let bounds = Rect::new(-20, 0, 40, 30);
    let params = FilterParams::ColorHalftone { max_radius: 8.0, angles: [0.0; 4] };
    let visible = [Rect::new(0, 5, 1, 6), Rect::new(0, 8, 1, 9)];
    let run = |hidden: Option<(i32, i32)>, tile: i32| {
        let mut layer = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
        layer.write_interleaved(visible[0], &[255; 4]);
        layer.write_interleaved(visible[1], &[0, 0, 0, 255]);
        if let Some((x, y)) = hidden {
            layer.write_interleaved(Rect::new(x, y, x + 1, y + 1), &[255, 255, 255, 0]);
        }
        let extent = canvas.union(&layer.content_bounds());
        let out = apply_tiled(&layer, &params, canvas, bounds, None, tile, Some(extent));
        visible.map(|r| out.read_region(r))
    };
    for tile in [16, 256] {
        let plain = run(None, tile);
        for hidden in [(-20, 20), (-20, 0), (60, 50)] {
            assert_eq!(run(Some(hidden), tile), plain, "hidden {hidden:?}, tile {tile}");
        }
    }
}
