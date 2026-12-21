//! Convert to Smart Object keeps only the covered pixels of its render as the layer's cache. It
//! finds their bounds a row at a time and converts just those pixels, instead of joining every
//! pixel to the bounds and turning the whole canvas-sized render into a surface to crop it: the
//! bounds and the cache must come out the same either way.

use photocraft_geom::Rect;
use serde_json::json;

use super::{alpha_bounds, buffer_to_surface, surface_over};

fn pixel_format() -> super::PixelFormat {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.active().unwrap().doc.pixel_format()
}

/// Every covered pixel of `buf` joined to the bounds one by one.
fn every_covered_pixel(buf: &photocraft_compose::Buffer) -> Rect {
    let w = buf.rect.width() as usize;
    buf.px.iter().enumerate().filter(|(_, p)| p[3] > 0.0).fold(Rect::EMPTY, |r, (i, _)| {
        let (x, y) = (buf.rect.x0 + (i % w) as i32, buf.rect.y0 + (i / w) as i32);
        r.union(&Rect::new(x, y, x + 1, y + 1))
    })
}

#[test]
fn the_cache_from_the_covered_pixels_is_the_whole_render_cropped() {
    let fmt = pixel_format();
    // A render reaching past the canvas's top-left, with a block, a lone faint pixel, and colour
    // without coverage.
    let rect = Rect::new(-4, -2, 60, 46);
    let (w, h) = (rect.width() as usize, rect.height() as usize);
    let at = |x: i32, y: i32| (y - rect.y0) as usize * w + (x - rect.x0) as usize;
    let mut px = vec![[0.0f32; 4]; w * h];
    for y in 5..9 {
        for x in 10..20 {
            px[at(x, y)] = [x as f32 / 20.0, y as f32 / 9.0, 0.25, 1.0];
        }
    }
    px[at(40, 30)] = [0.5, 0.5, 0.5, 0.02];
    px[at(55, 40)] = [1.0, 1.0, 1.0, 0.0];
    let buf = photocraft_compose::Buffer { rect, px };

    let b = alpha_bounds(&buf, rect);
    assert_eq!(b, every_covered_pixel(&buf));
    assert!(b.contains(40, 30) && !b.contains(55, 40), "a faint pixel counts, colour without coverage doesn't: {b:?}");
    let fast = surface_over(&buf, b, fmt);
    let whole = photocraft_algo::resample::crop_surface(&buffer_to_surface(&buf, fmt), b);
    assert_eq!(fast.to_interleaved(rect), whole.to_interleaved(rect), "the same pixels as cropping the whole render");

    // A render covered everywhere, and one covered nowhere.
    let full = photocraft_compose::Buffer { rect, px: vec![[0.2, 0.4, 0.6, 1.0]; w * h] };
    assert_eq!(alpha_bounds(&full, rect), rect);
    assert_eq!(surface_over(&full, rect, fmt).to_interleaved(rect), buffer_to_surface(&full, fmt).to_interleaved(rect));
    let clear = photocraft_compose::Buffer { rect, px: vec![[1.0, 1.0, 1.0, 0.0]; w * h] };
    assert!(alpha_bounds(&clear, rect).is_empty());
}
