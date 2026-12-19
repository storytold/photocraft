//! Interleaved `f32` image regions and sampling helpers.

use photocraft_geom::Rect;
use photocraft_raster::{Surface, scratch};

/// How samples outside an image are read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// Zero (transparent).
    Transparent,
    /// Clamp to the nearest edge pixel.
    Repeat,
    /// Wrap around.
    Wrap,
}

/// A rectangle of interleaved, normalized samples. The samples come from, and go back to, the
/// scratch pool.
#[derive(Debug, PartialEq)]
pub struct Image {
    pub rect: Rect,
    /// Channels per pixel (alpha last when the surface has alpha).
    pub ch: usize,
    pub data: Vec<f32>,
}

impl Clone for Image {
    fn clone(&self) -> Self {
        let mut data = scratch::take(self.data.len(), 0.0f32);
        data.copy_from_slice(&self.data);
        Image { rect: self.rect, ch: self.ch, data }
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        scratch::give(std::mem::take(&mut self.data));
    }
}

impl Image {
    /// Reads `rect` from a surface.
    pub fn read(s: &Surface, rect: Rect) -> Self {
        Image { rect, ch: s.channels(), data: s.read_region(rect) }
    }

    /// Reads `rect`, repeating the nearest pixel of `extent` for samples outside it. Photoshop
    /// treats the canvas edge this way when filtering a layer, so a blur doesn't fade a
    /// full-canvas layer to transparent at the document edge.
    pub fn read_clamped(s: &Surface, rect: Rect, extent: Rect) -> Self {
        let inner = rect.intersect(&extent);
        if inner.is_empty() || inner == rect {
            return Self::read(s, rect);
        }
        let src = Self::read(s, inner);
        let mut img = Self::new(rect, src.ch);
        let ch = src.ch;
        if ch == 0 {
            return img;
        }
        let stride = rect.width() as usize * ch;
        let left = inner.x0.abs_diff(rect.x0) as usize * ch;
        let inner_stride = inner.width() as usize * ch;
        let top = inner.y0.abs_diff(rect.y0) as usize * stride;
        let (above, rest) = img.data.split_at_mut(top);
        let (middle, below) = rest.split_at_mut(inner.height() as usize * stride);
        for (out, src) in middle.chunks_exact_mut(stride).zip(src.data.chunks_exact(inner_stride)) {
            let (before, rest) = out.split_at_mut(left);
            let (center, after) = rest.split_at_mut(inner_stride);
            center.copy_from_slice(src);
            for pixel in before.chunks_exact_mut(ch) {
                pixel.copy_from_slice(&src[..ch]);
            }
            for pixel in after.chunks_exact_mut(ch) {
                pixel.copy_from_slice(&src[inner_stride - ch..]);
            }
        }
        // Repeated rows include the already extended left and right corners.
        for row in above.chunks_exact_mut(stride) {
            row.copy_from_slice(&middle[..stride]);
        }
        for row in below.chunks_exact_mut(stride) {
            row.copy_from_slice(&middle[middle.len() - stride..]);
        }
        img
    }

    /// The samples, taken out of the image (it can't be destructured: it returns them to the
    /// pool on drop).
    pub fn into_data(mut self) -> Vec<f32> {
        std::mem::take(&mut self.data)
    }

    /// New zeroed image.
    pub fn new(rect: Rect, ch: usize) -> Self {
        Image { rect, ch, data: scratch::take(rect.width() as usize * rect.height() as usize * ch, 0.0) }
    }

    #[inline]
    pub fn w(&self) -> i32 {
        self.rect.width() as i32
    }

    #[inline]
    fn index(&self, x: i32, y: i32) -> usize {
        ((y - self.rect.y0) as usize * self.rect.width() as usize + (x - self.rect.x0) as usize) * self.ch
    }

    /// Sample at integer coordinates; 0 outside.
    #[inline]
    pub fn get(&self, x: i32, y: i32, c: usize) -> f32 {
        if self.rect.contains(x, y) { self.data[self.index(x, y) + c] } else { 0.0 }
    }

    /// Samples of the pixels of a one-pixel-high rectangle (must be inside).
    #[inline]
    pub fn row(&self, r: Rect) -> &[f32] {
        let i = self.index(r.x0, r.y0);
        &self.data[i..i + r.width() as usize * self.ch]
    }

    /// Pixel slice at `(x, y)` (must be inside).
    #[inline]
    pub fn px(&self, x: i32, y: i32) -> &[f32] {
        let i = self.index(x, y);
        &self.data[i..i + self.ch]
    }

    /// Sample with an edge policy relative to `area`.
    #[inline]
    pub fn get_edge(&self, x: i32, y: i32, c: usize, edge: Edge, area: Rect) -> f32 {
        if area.is_empty() {
            return 0.0;
        }
        if area.contains(x, y) {
            return self.get(x, y, c);
        }
        match edge {
            Edge::Transparent => 0.0,
            Edge::Repeat => self.get(x.clamp(area.x0, area.x1 - 1), y.clamp(area.y0, area.y1 - 1), c),
            Edge::Wrap => {
                let (w, h) = (area.width().max(1) as i32, area.height().max(1) as i32);
                self.get(area.x0 + (x - area.x0).rem_euclid(w), area.y0 + (y - area.y0).rem_euclid(h), c)
            }
        }
    }

    /// Bilinear sample of the premultiplied pixel at `(x, y)` (pixel centres
    /// at `.5`), written to `out` (straight colour, alpha last).
    pub fn sample(&self, x: f32, y: f32, edge: Edge, area: Rect, alpha: bool, out: &mut [f32]) {
        let (fx, fy) = (x - 0.5, y - 0.5);
        let (x0, y0) = (fx.floor(), fy.floor());
        let (ax, ay) = (fx - x0, fy - y0);
        let (x0, y0) = (x0 as i32, y0 as i32);
        let n = self.ch;
        // Check the whole footprint once. The stored region can be smaller than the sampling
        // frame, or include pixels outside it that still need the edge policy (#25520).
        let inner = self.rect.intersect(&area);
        if inner.contains(x0, y0) && inner.contains(x0 + 1, y0 + 1) {
            let top = self.index(x0, y0);
            let bottom = top + self.rect.width() as usize * n;
            let rows = [&self.data[top..top + 2 * n], &self.data[bottom..bottom + 2 * n]];
            self.bilinear(ax, ay, alpha, out, |dx, dy, c| rows[dy][dx * n + c]);
        } else {
            self.bilinear(ax, ay, alpha, out, |dx, dy, c| self.get_edge(x0 + dx as i32, y0 + dy as i32, c, edge, area));
        }
    }

    /// Share the interpolation and alpha arithmetic without testing the edge policy per channel.
    #[inline]
    fn bilinear(&self, ax: f32, ay: f32, alpha: bool, out: &mut [f32], channel: impl Fn(usize, usize, usize) -> f32) {
        let n = self.ch;
        out.fill(0.0);
        let mut acc_a = 0.0;
        for (dx, dy, wgt) in [(0, 0, (1.0 - ax) * (1.0 - ay)), (1, 0, ax * (1.0 - ay)), (0, 1, (1.0 - ax) * ay), (1, 1, ax * ay)] {
            if wgt <= 0.0 {
                continue;
            }
            let a = if alpha { channel(dx, dy, n - 1) } else { 1.0 };
            for (c, o) in out.iter_mut().enumerate().take(if alpha { n - 1 } else { n }) {
                *o += channel(dx, dy, c) * a * wgt;
            }
            acc_a += a * wgt;
        }
        if alpha {
            if acc_a > 0.0 {
                for o in out.iter_mut().take(n - 1) {
                    *o /= acc_a;
                }
            }
            out[n - 1] = acc_a;
        }
    }

    /// Copy of the samples inside `out` (for identity passes).
    pub fn crop(&self, out: Rect) -> Vec<f32> {
        let mut v = Vec::with_capacity(out.width() as usize * out.height() as usize * self.ch);
        for y in out.y0..out.y1 {
            for x in out.x0..out.x1 {
                for c in 0..self.ch {
                    v.push(self.get(x, y, c));
                }
            }
        }
        v
    }
}

/// Premultiplies colour channels by alpha (in place). No-op without alpha.
pub fn premultiply(data: &mut [f32], ch: usize, alpha: bool) {
    if !alpha {
        return;
    }
    for px in data.chunks_exact_mut(ch) {
        let a = px[ch - 1];
        for v in px.iter_mut().take(ch - 1) {
            *v *= a;
        }
    }
}

/// Inverse of [`premultiply`].
pub fn unpremultiply(data: &mut [f32], ch: usize, alpha: bool) {
    if !alpha {
        return;
    }
    for px in data.chunks_exact_mut(ch) {
        let a = px[ch - 1];
        for v in px.iter_mut().take(ch - 1) {
            *v = if a > 1e-7 { *v / a } else { 0.0 };
        }
    }
}
