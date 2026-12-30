//! RAW Develop uses one inverse mapping for the preview and the full-size image.

use photocraft_raw::{Developed, RawError};

use crate::IoError;
use crate::camera_raw_xmp::Crop;

/// Rotate the upright image, flip it along the displayed axes, then straighten it.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct RawGeometry {
    /// Clockwise quarter turns, 0 to 3.
    pub turns: u8,
    pub flip_horizontal: bool,
    pub flip_vertical: bool,
    /// Clockwise correction in degrees, −45 to 45.
    pub angle: f32,
}

impl RawGeometry {
    pub fn is_valid(self) -> bool {
        self.turns < 4 && (-45.0..=45.0).contains(&self.angle)
    }

    pub fn is_identity(self) -> bool {
        self.angle == 0.0 && self.orientation() == 1
    }

    /// The TIFF orientation for the quarter turns and flips. The crop follows these
    /// operations. Straightening holds the crop fixed and moves the image under it.
    pub fn orientation(self) -> u16 {
        let flips = usize::from(self.flip_horizontal) + 2 * usize::from(self.flip_vertical);
        // Columns: no flip, horizontal, vertical, both.
        [[1, 2, 4, 3], [6, 5, 7, 8], [3, 4, 2, 1], [8, 7, 5, 6]][usize::from(self.turns % 4)][flips]
    }

    /// Frame size before the crop, given the size of the upright image.
    pub fn size(self, w: usize, h: usize) -> (usize, usize) {
        if self.turns % 2 == 1 { (h, w) } else { (w, h) }
    }

    /// Prepare a transform for the upright input size `w × h`.
    pub fn mapping(self, w: usize, h: usize) -> RawMapping {
        let (ow, oh) = self.size(w, h);
        let (sin, cos) = self.angle.to_radians().sin_cos();
        // Zoom until all four corners of the output frame fit inside the source.
        let zoom = cos.abs() + sin.abs() * ow.max(oh) as f32 / ow.min(oh).max(1) as f32;
        let x = [cos / zoom, sin / zoom];
        let y = [-x[1], x[0]];
        let neg = |[a, b]: [f32; 2]| [-a, -b];
        // Undo the flips and turns after mapping the straightened image back.
        let (row_x, row_y) = match self.orientation() {
            2 => (neg(x), y),
            3 => (neg(x), neg(y)),
            4 => (x, neg(y)),
            5 => (y, x),
            6 => (y, neg(x)),
            7 => (neg(y), neg(x)),
            8 => (neg(y), x),
            _ => (x, y),
        };
        let center = |n: usize| (n as f32 - 1.0) * 0.5;
        RawMapping { input: [center(w), center(h)], output: [center(ow), center(oh)], row_x, row_y }
    }
}

/// A mapping from the transformed frame to the upright image.
#[derive(Clone, Copy, Debug)]
pub struct RawMapping {
    input: [f32; 2],
    output: [f32; 2],
    row_x: [f32; 2],
    row_y: [f32; 2],
}

impl RawMapping {
    /// Map a point before cropping. Pixel centers start at (0, 0). Edges start at
    /// (−0.5, −0.5). The caller clamps samples at the image boundaries.
    #[inline]
    pub fn source(&self, x: f32, y: f32) -> [f32; 2] {
        let dx = x - self.output[0];
        let dy = y - self.output[1];
        let offset = |[a, b]: [f32; 2]| dx * a + dy * b;
        [self.input[0] + offset(self.row_x), self.input[1] + offset(self.row_y)]
    }
}

/// Make only the requested pixels. Exact turns and flips never interpolate samples.
pub(super) fn apply(dev: &mut Developed, geometry: RawGeometry, crop: Option<Crop>) -> Result<(), IoError> {
    if geometry.is_identity() && crop.is_none() {
        return Ok(());
    }
    let (w, h) = (dev.width as usize, dev.height as usize);
    let bad = || IoError::Raw(RawError::Malformed(format!("invalid developed {w}×{h} RGB frame")));
    let src = dev.rgb.as_chunks::<3>().0;
    if w == 0 || h == 0 || w.checked_mul(h) != Some(src.len()) {
        return Err(bad());
    }
    let (ow, oh) = geometry.size(w, h);
    let (x0, y0, x1, y1) = crop.and_then(|c| c.pixels(ow, oh)).unwrap_or((0, 0, ow, oh));
    let (width, height) = (x1 - x0, y1 - y0);
    // A crop cannot increase the number of samples in the validated input.
    let mut out = Vec::new();
    out.try_reserve_exact(width * height * 3).map_err(|_| IoError::OutOfMemory("RAW transform".into()))?;
    if geometry.is_identity() {
        for y in y0..y1 {
            out.extend_from_slice(&dev.rgb[(y * w + x0) * 3..(y * w + x1) * 3]);
        }
    } else {
        let map = geometry.mapping(w, h);
        for y in y0..y1 {
            for x in x0..x1 {
                let [sx, sy] = map.source(x as f32, y as f32);
                let ix = (sx as usize).min(w - 1);
                let iy = (sy as usize).min(h - 1);
                let a = src[iy * w + ix];
                if geometry.angle == 0.0 {
                    out.extend_from_slice(&a);
                    continue;
                }
                let jx = (ix + 1).min(w - 1);
                let jy = (iy + 1).min(h - 1);
                let [b, c, d] = [src[iy * w + jx], src[jy * w + ix], src[jy * w + jx]];
                let dx = (sx - ix as f32).clamp(0.0, 1.0);
                let dy = (sy - iy as f32).clamp(0.0, 1.0);
                for ch in 0..3 {
                    let top = f32::from(a[ch]) * (1.0 - dx) + f32::from(b[ch]) * dx;
                    let bottom = f32::from(c[ch]) * (1.0 - dx) + f32::from(d[ch]) * dx;
                    out.push((top * (1.0 - dy) + bottom * dy).round() as u16);
                }
            }
        }
    }
    dev.rgb = out;
    dev.width = u32::try_from(width).map_err(|_| bad())?;
    dev.height = u32::try_from(height).map_err(|_| bad())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turns_and_flips_move_the_same_pixel_as_its_crop() {
        let (w, h) = (8, 6);
        let crop = Crop { left: 0.125, right: 0.25, top: 0.0, bottom: 1.0 / h as f32 };
        for turns in 0..4 {
            for flip_horizontal in [false, true] {
                for flip_vertical in [false, true] {
                    let g = RawGeometry { turns, flip_horizontal, flip_vertical, angle: 0.0 };
                    let (ow, oh) = g.size(w, h);
                    let (x, y) = [(1, 0), (h - 1, 1), (w - 2, h - 1), (0, w - 2)][usize::from(turns)];
                    let x = if flip_horizontal { ow - 1 - x } else { x };
                    let y = if flip_vertical { oh - 1 - y } else { y };
                    assert_eq!(crop.oriented(g.orientation()).pixels(ow, oh), Some((x, y, x + 1, y + 1)));
                    assert_eq!(g.mapping(w, h).source(x as f32, y as f32), [1.0, 0.0]);
                }
            }
        }
    }

    #[test]
    fn straightening_keeps_the_center_and_zooms_only_enough_to_fill_the_frame() {
        for (w, h) in [(600, 400), (256, 256), (20, 1200)] {
            for angle in [-45.0, -2.5, 0.5, 43.0] {
                let map = RawGeometry { angle, ..Default::default() }.mapping(w, h);
                let (cx, cy) = ((w as f32 - 1.0) / 2.0, (h as f32 - 1.0) / 2.0);
                assert_eq!(map.source(cx, cy), [cx, cy]);
                assert_eq!(map.source(cx + 1.0, cy)[1] < cy, angle > 0.0);
                let mut least_margin = f32::MAX;
                for x in [-0.5, w as f32 - 0.5] {
                    for y in [-0.5, h as f32 - 0.5] {
                        let [sx, sy] = map.source(x, y);
                        let margin = (sx + 0.5).min(w as f32 - 0.5 - sx).min(sy + 0.5).min(h as f32 - 0.5 - sy);
                        least_margin = least_margin.min(margin);
                    }
                }
                assert!(least_margin.abs() < 0.001);
            }
        }
    }
}
