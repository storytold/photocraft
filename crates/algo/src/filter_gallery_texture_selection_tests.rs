use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::image::Image;
use crate::{Ctx, FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

/// A gray ramp covering `picture`, counted from the corner of `frame`.
fn ramp(picture: Rect, frame: Rect) -> Surface {
    let mut data = Vec::new();
    for y in picture.y0..picture.y1 {
        for x in picture.x0..picture.x1 {
            let v = ((x - frame.x0) * 2 + y - frame.y0).rem_euclid(256) as f32 / 255.0;
            data.extend([v, v, v, 1.0]);
        }
    }
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    s.write_region(picture, &data);
    s
}

/// The filter run over `frame`, the rectangle of the selection or the canvas, on a layer covering `picture`.
fn run(filter: GalleryFilter, picture: Rect, frame: Rect, tile: i32) -> Vec<f32> {
    let fp = FilterParams::FilterGallery { effects: vec![GalleryEffect::new(filter)] };
    apply_tiled(&ramp(picture, frame), &fp, frame, frame, None, tile, Some(picture)).read_region(frame)
}

#[test]
fn patterns_start_at_the_corner_of_the_selection() {
    let own = Rect::new(0, 0, 96, 80);
    for filter in [GalleryFilter::Texturizer, GalleryFilter::Patchwork] {
        let expected = run(filter, own, own, 256);
        let selected = run(filter, Rect::new(0, 0, 128, 128), Rect::new(13, 27, 109, 107), 32);
        assert!(selected == expected, "{filter:?} differs from the same area as its own picture");
        let past_canvas = run(filter, Rect::new(-20, -10, 120, 100), own, 32);
        assert!(past_canvas == expected, "{filter:?} moved with the layer's pixels past the canvas");
    }
}

#[test]
fn stained_glass_frames_the_selection() {
    let out = run(GalleryFilter::StainedGlass, Rect::new(0, 0, 128, 128), Rect::new(13, 27, 109, 107), 32);
    let (w, h) = (96, 80);
    let top_and_bottom = (0..w).flat_map(|x| [(x, 0), (x, h - 1)]);
    let sides = (0..h).flat_map(|y| [(0, y), (w - 1, y)]);
    for (x, y) in top_and_bottom.chain(sides) {
        assert!(out[(y * w + x) * 4] < 1e-3, "no frame at ({x}, {y})");
    }
}

#[test]
fn texturizer_coordinates_do_not_overflow_at_the_ends_of_the_coordinate_range() {
    // The bounds begin on the other side of each window, more than the `i32` range away from it.
    for (x0, corner) in [(i32::MIN, 14), (i32::MAX - 12, -14)] {
        let rect = Rect::new(x0, 0, x0 + 12, 12);
        let ctx = Ctx { bounds: Rect::new(corner, 0, corner + 12, 12), mode: ColorMode::Rgb, alpha: true };
        let mut img = Image::new(rect, 4);
        img.data.iter_mut().for_each(|v| *v = 0.5);
        let out = crate::artistic_fx::run(&[GalleryEffect::new(GalleryFilter::Texturizer)], &img, rect, &ctx);
        assert!(out.iter().all(|v| v.is_finite()), "window at {x0}");
    }
}
