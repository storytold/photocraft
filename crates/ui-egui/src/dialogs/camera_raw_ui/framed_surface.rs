//! Frame the upright RAW pixels once for both the proxy and the full-size preview.

use photocraft_algo::transform::{Homography, Interp, WARP_REACH, warp_surface_in_canvas_clipped};
use photocraft_geom::Rect;
use photocraft_io::{camera_raw_xmp::Crop, raw::RawGeometry};
use photocraft_raster::Surface;

/// `area` and `crop` are upright, before the user's turns and flips.
pub(super) fn frame(surf: &Surface, area: Rect, geometry: RawGeometry, crop: Option<Crop>) -> Result<(Surface, Rect), String> {
    if !geometry.is_valid() {
        return Err(tl!("Invalid RAW Develop transform").into());
    }
    if area.is_empty() || area.width().max(area.height()) > WARP_REACH as u32 || area.size().area() > 512_000_000 {
        return Err(tl!("RAW Develop preview bounds are too large").into());
    }
    let (w, h) = (area.width() as usize, area.height() as usize);
    let (ow, oh) = geometry.size(w, h);
    let (x0, y0, x1, y1) = crop.and_then(|c| c.oriented(geometry.orientation()).pixels(ow, oh)).unwrap_or((0, 0, ow, oh));
    let cut = Rect::new(x0 as i32, y0 as i32, x1 as i32, y1 as i32);
    if geometry.is_identity() {
        // Both box_proxy and DetailPreview read relative to this rectangle. Share the source tiles.
        return Ok((surf.clone(), cut.translate(area.x0, area.y0)));
    }

    // The warp uses pixel edges. The shared RAW mapping uses pixel centers.
    // Take differences over the full frame to keep precision on large photographs.
    let map = geometry.mapping(w, h);
    let edge = |x: usize, y: usize| map.source(x as f32 - 0.5, y as f32 - 0.5).map(|v| f64::from(v) + 0.5);
    let [x, y] = edge(0, 0);
    let [right_x, right_y] = edge(ow, 0);
    let [bottom_x, bottom_y] = edge(0, oh);
    let (a, b) = ((right_x - x) / ow as f64, (bottom_x - x) / oh as f64);
    let (c, d) = ((right_y - y) / ow as f64, (bottom_y - y) / oh as f64);
    let tx = f64::from(area.x0) + x + a * x0 as f64 + b * y0 as f64;
    let ty = f64::from(area.y0) + y + c * x0 as f64 + d * y0 as f64;
    let inverse = Homography([a, b, tx, c, d, ty, 0.0, 0.0, 1.0]);
    let forward = inverse.inverse().ok_or_else(|| tl!("Invalid RAW Develop transform").to_string())?;
    let interp = if geometry.angle == 0.0 { Interp::Nearest } else { Interp::Bilinear };
    let clip = Rect::from_size(cut.size());
    let pixels = warp_surface_in_canvas_clipped(surf, area, &forward, interp, area, clip).map_err(|err| err.to_string())?;
    Ok((pixels, clip))
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_color::PixelFormat;

    #[test]
    fn the_clockwise_preview_moves_the_bottom_left_to_the_top_left() -> Result<(), String> {
        let area = Rect::new(10, -3, 14, -1);
        let mut src = Surface::new(PixelFormat::RGBA16);
        for y in 0..2 {
            for x in 0..4 {
                let at = Rect::from_xywh(area.x0 + x, area.y0 + y, 1, 1);
                src.fill_rect(at, &[x as f32 / 4.0, y as f32, 0.5, 1.0]);
            }
        }
        let turn = RawGeometry { turns: 1, ..Default::default() };
        let (shown, bounds) = frame(&src, area, turn, None)?;
        assert_eq!(bounds, Rect::new(0, 0, 2, 4));
        for y in 0..4 {
            for x in 0..2 {
                for channel in 0..4 {
                    assert_eq!(shown.sample_channel(x, y, channel), src.sample_channel(area.x0 + y, area.y1 - 1 - x, channel));
                }
            }
        }

        let crop = Some(Crop { top: 0.0, bottom: 0.5, left: 0.25, right: 0.75 });
        let (kept, upright) = frame(&src, area, RawGeometry::default(), crop)?;
        assert_eq!(upright, Rect::new(11, -3, 13, -2));
        assert_eq!(kept.generation(), src.generation());
        let (cut, bounds) = frame(&src, area, turn, crop)?;
        assert_eq!(bounds, Rect::new(0, 0, 1, 2));
        for y in 0..2 {
            for channel in 0..4 {
                assert_eq!(cut.sample_channel(0, y, channel), kept.sample_channel(11 + y, -3, channel));
            }
        }
        Ok(())
    }

    #[test]
    fn straightening_fills_all_four_corners_after_a_flip_and_turn() -> Result<(), String> {
        let area = Rect::new(0, 0, 19, 12);
        let mut src = Surface::new(PixelFormat::RGBA16);
        src.fill_rect(area, &[0.125, 0.5, 0.875, 1.0]);
        for angle in [-45.0, -0.1, 1.5, 35.0] {
            let geometry = RawGeometry { turns: 3, flip_vertical: true, angle, ..Default::default() };
            let (shown, bounds) = frame(&src, area, geometry, None)?;
            assert_eq!(bounds, Rect::new(0, 0, 12, 19));
            for (x, y) in [(0, 0), (11, 0), (11, 18), (0, 18)] {
                assert!((shown.sample_channel(x, y, 2) - 0.875).abs() < 0.001);
                assert!(shown.sample_channel(x, y, 3) > 0.999);
            }
        }
        Ok(())
    }
}
