use super::*;

#[test]
fn opaque_fill_matches_an_unproven_mask_and_preserves_a_hole() {
    let bounds = Rect::new(0, 0, 2 * TILE_SIZE, 2 * TILE_SIZE);
    let selected = Rect::new(0, 0, TILE_SIZE + 3, TILE_SIZE + 5);
    let mut proof = Surface::new(photocraft_color::PixelFormat::GRAY8);
    proof.fill_rect(selected, &[1.0]);
    assert_eq!(proof.known_solid_selection(), Some(selected));

    let mut unproven = Surface::new(photocraft_color::PixelFormat::GRAY8);
    unproven.write_region(selected, &vec![1.0; selected.width() as usize * selected.height() as usize]);
    assert_eq!(unproven.known_solid_selection(), None);

    let initial = [0.0, 0.0, 1.0, 1.0];
    let color = [1.0, 0.0, 0.0, 1.0];
    let mut holed = proof.clone();
    holed.fill_rect(Rect::new(4, 7, 5, 8), &[0.0]);
    assert_eq!(holed.known_solid_selection(), None);

    for depth in [8, 16, 32] {
        let mut layer = Surface::new(format(ColorMode::Rgb, depth, true));
        layer.fill_rect(bounds, &initial);
        let fill = |surface: &mut Surface, selection: &Surface| {
            let blend =
                Blend { mode: BlendMode::Normal, opacity: 1.0, keep_alpha: false, restore: false, threshold: false, mask_target: false, opacity_steps: false };
            blend_into(surface, bounds, &Source::Color(color), Some(selection), blend).unwrap();
        };

        let mut actual = layer.clone();
        let mut expected = layer.clone();
        fill(&mut actual, &proof);
        fill(&mut expected, &unproven);
        assert_eq!(actual.read_region(bounds), expected.read_region(bounds));
        assert_eq!(actual.rgba(TILE_SIZE + 2, TILE_SIZE + 4), color, "the partial tile is covered inside the selection");
        assert_eq!(actual.rgba(TILE_SIZE + 3, TILE_SIZE + 4), initial, "the pixel outside the selection is preserved");

        fill(&mut layer, &holed);
        assert_eq!(layer.rgba(4, 7), initial, "the hole is preserved even in an otherwise selected tile");
        assert_eq!(layer.rgba(5, 7), color);
    }
}

/// A surface of `fmt` whose every sample over `r` differs from its neighbours' (deterministic).
fn noise(fmt: photocraft_color::PixelFormat, r: Rect, seed: u32) -> Surface {
    let n = fmt.channels();
    let mut px = Vec::with_capacity(r.width() as usize * r.height() as usize * n);
    for y in r.y0..r.y1 {
        for x in r.x0..r.x1 {
            for c in 0..n as u32 {
                let h = (x as u32).wrapping_mul(73_856_093) ^ (y as u32).wrapping_mul(19_349_663) ^ (c + seed).wrapping_mul(83_492_791);
                px.push((h % 1001) as f32 / 1000.0);
            }
        }
    }
    let mut s = Surface::new(fmt);
    s.write_region(r, &px);
    s
}

fn format(mode: photocraft_color::ColorMode, depth: u32, alpha: bool) -> photocraft_color::PixelFormat {
    let sample = match depth {
        8 => photocraft_color::SampleType::U8,
        16 => photocraft_color::SampleType::U16,
        _ => photocraft_color::SampleType::F32,
    };
    photocraft_color::PixelFormat::new(mode, sample, alpha)
}

/// #9332: Paste into a mask or channel reads the pasted pixels a tile at a time, with the same
/// result as reading the whole area into one buffer first: a source and target at each depth, a
/// soft limit, over an area that starts and ends inside tiles.
#[test]
fn paste_into_mask_per_tile_matches_the_area_buffer_at_every_depth() {
    use photocraft_color::ColorMode;
    let bounds = Rect::new(-10, -12, 300, 290);
    let area = Rect::new(-5, -7, 283, 277);
    for depth in [8, 16, 32] {
        let src = noise(format(ColorMode::Rgb, depth, true), bounds, 1);
        let limit = noise(photocraft_color::PixelFormat::GRAY8, bounds, 2);
        // A layer mask is 8-bit gray; an alpha channel or spot channel takes the document's depth.
        for target in [photocraft_color::PixelFormat::GRAY8, format(ColorMode::Grayscale, depth, false)] {
            let base = noise(target, bounds, 3);
            for lim in [None, Some(&limit)] {
                let (mut tiled, mut whole) = (base.clone(), base.clone());
                composite_over(&mut tiled, &src, area, lim).unwrap();
                composite_over_area_buffer(&mut whole, &src, area, lim).unwrap();
                assert_eq!(tiled.read_region(bounds), whole.read_region(bounds), "{depth}-bit source into {target:?}, limit {}", lim.is_some());
            }
        }
    }
}

/// #9332: Paste into a mask holds no buffer the size of the pasted area. The test failpoint lets
/// one fallible request through and fails the next: the result-tile list `blend_into` reserves
/// must be the only one (before, a 16 B/px read of the whole area came first, so this failed).
/// It counts requests through `crate::allocation` on this thread, not bytes: a plain `vec!` of
/// the area would not trip it.
#[test]
fn paste_into_mask_needs_no_area_sized_buffer() {
    let area = Rect::new(0, 0, 300, 290);
    let src = noise(photocraft_color::PixelFormat::RGBA8, area, 5);
    let mut mask = noise(photocraft_color::PixelFormat::GRAY8, area, 6);
    crate::allocation::fail_after_for_test(1);
    let result = composite_over(&mut mask, &src, area, None);
    assert!(result.is_ok(), "a second fallible request (an area-sized buffer): {result:?}");
    // The failpoint is still armed: the paste made exactly one request.
    assert!(crate::allocation::checkpoint("after the paste").is_err(), "the paste made no fallible request at all");
}

fn history_blend(opacity: f32, keep_alpha: bool) -> Blend {
    Blend { mode: BlendMode::Normal, opacity, keep_alpha, restore: true, threshold: false, mask_target: false, opacity_steps: false }
}

#[test]
fn history_restores_the_original_separation_and_out_of_gamut_lab() {
    let area = Rect::new(-1, 2, 2, 4);
    for mode in [ColorMode::Cmyk, ColorMode::Lab] {
        for depth in [8, 16] {
            let fmt = format(mode, depth, false);
            let mut src = noise(fmt, area, 42);
            let samples: &[f32] = if mode == ColorMode::Cmyk { &[0.5, 0.4, 0.4, 0.3] } else { &[0.6, 1.0, 0.0] };
            src.fill_rect(Rect::new(0, 2, 1, 3), samples);
            let mut dst = Surface::new(fmt);
            blend_into(&mut dst, area, &Source::Surface(&src), None, history_blend(1.0, false)).unwrap();
            assert_eq!(dst.read_region(area), src.read_region(area), "{mode:?} {depth}");
        }
    }
}

#[test]
fn history_mixes_stored_channels_at_partial_coverage_with_and_without_preserve_transparency() {
    let area = Rect::new(3, 5, 5, 6);
    let mut mask = Surface::new(photocraft_color::PixelFormat::GRAY8);
    mask.write_region(area, &[0.5, 0.0]);
    for mode in [ColorMode::Cmyk, ColorMode::Lab] {
        let fmt = format(mode, 16, true);
        let mut src = Surface::new(fmt);
        let mut dst = Surface::new(fmt);
        let colors = mode.color_channels();
        src.fill_rect(area, &[0.6, 1.0, 0.0, 0.25, 0.25][..=colors]);
        dst.fill_rect(area, &[0.1, 0.2, 0.7, 0.5, 0.5][..=colors]);
        let (s, d) = (src.pixel(3, 5), dst.pixel(3, 5));
        let k = 0.5 * mask.pixel(3, 5)[0];
        let alpha = d[colors] * (1.0 - k) + s[colors] * k;
        for keep in [false, true] {
            let mut result = dst.clone();
            blend_into(&mut result, area, &Source::Surface(&src), Some(&mask), history_blend(0.5, keep)).unwrap();
            assert_eq!(result.pixel(4, 5), d);
            let actual = result.pixel(3, 5);
            for c in 0..colors {
                let expected = (d[c] * d[colors] * (1.0 - k) + s[c] * s[colors] * k) / alpha;
                assert!((actual[c] - expected).abs() < 1.0 / 65535.0, "{mode:?} {c}: {actual:?} vs {expected}");
            }
            assert!((actual[colors] - if keep { d[colors] } else { alpha }).abs() < 1.0 / 65535.0);
        }
    }
}

#[test]
fn history_with_a_transparent_pixel_still_clears_to_black_under_kept_alpha() {
    let area = Rect::new(0, 0, 1, 1);
    for mode in [ColorMode::Cmyk, ColorMode::Lab] {
        let fmt = format(mode, 8, true);
        let mut src = Surface::new(fmt);
        src.fill_rect(area, &[0.4, 0.3, 0.6, 0.0, 0.0][..fmt.channels()]);
        for keep in [false, true] {
            let mut dst = noise(fmt, area, 5);
            let mut expected = dst.clone();
            let blend = history_blend(1.0, keep);
            blend_into(&mut expected, area, &Source::Color([0.0; 4]), None, blend).unwrap();
            blend_into(&mut dst, area, &Source::Surface(&src), None, blend).unwrap();
            assert_eq!(dst.pixel(0, 0), expected.pixel(0, 0), "{mode:?} keep={keep}");
        }
    }
}
