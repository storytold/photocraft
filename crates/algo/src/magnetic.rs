//! Magnetic Lasso edge tracing: a selection border that snaps to the strongest edges near the
//! pointer.
//!
//! Between two fastening points the border is the cheapest 8-connected pixel path, where pixels on
//! a strong, well-localised edge are cheap and the rest are expensive: the "live wire" of
//! Mortensen & Barrett, *Intelligent Scissors for Image Composition* (SIGGRAPH 1995). A link costs
//! a weighted sum of an edge-strength term, an edge-centre term (non-maximum suppression across the
//! edge, in place of the paper's Laplacian zero crossings) and a gradient-direction term that keeps
//! the border running along the edge. The search stays in a corridor, the pixels within the
//! detection width of the pointer's path, and a small pull towards that path keeps the border on
//! the pointer where there is no edge, so it never jumps to an edge the pointer did not go near.
//! Points on an edge are placed at its sub-pixel centre, so the border lands on the edge rather than
//! half a pixel beside it.
//!
//! Pixels are read lazily in blocks through a caller-supplied fetch (a layer's pixels or the
//! composite), so tracing on a 36 MP image reads only the area around the border.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, VecDeque};
use std::f32::consts::{PI, SQRT_2};

use photocraft_geom::Rect;

/// Side of the cached pixel blocks (px).
const BLOCK: i32 = 128;
/// Blocks kept before the cache starts over (128² RGBA8 is 64 KiB, so at most 64 MiB).
const MAX_BLOCKS: usize = 1024;
/// Longest stretch of the pointer's path searched at once (px). Longer paths are traced in pieces
/// that meet on an edge, which bounds every search to a small area.
const PIECE: f64 = 256.0;
/// Longest pointer path [`Tracer::trace`] follows (px); a longer one is returned as is.
pub const MAX_GUIDE_LENGTH: f64 = 262_144.0;
/// Detection width limits (px), as in Photoshop's options bar.
pub const WIDTH_RANGE: (f64, f64) = (1.0, 256.0);

// Link cost weights: Mortensen & Barrett's 0.43 (edge centre) / 0.43 (strength) / 0.14
// (direction), a cost per pixel of length so the border never wanders along an edge for free, and
// the pull towards the pointer's path.
const W_CENTRE: f32 = 0.43;
const W_STRENGTH: f32 = 0.43;
const W_DIRECTION: f32 = 0.14;
const W_LENGTH: f32 = 0.02;
const W_GUIDE: f32 = 0.4;
/// Steps weaker than this (0..1, about 2.5 of 255 levels) are never edges, whatever the contrast.
const MIN_STEP: f32 = 0.01;
/// The least a sharp step needs, as a share of full range, at 100 % contrast; in proportion below.
/// Where noise is the strongest thing around, this is what lets the contrast hold it back. It stays
/// under the faint edges of #33367: a step of 5 levels at 10 % and of 20 levels at 50 %.
const FLOOR_PER_CONTRAST: f32 = 0.14;
/// The direction term where either pixel has no edge direction (the mean of the term).
const NEUTRAL_DIRECTION: f32 = 2.0 / 3.0;

/// The 8 neighbours, in the order `Search::from` records them.
const DIRS: [(i32, i32); 8] = [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1)];

/// Detection settings: the Magnetic Lasso options bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// Detection width (px): the border follows only edges this close to the pointer's path.
    pub width: f64,
    /// Contrast (0..1): a sharp step is an edge from this share of the strongest one within the
    /// width around it, so a faint edge with nothing stronger beside it counts too (#33367). It
    /// also needs 14 % of this share of full range, so a higher contrast ignores stronger noise. A
    /// soft step needs this share of full range. Steps under 1 % of full range are never edges.
    pub contrast: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { width: 10.0, contrast: 0.1 }
    }
}

impl Settings {
    /// Settings clamped to their ranges (width 1..256 px, contrast 1..100 %); NaN takes the default.
    pub fn new(width: f64, contrast: f32) -> Self {
        let d = Settings::default();
        let width = if width.is_finite() { width.clamp(WIDTH_RANGE.0, WIDTH_RANGE.1) } else { d.width };
        let contrast = if contrast.is_finite() { contrast.clamp(0.01, 1.0) } else { d.contrast };
        Settings { width, contrast }
    }

    /// The strength a step needs to have any influence: [`MIN_STEP`], more at a higher contrast.
    fn floor(&self) -> f32 {
        (self.contrast * FLOOR_PER_CONTRAST).max(MIN_STEP)
    }

    /// The corridor's radius: the detection width plus room for an 8-connected path.
    fn radius(&self) -> f64 {
        self.width + 1.5
    }
}

/// Reads straight-alpha RGBA8 pixels of a rectangle inside the image, row-major. A result of the
/// wrong length reads as transparent.
pub type Fetch<'a> = dyn FnMut(Rect) -> Vec<[u8; 4]> + 'a;

/// Edge tracing over one image, caching the pixels it has read.
#[derive(Debug)]
pub struct Tracer {
    bounds: Rect,
    blocks: HashMap<(i32, i32), Vec<[u8; 4]>>,
}

impl Tracer {
    /// A tracer for an image covering `bounds` (document pixels).
    pub fn new(bounds: Rect) -> Self {
        Tracer { bounds, blocks: HashMap::new() }
    }

    pub fn bounds(&self) -> Rect {
        self.bounds
    }

    /// Pixels read so far (for tests and diagnostics).
    pub fn cached_pixels(&self) -> usize {
        self.blocks.values().map(Vec::len).sum()
    }

    /// Where a fastening point near `p` goes: the centre of the most prominent edge within the
    /// detection width, or `p` itself (kept inside the image) when there is no edge
    /// (see [`Settings::contrast`]). `None` when `p` is not a finite point or the image is empty.
    pub fn snap(&mut self, fetch: &mut Fetch, p: [f64; 2], s: Settings) -> Option<[f64; 2]> {
        let s = Settings::new(s.width, s.contrast);
        let p = self.clamp_point(p)?;
        let r = s.width;
        let (px, py) = self.pixel(p);
        let ri = r.ceil() as i32 + 1;
        let area = Rect::new(px.saturating_sub(ri), py.saturating_sub(ri), px.saturating_add(ri + 1), py.saturating_add(ri + 1)).intersect(&self.bounds);
        let f = self.field(fetch, area, s);
        let mut best: Option<(f32, [f64; 2])> = None;
        for y in area.y0..area.y1 {
            for x in area.x0..area.x1 {
                let Some(i) = f.index(x, y) else { continue };
                let strength = f.strength.get(i).copied().unwrap_or(0.0);
                if !f.on_edge(i) {
                    continue;
                }
                let d = dist([x as f64 + 0.5, y as f64 + 0.5], p);
                if d > r {
                    continue;
                }
                // The strongest edge, a little in favour of the nearer one.
                let score = strength * (1.0 - 0.25 * (d / r) as f32);
                if best.is_none_or(|(b, _)| score > b) {
                    best = Some((score, f.point(i, x, y)));
                }
            }
        }
        Some(best.map_or(p, |(_, q)| q))
    }

    /// The border from `from` to `to` along the edges near `guide`, the pointer's path between
    /// them (`from` and `to` are its ends whatever it holds). It starts at `from` and ends at `to`
    /// exactly (both kept inside the image). Empty when either is not a finite point or the image
    /// is empty.
    pub fn trace(&mut self, fetch: &mut Fetch, from: [f64; 2], to: [f64; 2], guide: &[[f64; 2]], s: Settings) -> Vec<[f64; 2]> {
        let s = Settings::new(s.width, s.contrast);
        let (Some(from), Some(to)) = (self.clamp_point(from), self.clamp_point(to)) else { return Vec::new() };
        let mut g = Vec::with_capacity(guide.len().saturating_add(2));
        g.push(from);
        g.extend(guide.iter().filter_map(|q| self.clamp_point(*q)));
        g.push(to);
        // A coarse guide is enough for the corridor, and much cheaper to draw.
        let g = simplify(&g, 0.5);
        if length(&g) > MAX_GUIDE_LENGTH {
            return g;
        }
        let pieces = split(&g, PIECE);
        let mut out = vec![from];
        let mut cur = from;
        let last = pieces.len().saturating_sub(1);
        for (k, piece) in pieces.iter().enumerate() {
            let target = if k == last { to } else { piece.last().and_then(|q| self.snap(fetch, *q, s)).unwrap_or(to) };
            out.extend(self.trace_piece(fetch, cur, target, piece, s).into_iter().skip(1));
            cur = target;
        }
        // Within half a pixel: drops the staircase of pixel steps, keeps the curve of an edge.
        simplify(&out, 0.5)
    }

    /// One piece of [`Tracer::trace`]: the cheapest path from `a` to `b` in the corridor around
    /// `guide`, from `a` to `b` inclusive.
    fn trace_piece(&mut self, fetch: &mut Fetch, a: [f64; 2], b: [f64; 2], guide: &[[f64; 2]], s: Settings) -> Vec<[f64; 2]> {
        let rad = s.radius();
        let (ax, ay) = self.pixel(a);
        let (bx, by) = self.pixel(b);
        let mut bbox = Rect::new(ax.min(bx), ay.min(by), ax.max(bx) + 1, ay.max(by) + 1);
        for q in guide {
            let (x, y) = self.pixel(*q);
            bbox = bbox.union(&Rect::new(x, y, x + 1, y + 1));
        }
        let area = bbox.inflate(rad.ceil() as i32 + 1).intersect(&self.bounds);
        let f = self.field(fetch, area, s);
        let mut near = corridor(area, guide, rad);
        let (Some(start), Some(goal)) = (f.index(ax, ay), f.index(bx, by)) else { return vec![a, b] };
        for i in [start, goal] {
            if let Some(v) = near.get_mut(i) {
                *v = 0.0;
            }
        }
        let Some(cells) = search(&f, &near, (rad * rad) as f32, s.floor(), start, goal) else { return vec![a, b] };
        let mut pts: Vec<[f64; 2]> = cells.iter().map(|&i| f.point_at(i)).collect();
        match pts.len() {
            0 | 1 => vec![a, b],
            n => {
                pts[0] = a;
                pts[n - 1] = b;
                pts
            }
        }
    }

    /// `p` kept inside the image, or `None` if it is not a finite point or the image is empty.
    fn clamp_point(&self, p: [f64; 2]) -> Option<[f64; 2]> {
        let b = self.bounds;
        if b.is_empty() || !p[0].is_finite() || !p[1].is_finite() {
            return None;
        }
        Some([p[0].clamp(b.x0 as f64, b.x1 as f64), p[1].clamp(b.y0 as f64, b.y1 as f64)])
    }

    /// The pixel under a point (clamped to the image).
    fn pixel(&self, p: [f64; 2]) -> (i32, i32) {
        let b = self.bounds;
        let c = |v: f64, lo: i32, hi: i32| if v.is_finite() { (v.floor() as i32).clamp(lo, (hi - 1).max(lo)) } else { lo };
        (c(p[0], b.x0, b.x1), c(p[1], b.y0, b.y1))
    }

    /// Edge features over `area` (inside the image).
    fn field(&mut self, fetch: &mut Fetch, area: Rect, s: Settings) -> Field {
        // The limits look as far as the detection width around each pixel: they are computed over
        // the area plus that margin, so a pixel's limit does not depend on which area is asked for.
        let wide = area.inflate(s.width.ceil() as i32).intersect(&self.bounds);
        // Sobel reads one ring beyond the gradient, which reaches two beyond the area.
        let ext = wide.inflate(3).intersect(&self.bounds);
        let px = self.pixels(fetch, ext);
        let mut f = Field::new(area, wide, ext, &px);
        f.set_limits(s);
        f.crop(area)
    }

    /// Straight RGBA8 pixels of `r` (inside the image), through the block cache.
    fn pixels(&mut self, fetch: &mut Fetch, r: Rect) -> Vec<[u8; 4]> {
        let w = r.width() as usize;
        let mut out = vec![[0u8; 4]; w * r.height() as usize];
        if r.is_empty() {
            return out;
        }
        if self.blocks.len() > MAX_BLOCKS {
            self.blocks.clear();
        }
        let (bx0, by0) = (r.x0.div_euclid(BLOCK), r.y0.div_euclid(BLOCK));
        let (bx1, by1) = ((r.x1 - 1).div_euclid(BLOCK), (r.y1 - 1).div_euclid(BLOCK));
        for by in by0..=by1 {
            for bx in bx0..=bx1 {
                let br = Rect::new(
                    bx.saturating_mul(BLOCK),
                    by.saturating_mul(BLOCK),
                    bx.saturating_add(1).saturating_mul(BLOCK),
                    by.saturating_add(1).saturating_mul(BLOCK),
                )
                .intersect(&self.bounds);
                if br.is_empty() {
                    continue;
                }
                let n = br.width() as usize * br.height() as usize;
                let block = self.blocks.entry((bx, by)).or_insert_with(|| {
                    let v = fetch(br);
                    if v.len() == n { v } else { vec![[0; 4]; n] }
                });
                let ov = br.intersect(&r);
                let len = ov.width() as usize;
                for y in ov.y0..ov.y1 {
                    let src = (y - br.y0) as usize * br.width() as usize + (ov.x0 - br.x0) as usize;
                    let dst = (y - r.y0) as usize * w + (ov.x0 - r.x0) as usize;
                    if let (Some(s), Some(d)) = (block.get(src..src + len), out.get_mut(dst..dst + len)) {
                        d.copy_from_slice(s);
                    }
                }
            }
        }
        out
    }
}

/// Edge features of the pixels in an area.
struct Field {
    area: Rect,
    w: usize,
    /// Edge strength: the steepest channel's Sobel gradient, scaled so a sharp step of height `h`
    /// reads `h` (capped at 1).
    strength: Vec<f32>,
    /// Unit gradient of that channel (zero on flat pixels).
    grad: Vec<[f32; 2]>,
    /// The pixel is the strongest across its edge (non-maximum suppression).
    ridge: Vec<bool>,
    /// The gradient of each channel that is steep at the pixel falls to a third or less of the
    /// strength two pixels away across the edge, on both sides (a step) or on one side with a
    /// channel stepping back on the other (a thin line, whose other edge lies there): not a stretch
    /// of a soft gradient, nor the end of one, where every channel keeps its direction. A weaker
    /// step of another channel nearby does not matter.
    sharp: Vec<bool>,
    /// The strength from which the pixel is on an edge ([`Field::set_limits`]).
    limit: Vec<f32>,
    /// From the pixel centre to the edge's sub-pixel centre, along the gradient.
    offset: Vec<[f32; 2]>,
}

impl Field {
    /// Features over `area` from the straight RGBA8 pixels `px` of `ext` (the area plus up to three
    /// pixels around it, inside the image; beyond it the edge pixels repeat). Whether a pixel is
    /// sharp is worked out inside `core` and on ridge pixels elsewhere, which is all
    /// [`Field::set_limits`] reads there.
    fn new(core: Rect, area: Rect, ext: Rect, px: &[[u8; 4]]) -> Field {
        let (ew, eh) = (ext.width() as i32, ext.height() as i32);
        // Premultiplied channels: an opaque shape on transparency has an edge, transparent
        // pixels of different colours do not.
        let ch: Vec<[f32; 4]> = px
            .iter()
            .map(|p| {
                let a = f32::from(p[3]) / 255.0;
                [f32::from(p[0]) / 255.0 * a, f32::from(p[1]) / 255.0 * a, f32::from(p[2]) / 255.0 * a, a]
            })
            .collect();
        let at = |x: i32, y: i32| -> [f32; 4] {
            let (x, y) = ((x - ext.x0).clamp(0, (ew - 1).max(0)), (y - ext.y0).clamp(0, (eh - 1).max(0)));
            ch.get(y as usize * ew.max(0) as usize + x as usize).copied().unwrap_or_default()
        };
        // Each channel's Sobel gradient.
        let sobel = |x: i32, y: i32| -> [[f32; 2]; 4] {
            let (nw, n, ne) = (at(x - 1, y - 1), at(x, y - 1), at(x + 1, y - 1));
            let (w, e) = (at(x - 1, y), at(x + 1, y));
            let (sw, s, se) = (at(x - 1, y + 1), at(x, y + 1), at(x + 1, y + 1));
            std::array::from_fn(|c| {
                let gx = (ne[c] + 2.0 * e[c] + se[c]) - (nw[c] + 2.0 * w[c] + sw[c]);
                let gy = (sw[c] + 2.0 * s[c] + se[c]) - (nw[c] + 2.0 * n[c] + ne[c]);
                [gx, gy]
            })
        };
        // The steepest channel's gradient and its magnitude.
        let steepest = |g: &[[f32; 2]; 4]| -> (f32, [f32; 2]) {
            let mut best = (0.0f32, [0.0f32; 2]);
            for v in g {
                let m2 = v[0] * v[0] + v[1] * v[1];
                if m2 > best.0 {
                    best = (m2, *v);
                }
            }
            (best.0.sqrt(), best.1)
        };
        let scaled = |mag: f32| (mag / 4.0).min(1.0);
        // Each channel's gradient over the area plus two rings: the neighbours across an edge (one
        // ring, inside the image) and the pixels two away from an edge, which the sharpness reads.
        let g2 = area.inflate(2);
        let g2w = g2.width() as usize;
        let g1 = area.inflate(1).intersect(&ext);
        let gw = g1.width() as usize;
        let mut grads = vec![[[0.0f32; 2]; 4]; g2w * g2.height() as usize];
        let mut st = vec![0.0f32; gw * g1.height() as usize];
        let mut gd = vec![[0.0f32; 2]; st.len()];
        for y in g2.y0..g2.y1 {
            for x in g2.x0..g2.x1 {
                let g4 = sobel(x, y);
                if let Some(v) = grads.get_mut((y - g2.y0) as usize * g2w + (x - g2.x0) as usize) {
                    *v = g4;
                }
                if g1.contains(x, y) {
                    let (mag, g) = steepest(&g4);
                    let i = (y - g1.y0) as usize * gw + (x - g1.x0) as usize;
                    if let (Some(sv), Some(gv)) = (st.get_mut(i), gd.get_mut(i)) {
                        *sv = scaled(mag);
                        *gv = if mag > 1e-6 { [g[0] / mag, g[1] / mag] } else { [0.0; 2] };
                    }
                }
            }
        }
        let grad_at = |x: i32, y: i32| -> [[f32; 2]; 4] {
            if g2.contains(x, y) { grads.get((y - g2.y0) as usize * g2w + (x - g2.x0) as usize).copied().unwrap_or_default() } else { [[0.0; 2]; 4] }
        };
        let s_at =
            |x: i32, y: i32| -> f32 { if g1.contains(x, y) { st.get((y - g1.y0) as usize * gw + (x - g1.x0) as usize).copied().unwrap_or(0.0) } else { 0.0 } };
        let w = area.width() as usize;
        let n = w * area.height() as usize;
        let mut f = Field {
            area,
            w,
            strength: vec![0.0; n],
            grad: vec![[0.0; 2]; n],
            ridge: vec![false; n],
            sharp: vec![false; n],
            limit: vec![1.0; n],
            offset: vec![[0.0; 2]; n],
        };
        for y in area.y0..area.y1 {
            for x in area.x0..area.x1 {
                let s0 = s_at(x, y);
                let g = if g1.contains(x, y) { gd.get((y - g1.y0) as usize * gw + (x - g1.x0) as usize).copied().unwrap_or_default() } else { [0.0; 2] };
                let i = (y - area.y0) as usize * w + (x - area.x0) as usize;
                if let Some(v) = f.strength.get_mut(i) {
                    *v = s0;
                }
                if let Some(v) = f.grad.get_mut(i) {
                    *v = g;
                }
                if g == [0.0; 2] {
                    continue;
                }
                // The neighbours across the edge: the gradient rounded to one of 8 directions.
                let q = |v: f32, o: f32| if v.abs() >= 0.4142 * o.abs() { v.signum() as i32 } else { 0 };
                let (dx, dy) = (q(g[0], g[1]), q(g[1], g[0]));
                let (sm, sp) = (s_at(x - dx, y - dy), s_at(x + dx, y + dy));
                let ridge = s0 > 0.0 && s0 >= sm && s0 >= sp;
                if let Some(v) = f.sharp.get_mut(i).filter(|_| ridge || core.contains(x, y)) {
                    let third = s0 / 3.0;
                    let here = grad_at(x, y);
                    // Two pixels away on one side: whether the strength falls there, and whether a
                    // channel steps back there. The image's edge pixels repeat beyond its border, so
                    // a gradient running into the border keeps its strength along it.
                    let steep = |g: &[f32; 2]| scaled(g[0].hypot(g[1])) > third;
                    let side = |sign: i32| {
                        let far = grad_at(x + 2 * sign * dx, y + 2 * sign * dy);
                        // Only the channels that are steep here count: a weaker step of another
                        // channel beside the edge does not make it a stretch of a gradient.
                        let falls = here.iter().zip(&far).all(|(a, b)| !steep(a) || !steep(b));
                        let back = here.iter().zip(&far).any(|(a, b)| a[0] * b[0] + a[1] * b[1] < 0.0 && steep(a) && steep(b));
                        (falls, back)
                    };
                    let ((fall_m, back_m), (fall_p, back_p)) = (side(-1), side(1));
                    *v = (fall_m && (fall_p || back_p)) || (fall_p && back_m);
                }
                if ridge {
                    if let Some(v) = f.ridge.get_mut(i) {
                        *v = true;
                    }
                    // The peak of the parabola through the three strengths.
                    let denom = sm - 2.0 * s0 + sp;
                    let t = if denom < -1e-6 { (0.5 * (sm - sp) / denom).clamp(-0.5, 0.5) } else { 0.0 };
                    if let Some(v) = f.offset.get_mut(i) {
                        *v = [t * dx as f32, t * dy as f32];
                    }
                }
            }
        }
        f
    }

    /// Sets from which strength each pixel is on an edge: [`Settings::contrast`] times the strongest
    /// edge within the width around it for a sharp step (at least [`Settings::floor`]), times full range
    /// for a soft one, which could be any stretch of a gradient.
    fn set_limits(&mut self, s: Settings) {
        let edges = self.strength.iter().zip(&self.ridge).zip(&self.sharp);
        let edges: Vec<f32> = edges.map(|((v, ridge), sharp)| if *ridge && (*sharp || *v >= s.contrast) { *v } else { 0.0 }).collect();
        let strongest = window_max(edges, self.w, s.width.ceil() as usize);
        let floor = s.floor();
        for ((limit, sharp), strongest) in self.limit.iter_mut().zip(&self.sharp).zip(strongest) {
            *limit = if *sharp { (s.contrast * strongest).max(floor) } else { s.contrast };
        }
    }

    /// The features of the pixels of `area`, which lies inside this field's area.
    fn crop(self, area: Rect) -> Field {
        let area = area.intersect(&self.area);
        let w = area.width() as usize;
        let mut rows = Vec::with_capacity(w * area.height() as usize);
        for y in area.y0..area.y1 {
            for x in area.x0..area.x1 {
                rows.push((y - self.area.y0) as usize * self.w + (x - self.area.x0) as usize);
            }
        }
        fn pick<T: Copy + Default>(v: &[T], idx: &[usize]) -> Vec<T> {
            idx.iter().map(|&i| v.get(i).copied().unwrap_or_default()).collect()
        }
        Field {
            area,
            w,
            strength: pick(&self.strength, &rows),
            grad: pick(&self.grad, &rows),
            ridge: pick(&self.ridge, &rows),
            sharp: pick(&self.sharp, &rows),
            limit: rows.iter().map(|&i| self.limit.get(i).copied().unwrap_or(1.0)).collect(),
            offset: pick(&self.offset, &rows),
        }
    }

    /// Whether pixel `i` is the centre of an edge.
    fn on_edge(&self, i: usize) -> bool {
        let at = |v: &[f32]| v.get(i).copied();
        self.ridge.get(i).copied().unwrap_or(false) && at(&self.strength) >= at(&self.limit)
    }

    fn h(&self) -> usize {
        self.strength.len() / self.w.max(1)
    }

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        self.area.contains(x, y).then(|| (y - self.area.y0) as usize * self.w + (x - self.area.x0) as usize)
    }

    /// Where the border runs through pixel `i` at (`x`, `y`): the edge's sub-pixel centre on an edge,
    /// else the pixel centre.
    fn point(&self, i: usize, x: i32, y: i32) -> [f64; 2] {
        let o = if self.on_edge(i) { self.offset.get(i).copied().unwrap_or_default() } else { [0.0; 2] };
        [x as f64 + 0.5 + f64::from(o[0]), y as f64 + 0.5 + f64::from(o[1])]
    }

    fn point_at(&self, i: usize) -> [f64; 2] {
        let (x, y) = ((i % self.w.max(1)) as i32 + self.area.x0, (i / self.w.max(1)) as i32 + self.area.y0);
        self.point(i, x, y)
    }
}

/// Squared distance from each pixel centre of `area` to the polyline `guide`, infinite beyond
/// `rad`: the corridor the border may use.
fn corridor(area: Rect, guide: &[[f64; 2]], rad: f64) -> Vec<f32> {
    let w = area.width() as usize;
    let mut near = vec![f32::INFINITY; w * area.height() as usize];
    let r2 = rad * rad;
    let single;
    let segs: &[[f64; 2]] = match guide {
        [p] => {
            single = [*p, *p];
            &single
        }
        _ => guide,
    };
    for s in segs.windows(2) {
        let (a, b) = (s[0], s[1]);
        let lo = |u: f64, v: f64| (u.min(v) - rad).floor() as i32;
        let hi = |u: f64, v: f64| (u.max(v) + rad).ceil() as i32 + 1;
        let r = Rect::new(lo(a[0], b[0]), lo(a[1], b[1]), hi(a[0], b[0]), hi(a[1], b[1])).intersect(&area);
        for y in r.y0..r.y1 {
            for x in r.x0..r.x1 {
                let d2 = dist2_segment([x as f64 + 0.5, y as f64 + 0.5], a, b);
                if d2 <= r2
                    && let Some(v) = near.get_mut((y - area.y0) as usize * w + (x - area.x0) as usize)
                {
                    *v = v.min(d2 as f32);
                }
            }
        }
    }
    near
}

/// The largest value within `r` rows and columns of each cell of `v`, whose rows are `w` long.
fn window_max(mut v: Vec<f32>, w: usize, r: usize) -> Vec<f32> {
    let h = v.len() / w.max(1);
    let mut line = Vec::new();
    // Positions in `line` whose values fall from front to back: the front is the window's largest.
    let mut top: VecDeque<usize> = VecDeque::new();
    let rows = (0..h).map(|y| (y * w, 1, w));
    let columns = (0..w).map(|x| (x, w, h));
    for (first, step, n) in rows.chain(columns) {
        line.clear();
        line.extend(v.iter().skip(first).step_by(step).take(n).copied());
        top.clear();
        let mut next = 0;
        for (k, out) in v.iter_mut().skip(first).step_by(step).take(n).enumerate() {
            while next < n && next <= k + r {
                while top.back().is_some_and(|&b| line[b] <= line[next]) {
                    top.pop_back();
                }
                top.push_back(next);
                next += 1;
            }
            while top.front().is_some_and(|&t| t + r < k) {
                top.pop_front();
            }
            *out = top.front().map_or(0.0, |&t| line[t]);
        }
    }
    v
}

/// The cheapest 8-connected path from `start` to `goal` through the corridor `near` (squared
/// distances to the guide, `rad2` at its rim), as field indices from `start` to `goal`. Steps under
/// `floor` have no influence.
fn search(f: &Field, near: &[f32], rad2: f32, floor: f32, start: usize, goal: usize) -> Option<Vec<usize>> {
    let (w, h) = (f.w, f.h());
    let n = w * h;
    // Cost of entering each pixel, per pixel of length, and its edge tangent.
    let mut node = vec![f32::INFINITY; n];
    let mut tangent = vec![[0.0f32; 2]; n];
    for i in 0..n {
        let d2 = near.get(i).copied().unwrap_or(f32::INFINITY);
        if !d2.is_finite() {
            continue;
        }
        let s = f.strength.get(i).copied().unwrap_or(0.0);
        let limit = f.limit.get(i).copied().unwrap_or(1.0);
        // No pull below the limit, full pull from twice the limit (at least 0.02 above it), a little
        // more for stronger edges still.
        let good = ((s - limit) / limit.max(0.02)).clamp(0.0, 1.0) * (0.6 + 0.4 * s.min(1.0));
        // Grows linearly away from the pointer's path, so the border hugs it where there is no edge.
        let pull = (d2 / rad2.max(1.0)).sqrt().min(1.0);
        let centre = if f.on_edge(i) { 0.0 } else { 1.0 };
        if let Some(v) = node.get_mut(i) {
            *v = W_CENTRE * centre + W_STRENGTH * (1.0 - good) + W_LENGTH + W_GUIDE * pull;
        }
        if s >= (0.5 * limit).max(floor)
            && let (Some(t), Some(g)) = (tangent.get_mut(i), f.grad.get(i))
        {
            *t = [g[1], -g[0]];
        }
    }
    let mut dist = vec![f32::INFINITY; n];
    let mut from = vec![u8::MAX; n];
    *dist.get_mut(start)? = 0.0;
    let mut heap = BinaryHeap::new();
    // Costs are finite and non-negative, so their bit patterns sort like the values.
    heap.push(Reverse((0.0f32.to_bits(), start)));
    while let Some(Reverse((bits, i))) = heap.pop() {
        let d = f32::from_bits(bits);
        if d > dist.get(i).copied().unwrap_or(f32::INFINITY) {
            continue;
        }
        if i == goal {
            break;
        }
        let (x, y) = ((i % w) as i32, (i / w) as i32);
        let tp = tangent.get(i).copied().unwrap_or_default();
        for (k, &(dx, dy)) in DIRS.iter().enumerate() {
            let (nx, ny) = (x + dx, y + dy);
            if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                continue;
            }
            let j = ny as usize * w + nx as usize;
            let cost = node.get(j).copied().unwrap_or(f32::INFINITY);
            if !cost.is_finite() {
                continue;
            }
            let len = if dx != 0 && dy != 0 { SQRT_2 } else { 1.0 };
            let tq = tangent.get(j).copied().unwrap_or_default();
            let nd = d + cost * len + W_DIRECTION * direction_cost(tp, tq, dx, dy, len);
            if let (Some(dj), Some(fj)) = (dist.get_mut(j), from.get_mut(j))
                && nd < *dj
            {
                *dj = nd;
                *fj = k as u8;
                heap.push(Reverse((nd.to_bits(), j)));
            }
        }
    }
    if !dist.get(goal).is_some_and(|d| d.is_finite()) {
        return None;
    }
    let mut cells = vec![goal];
    let mut cur = goal;
    while cur != start && cells.len() <= n {
        let &(dx, dy) = DIRS.get(usize::from(*from.get(cur)?))?;
        let (x, y) = ((cur % w) as i32 - dx, (cur / w) as i32 - dy);
        if x < 0 || y < 0 {
            return None;
        }
        cur = y as usize * w + x as usize;
        cells.push(cur);
    }
    cells.reverse();
    Some(cells)
}

/// The gradient-direction term of a link from a pixel with edge tangent `tp` to its neighbour at
/// (`dx`, `dy`) with tangent `tq`: 0 running straight along an edge, up to 1 cutting across it or
/// turning sharply (Mortensen & Barrett's f_D).
fn direction_cost(tp: [f32; 2], tq: [f32; 2], dx: i32, dy: i32, len: f32) -> f32 {
    if tp == [0.0; 2] || tq == [0.0; 2] {
        return NEUTRAL_DIRECTION;
    }
    // An edge tangent is an axis, not a directed vector: reversing the strongest channel's
    // gradient must not make an otherwise straight edge expensive to follow.
    let l = [dx as f32 / len, dy as f32 / len];
    let dp = (tp[0] * l[0] + tp[1] * l[1]).abs().clamp(0.0, 1.0);
    let dq = (l[0] * tq[0] + l[1] * tq[1]).abs().clamp(0.0, 1.0);
    2.0 / (3.0 * PI) * (dp.acos() + dq.acos())
}

/// The polyline `g` cut into pieces at most `piece` long; each piece starts where the last ended.
fn split(g: &[[f64; 2]], piece: f64) -> Vec<Vec<[f64; 2]>> {
    let Some(&first) = g.first() else { return Vec::new() };
    let mut out = Vec::new();
    let mut cur = vec![first];
    let mut acc = 0.0;
    for w in g.windows(2) {
        let (mut a, b) = (w[0], w[1]);
        let mut seg = dist(a, b);
        while acc + seg > piece && seg > 0.0 {
            let t = ((piece - acc) / seg).clamp(0.0, 1.0);
            let m = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
            cur.push(m);
            out.push(std::mem::replace(&mut cur, vec![m]));
            a = m;
            seg = dist(a, b);
            acc = 0.0;
        }
        cur.push(b);
        acc += seg;
    }
    out.push(cur);
    out
}

/// Ramer–Douglas–Peucker: drops points within `tol` of the line through their neighbours that
/// stay, keeping both ends.
pub fn simplify(p: &[[f64; 2]], tol: f64) -> Vec<[f64; 2]> {
    let n = p.len();
    if n < 3 {
        return p.to_vec();
    }
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;
    let tol2 = tol * tol;
    let mut stack = vec![(0usize, n - 1)];
    while let Some((a, b)) = stack.pop() {
        if b <= a + 1 {
            continue;
        }
        let (Some(&pa), Some(&pb)) = (p.get(a), p.get(b)) else { continue };
        let mut far = (0.0, a);
        for (k, q) in p.iter().enumerate().take(b).skip(a + 1) {
            let d2 = dist2_segment(*q, pa, pb);
            if d2 > far.0 {
                far = (d2, k);
            }
        }
        if far.0 > tol2 {
            if let Some(k) = keep.get_mut(far.1) {
                *k = true;
            }
            stack.push((a, far.1));
            stack.push((far.1, b));
        }
    }
    p.iter().zip(&keep).filter(|(_, k)| **k).map(|(q, _)| *q).collect()
}

/// Length of a polyline.
pub fn length(p: &[[f64; 2]]) -> f64 {
    p.windows(2).map(|w| dist(w[0], w[1])).sum()
}

fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn dist2_segment(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let (vx, vy) = (b[0] - a[0], b[1] - a[1]);
    let l2 = vx * vx + vy * vy;
    let t = if l2 > 0.0 { (((p[0] - a[0]) * vx + (p[1] - a[1]) * vy) / l2).clamp(0.0, 1.0) } else { 0.0 };
    let (dx, dy) = (p[0] - (a[0] + t * vx), p[1] - (a[1] + t * vy));
    dx * dx + dy * dy
}

#[cfg(test)]
mod tests;
