//! #28744: With a hard rectangular selection, Glass and Ocean Ripple sample within the rectangle
//! and Glass starts its texture at the top-left corner, matching a standalone copy. Feathered
//! and non-rectangular selections mask the window-sampled result. Without a selection, both
//! effects can still sample off-canvas pixels past `Ctx::bounds`.

use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_in, apply_tiled};

fn coord_surface(rect: Rect) -> Surface {
    let mut s = Surface::new(PixelFormat::RGBA8);
    let (w, h) = (rect.width() as usize, rect.height() as usize);
    let mut buf = Vec::with_capacity(w * h * 4);
    for y in rect.y0..rect.y1 {
        for x in rect.x0..rect.x1 {
            // Encode coordinates relative to (0..256) mapped or shifted when off-canvas.
            buf.push(((x - rect.x0) as f32 / (w - 1).max(1) as f32).clamp(0.0, 1.0));
            buf.push(((y - rect.y0) as f32 / (h - 1).max(1) as f32).clamp(0.0, 1.0));
            buf.push(0.5);
            buf.push(1.0);
        }
    }
    s.write_region(rect, &buf);
    s
}

fn rect_selection(r: Rect) -> Surface {
    let mut sel = Surface::new(PixelFormat::GRAY8);
    sel.write_region(r, &vec![1.0_f32; (r.width() * r.height()) as usize]);
    sel
}

fn glass(distortion: f32, smoothness: f32, scaling: f32, texture: &str) -> FilterParams {
    let mut e = GalleryEffect::new(GalleryFilter::Glass);
    e.values.insert("distortion".into(), distortion);
    e.values.insert("smoothness".into(), smoothness);
    e.values.insert("scaling".into(), scaling);
    assert!(e.set_choice("texture", texture));
    FilterParams::FilterGallery { effects: vec![e] }
}

fn ocean_ripple(size: f32, magnitude: f32) -> FilterParams {
    let mut e = GalleryEffect::new(GalleryFilter::OceanRipple);
    e.values.insert("rippleSize".into(), size);
    e.values.insert("rippleMagnitude".into(), magnitude);
    FilterParams::FilterGallery { effects: vec![e] }
}

#[test]
fn glass_and_ocean_ripple_clamp_to_selection_and_glass_matches_copy_as_document() {
    let canvas = Rect::new(0, 0, 256, 256);
    let sel_rect = Rect::new(64, 64, 192, 192);
    let src = coord_surface(canvas);
    let sel = rect_selection(sel_rect);

    let min_x = 64.0 / 255.0 - 1e-6;
    let max_x = 191.0 / 255.0 + 1e-6;

    let glass_cases =
        [glass(0.0, 1.0, 50.0, "blocks"), glass(3.0, 3.0, 100.0, "frosted"), glass(20.0, 15.0, 200.0, "canvas"), glass(10.0, 3.0, 100.0, "tinyLens")];
    for params in glass_cases {
        let out = apply_in(&src, &params, sel_rect, sel_rect, Some(&sel), canvas);
        let inside = out.read_region(sel_rect);
        for px in inside.as_chunks::<4>().0 {
            assert!((min_x..=max_x).contains(&px[0]) && (min_x..=max_x).contains(&px[1]), "Glass sampled outside selection ({min_x}..={max_x}): {px:?}");
        }
        // Pixels outside the selection stay unchanged.
        assert_eq!(out.read_region(Rect::new(0, 0, 256, 64)), src.read_region(Rect::new(0, 0, 256, 64)));

        // Tile independence (16px vs 256px tiles).
        let t16 = apply_tiled(&src, &params, sel_rect, sel_rect, Some(&sel), 16, Some(canvas));
        assert_eq!(t16.read_region(canvas), out.read_region(canvas), "Glass must have no tile border seams");

        // Standalone 128x128 copy starting at (0, 0) matches selection pixels identically.
        let copy_rect = Rect::new(0, 0, 128, 128);
        let mut copy = Surface::new(PixelFormat::RGBA8);
        copy.write_region(copy_rect, &src.read_region(sel_rect));
        let copy_out = apply_in(&copy, &params, copy_rect, copy_rect, None, copy_rect);
        assert_eq!(out.read_region(sel_rect), copy_out.read_region(copy_rect), "Glass in selection must match standalone copy");
    }

    for params in [ocean_ripple(1.0, 0.0), ocean_ripple(9.0, 9.0), ocean_ripple(15.0, 20.0)] {
        let out = apply_in(&src, &params, sel_rect, sel_rect, Some(&sel), canvas);
        for px in out.read_region(sel_rect).as_chunks::<4>().0 {
            assert!((min_x..=max_x).contains(&px[0]) && (min_x..=max_x).contains(&px[1]), "Ocean Ripple sampled outside selection ({min_x}..={max_x}): {px:?}");
        }
        assert_eq!(out.read_region(Rect::new(0, 0, 256, 64)), src.read_region(Rect::new(0, 0, 256, 64)));
        let t16 = apply_tiled(&src, &params, sel_rect, sel_rect, Some(&sel), 16, Some(canvas));
        assert_eq!(t16.read_region(canvas), out.read_region(canvas), "Ocean Ripple must have no tile border seams");
    }
}

#[test]
fn without_selection_off_canvas_pixels_remain_accessible_and_feathered_or_grayscale_work() {
    // Off-canvas pixels at x < 0 are bright green (0, 1, 0), canvas pixels are red (1, 0, 0).
    let canvas = Rect::new(0, 0, 64, 64);
    let extent = Rect::new(-32, 0, 64, 64);
    let mut s = Surface::new(PixelFormat::RGBA8);
    s.write_region(Rect::new(-32, 0, 0, 64), &[0.0_f32, 1.0, 0.0, 1.0].repeat(32 * 64));
    s.write_region(canvas, &[1.0_f32, 0.0, 0.0, 1.0].repeat(64 * 64));

    let out = apply_in(&s, &ocean_ripple(9.0, 20.0), canvas, canvas, None, extent);
    let left_edge = out.read_region(Rect::new(0, 0, 12, 64));
    assert!(left_edge.as_chunks::<4>().0.iter().any(|px| px[1] > 0.1), "without selection, Ocean Ripple must still sample off-canvas pixels");

    // Feathered selection fades smoothly and leaves alpha intact, and Grayscale works.
    let sel_rect = Rect::new(16, 16, 48, 48);
    let mut soft_sel = Surface::new(PixelFormat::GRAY8);
    soft_sel.write_region(sel_rect, &[0.5_f32; 32 * 32]);
    let mut layer = coord_surface(canvas);
    layer.write_region(Rect::new(20, 20, 44, 44), &[0.2_f32, 0.8, 0.4, 0.6].repeat(24 * 24));
    let params = glass(5.0, 3.0, 100.0, "frosted");
    let soft_out = apply_in(&layer, &params, sel_rect, sel_rect, Some(&soft_sel), canvas);
    let unmasked = apply_in(&layer, &params, sel_rect, sel_rect, None, canvas);
    let k = soft_sel.read_region(sel_rect)[0];
    let original = layer.read_region(sel_rect);
    let filtered = unmasked.read_region(sel_rect);
    let blended = soft_out.read_region(sel_rect);
    assert_ne!(blended, original, "partial coverage must still apply the effect");
    for ((&before, &after), &actual) in original.iter().zip(&filtered).zip(&blended) {
        let expected = before + (after - before) * k;
        // Both the unmasked reference and the blended result were quantized to 8 bits.
        assert!((expected - actual).abs() <= 1.0 / 255.0 + 1e-6, "partial coverage must blend the window-sampled result");
    }
    assert!((soft_out.rgba(25, 25)[3] - 0.6).abs() < 1e-3, "alpha must stay unchanged");

    let mut gs = Surface::new(PixelFormat::GRAYA8);
    gs.write_region(canvas, &[0.5_f32, 0.8].repeat(64 * 64));
    let gs_sel = rect_selection(sel_rect);
    let gs_out = apply_in(&gs, &glass(5.0, 3.0, 100.0, "frosted"), sel_rect, sel_rect, Some(&gs_sel), canvas);
    assert!((gs_out.rgba(32, 32)[0] - 0.5).abs() < 1e-2);
    assert!((gs_out.rgba(32, 32)[3] - 0.8).abs() < 1e-2);
}

#[test]
fn elliptical_selection_masks_the_window_sampled_result() {
    let canvas = Rect::new(0, 0, 64, 64);
    let rect = Rect::new(16, 20, 48, 44);
    let layer = coord_surface(canvas);
    let mut sel = Surface::new(PixelFormat::GRAY8);
    let mask: Vec<_> = (rect.y0..rect.y1)
        .flat_map(|y| {
            (rect.x0..rect.x1).map(move |x| {
                let (dx, dy) = ((x as f32 + 0.5 - 32.0) / 16.0, (y as f32 + 0.5 - 32.0) / 12.0);
                if dx * dx + dy * dy <= 1.0 { 1.0 } else { 0.0 }
            })
        })
        .collect();
    sel.write_region(rect, &mask);

    for params in [glass(10.0, 3.0, 100.0, "frosted"), ocean_ripple(9.0, 20.0)] {
        let before = layer.read_region(rect);
        let unmasked = apply_in(&layer, &params, rect, rect, None, canvas).read_region(rect);
        let actual = apply_in(&layer, &params, rect, rect, Some(&sel), canvas).read_region(rect);
        for (i, &coverage) in mask.iter().enumerate() {
            let pixel = i * 4..i * 4 + 4;
            let expected = if coverage == 1.0 { &unmasked[pixel.clone()] } else { &before[pixel.clone()] };
            assert_eq!(&actual[pixel], expected);
        }
    }
}

#[test]
fn ripple_interpolation_weights_agree_across_tile_windows() {
    let canvas = Rect::new(0, 0, 256, 256);
    let rect = Rect::new(64, 64, 192, 192);
    let mut layer = Surface::new(PixelFormat::RGBA8);
    layer.write_region(canvas, &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0].repeat(256 * 128));
    let params = ocean_ripple(9.0, 9.0);
    let sel = rect_selection(rect);
    for mask in [None, Some(&sel)] {
        let whole = apply_tiled(&layer, &params, rect, rect, mask, 256, Some(canvas));
        let tiled = apply_tiled(&layer, &params, rect, rect, mask, 16, Some(canvas));
        assert_eq!(tiled.read_region(rect), whole.read_region(rect));
    }
}

#[test]
fn zero_displacement_preserves_pixels_at_large_document_coordinates() {
    for start in [-(1 << 24) - 8, -(1 << 23) - 4, (1 << 23) - 4, 1 << 24] {
        let rect = Rect::from_xywh(start, start, 8, 8);
        let layer = coord_surface(rect);
        let before = layer.read_region(rect);
        let sel = rect_selection(rect);
        for params in [glass(0.0, 3.0, 100.0, "frosted"), ocean_ripple(9.0, 0.0)] {
            for mask in [None, Some(&sel)] {
                let out = apply_tiled(&layer, &params, rect, rect, mask, 3, Some(rect));
                assert_eq!(out.read_region(rect), before, "zero displacement must preserve every pixel of {rect:?}");
            }
        }
    }
}

#[test]
fn hard_selection_edge_taps_ignore_unselected_nan_pixels() {
    let canvas = Rect::new(0, 0, 128, 128);
    let rect = Rect::new(32, 32, 96, 96);
    let mut layer = Surface::new(PixelFormat::RGBA32F);
    layer.write_region(canvas, &[f32::NAN, f32::NAN, f32::NAN, 1.0].repeat(128 * 128));
    layer.write_region(rect, &[0.5, 0.5, 0.5, 1.0].repeat(64 * 64));
    let sel = rect_selection(rect);
    for params in [glass(10.0, 3.0, 100.0, "frosted"), ocean_ripple(9.0, 9.0)] {
        let out = apply_in(&layer, &params, rect, rect, Some(&sel), canvas);
        assert_eq!(out.read_region(rect), layer.read_region(rect));
    }
}

#[test]
fn glass_accepts_a_selection_origin_far_from_its_window() {
    let start = -2_000_000_000;
    let r = Rect::from_xywh(start, start, 8, 8);
    let origin = 2_000_000_000;
    let sel = Rect::from_xywh(origin, origin, 8, 8);
    let mut layer = Surface::new(PixelFormat::RGBA8);
    layer.write_region(r, &[0.5, 0.5, 0.5, 1.0].repeat(64));
    let mut effect = GalleryEffect::new(GalleryFilter::Glass);
    assert!(effect.set_choice("texture", "canvas"));
    let src = crate::image::Image::read(&layer, r);
    let ctx = crate::Ctx { bounds: r, mode: layer.format().mode, alpha: true };
    assert_eq!(crate::artistic_fx::run_in(&[effect], &src, r, &ctx, Some(sel)), src.data);
}
