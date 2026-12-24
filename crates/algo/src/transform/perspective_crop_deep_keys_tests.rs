use super::*;

#[test]
fn deep_keys_reuses_boxes_without_changing_the_separable_weights() {
    for method in [Resample::BicubicSmoother, Resample::BicubicSharper] {
        for scale in [[0.2, 0.125], [0.125, 0.5], [0.5, 0.5]] {
            let keys = CropKeys::new(method, scale[1]);
            let rect = Rect::new(-8, -5, 72, 75);
            let at = |x: i32, y: i32, c: usize| {
                let alpha = f64::from((x * 13 + y * 7).rem_euclid(17)) / 16.0;
                if c == 1 { alpha } else { alpha * f64::from((x + y * 3).rem_euclid(11)) / 10.0 }
            };
            let mut cache = CropBoxCache::default();
            for y in 0..5 {
                for x in 0..8 {
                    let position = [(f64::from(x) + 0.5) / scale[0] - 0.5, (f64::from(y) + 0.5) / scale[1] - 0.5];
                    let mut direct = [0.0; 2];
                    let mut cached = [0.0; 2];
                    let mut direct_visits = 0;
                    sample_crop_keys(keys, position, scale, rect, &at, &mut direct, &mut direct_visits).unwrap();
                    sample_cached_crop_keys(keys, position, scale, rect, &at, &mut cached, &mut cache).unwrap();
                    if scale[0] >= 0.25 && scale[1] >= 0.25 {
                        assert_eq!(direct, cached, "shallow sampling must remain bit-identical");
                        assert!(cache.rows.is_empty());
                    }
                    for (a, b) in direct.into_iter().zip(cached) {
                        assert!((a - b).abs() < 1e-12, "{method:?} {scale:?}: {a} vs {b}");
                    }
                    assert!(cache.rows.len() <= 24);
                }
            }
        }
    }
}

#[test]
fn a_4096_to_64_keys_tile_prices_unique_box_reads_instead_of_overlapping_footprints() {
    let rect = Rect::new(0, 0, 4096, 4096);
    let scale = [1.0 / 64.0; 2];
    for method in [Resample::BicubicSmoother, Resample::BicubicSharper] {
        let keys = CropKeys::new(method, scale[0]);
        let mut cache = CropBoxCache::default();
        let mut old_visits = 0usize;
        for y in 0..64 {
            for x in 0..64 {
                let position = [(f64::from(x) + 0.5) / scale[0] - 0.5, (f64::from(y) + 0.5) / scale[1] - 0.5];
                let count =
                    |u| keys.spans(u, scale[0], (0, 4095)).unwrap().iter().filter(|s| s.weight != 0.0).map(|s| (s.end - s.start) as usize).sum::<usize>();
                old_visits += count(position[0]) * count(position[1]);
                let mut acc = [0.0];
                sample_cached_crop_keys(keys, position, scale, rect, &|x, y, _| f64::from((x / 128 + y / 64).rem_euclid(2)), &mut acc, &mut cache).unwrap();
                assert!(acc[0].is_finite());
                assert!(cache.rows.len() <= 24);
                assert!(cache.rows.iter().all(|row| row.boxes.len() <= 24 * 64));
            }
        }
        assert!(old_visits > 1 << 26, "negative control must exceed the unchanged work cap");
        assert!(cache.samples <= 4096 * 4096, "{} actual visits", cache.samples);
    }
}

#[test]
fn a_single_hostile_box_still_fails_before_any_source_read() {
    let mut cache = CropBoxCache::default();
    let span = crate::resample::CropKeySpan { start: -65536, end: 65536, weight: 1.0 };
    assert!(cache.sum(span, span, &|_, _, _| panic!("unpriced read"), 1).is_err());
}

#[test]
fn a_full_memo_row_uses_the_same_priced_sum_without_growing_storage() {
    use crate::resample::CropKeySpan;
    const BOXES: usize = 24 * photocraft_geom::TILE_SIZE as usize;
    let boxes = (0..BOXES as i32).map(|x| ((x, x + 1), [0.0; 8])).collect();
    let mut cache = CropBoxCache { rows: vec![CropBoxRow { bounds: (0, 1), boxes }], samples: 0 };
    let x = CropKeySpan { start: BOXES as i32, end: BOXES as i32 + 2, weight: 0.5 };
    let y = CropKeySpan { start: 0, end: 1, weight: 1.0 };
    let sum = cache.sum(x, y, &|_, _, _| 0.25, 1).unwrap();
    assert_eq!(sum[0], 0.5);
    assert_eq!(cache.samples, 2);
    assert_eq!(cache.rows[0].boxes.len(), BOXES);
    cache.samples = 1 << 26;
    assert!(cache.sum(x, y, &|_, _, _| panic!("uncached sums still require a work budget"), 1).is_err());
}

#[test]
fn canvas_and_method_keep_legacy_depth_and_edge_policies_independent() {
    use photocraft_color::{PixelFormat, SampleType};
    let canvas = Rect::new(0, 0, 64, 64);
    let clip = Rect::new(0, 0, 16, 16);
    let h = Homography([0.25, 0.0, 0.0, 0.0, 0.25, 0.0, 0.0, 0.0, 1.0]);
    for format in [PixelFormat::RGBA8, PixelFormat::RGBA16, PixelFormat::RGBA32F] {
        let mut source = Surface::new(format);
        source.fill_rect(canvas, &[0.3, 0.6, 0.9, 1.0]);
        for (method, interp) in [(Resample::Nearest, Interp::Nearest), (Resample::Bilinear, Interp::Bilinear), (Resample::Bicubic, Interp::Bicubic)] {
            let legacy = warp_surface_clipped_for_crop_in_canvas(&source, canvas, &h, interp, clip, canvas).unwrap();
            let current = warp_surface_clipped_for_crop_method_in_canvas(&source, canvas, &h, method, clip, canvas).unwrap();
            assert_eq!(current.read_region(clip), legacy.read_region(clip), "{format:?} {method:?}");
        }
        let bicubic = warp_surface_clipped_for_crop_in_canvas(&source, canvas, &h, Interp::Bicubic, clip, canvas).unwrap();
        assert!(bicubic.rgba(0, 0)[3] > 0.99, "the canvas edge retains its opacity");
        for method in [Resample::BicubicSmoother, Resample::BicubicSharper] {
            let current = warp_surface_clipped_for_crop_method_in_canvas(&source, canvas, &h, method, clip, canvas).unwrap();
            let expected = if format.sample == SampleType::U8 {
                warp_surface_clipped_for_crop_method(&source, canvas, &h, method, clip).unwrap()
            } else {
                bicubic.clone()
            };
            assert_eq!(current.read_region(clip), expected.read_region(clip), "{format:?} {method:?}");
        }
    }
}

#[test]
fn sparse_keys_footprints_keep_the_impulse_and_interior_transparency() {
    let canvas = Rect::new(0, 0, 64, 64);
    let clip = Rect::new(0, 0, 16, 16);
    let h = Homography([0.25, 0.0, 0.0, 0.0, 0.25, 0.0, 0.0, 0.0, 1.0]);
    for method in [Resample::BicubicSmoother, Resample::BicubicSharper] {
        for coordinate in [1, 3] {
            let content = Rect::new(coordinate, coordinate, coordinate + 1, coordinate + 1);
            let mut source = Surface::new(PixelFormat::RGBA8);
            source.fill_rect(content, &[1.0; 4]);
            let actual = warp_surface_clipped_for_crop_method_in_canvas(&source, content, &h, method, clip, canvas).unwrap();
            assert!(actual.rgba(0, 0)[3] > 0.0, "{method:?}: content at {coordinate} intersects the Keys footprint");
            let expected = crate::resample::resize_surface_in_canvas(&source, 0.25, 0.25, method, canvas);
            assert!(
                (actual.rgba(0, 0)[3] - expected.rgba(0, 0)[3]).abs() <= 1.0 / 255.0,
                "{method:?} at {coordinate}: transparent interior matches Image Size: {:?} vs {:?}",
                actual.rgba(0, 0),
                expected.rgba(0, 0)
            );
            if coordinate == 1 {
                let legacy = warp_surface_clipped_for_crop_method(&source, content, &h, method, clip).unwrap();
                assert!((legacy.rgba(0, 0)[3] - 64.0 / 255.0).abs() < 1e-6, "the no-canvas layer path retains its content-edge coverage");
            }
            let outside = Rect::new(8, 8, 16, 16);
            let empty = warp_surface_clipped_for_crop_method_in_canvas(&source, content, &h, method, outside, canvas).unwrap();
            assert!(empty.read_region(outside).iter().all(|value| *value == 0.0), "a crop outside the footprint stays transparent");
        }
    }
}

#[test]
fn keys_repeat_canvas_edges_without_repeating_interior_content_edges() {
    let canvas = Rect::new(0, 0, 64, 64);
    for scale in [0.25, 0.0625] {
        let side = (64.0 * scale) as i32;
        let clip = Rect::new(0, 0, side, side);
        let h = Homography([scale, 0.0, 0.0, 0.0, scale, 0.0, 0.0, 0.0, 1.0]);
        for method in [Resample::BicubicSmoother, Resample::BicubicSharper] {
            for content in [Rect::new(0, 0, 1, 1), Rect::new(0, 0, 1, 64), Rect::new(63, 63, 64, 64), canvas] {
                let mut source = Surface::new(PixelFormat::RGBA8);
                source.fill_rect(content, &[0.3, 0.6, 0.9, 1.0]);
                let actual = warp_surface_clipped_for_crop_method_in_canvas(&source, content, &h, method, clip, canvas).unwrap();
                let expected = crate::resample::resize_surface_in_canvas(&source, scale, scale, method, canvas);
                for (x, y) in [(0, 0), (side - 1, side - 1)] {
                    assert!(
                        (actual.rgba(x, y)[3] - expected.rgba(x, y)[3]).abs() <= 1.0 / 255.0,
                        "{method:?} {scale} {content:?} at {x},{y}: {:?} vs {:?}",
                        actual.rgba(x, y),
                        expected.rgba(x, y)
                    );
                }
                if content == canvas {
                    assert!(actual.rgba(0, 0)[3] > 0.99, "opaque canvas edges stay opaque");
                }
            }
        }
    }
}

#[test]
fn keys_keep_existing_coverage_where_the_crop_crosses_the_canvas_edge() {
    let canvas = Rect::new(0, 0, 64, 64);
    let clip = Rect::new(-1, -1, 18, 18);
    let h = Homography([0.25, 0.0, 0.125, 0.0, 0.25, 0.125, 0.0, 0.0, 1.0]);
    let mut source = Surface::new(PixelFormat::RGBA8);
    source.fill_rect(canvas, &[0.3, 0.6, 0.9, 1.0]);
    for method in [Resample::BicubicSmoother, Resample::BicubicSharper] {
        let actual = warp_surface_clipped_for_crop_method_in_canvas(&source, canvas, &h, method, clip, canvas).unwrap();
        let previous = warp_surface_clipped_for_crop_method(&source, canvas, &h, method, clip).unwrap();
        assert_eq!(
            actual.read_region(clip),
            previous.read_region(clip),
            "{method:?}: changing interior weights must not change coverage at the actual canvas boundary"
        );
    }
}
