//! Stylize: Diffuse, Extrude, Tiles, Trace Contour, Wind.

use photocraft_color::ColorMode;
use photocraft_geom::Rect;

mod extrude;
mod stagger;
mod wind;

use crate::fxutil::{MAXC, luma, native, ncol, subtractive, xy};
use crate::image::Image;
use crate::noise::hash01;
use crate::{Ctx, DiffuseMode, ExtrudeType, TileFill, WindMethod};

fn read_px(src: &Image, x: i32, y: i32, buf: &mut [f32]) {
    for (c, v) in buf.iter_mut().enumerate() {
        *v = src.get(x, y, c);
    }
}

/// Darken Only or Lighten Only of Diffuse: every channel of `px`, alpha too,
/// becomes the smaller or larger of its own and `nb`'s value. The colour
/// stored in a fully transparent pixel does not count, and a pixel that turns
/// transparent keeps its own for a transparency lock to bring back.
fn darken_or_lighten(px: &mut [f32], nb: &[f32], alpha: bool, darken: bool) {
    let visible = |p: &[f32]| !alpha || p.last().is_some_and(|a| *a > 0.0);
    match (visible(px), visible(nb)) {
        (true, true) => {
            for (own, other) in px.iter_mut().zip(nb) {
                *own = if darken { own.min(*other) } else { own.max(*other) };
            }
        }
        (true, false) if darken => {
            if let Some(own) = px.last_mut() {
                *own = 0.0;
            }
        }
        (false, true) if !darken => px.copy_from_slice(nb),
        _ => {}
    }
}

/// Offsets of the 8 neighbours.
const RING: [(i32, i32); 8] = [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1)];

/// Diffuse: every pixel takes the value of one of its 8 neighbours, picked at random;
/// Darken/Lighten Only take the smaller/larger value of each channel of the
/// two instead ([`darken_or_lighten`]), or where the reference application was
/// not measured (outside RGB and Grayscale, and where one of the two is partly
/// transparent) the whole neighbour when it is darker/lighter; Anisotropic
/// picks the most similar neighbour, softening noise.
pub(crate) fn diffuse(src: &Image, out: Rect, ctx: &Ctx, mode: DiffuseMode, seed: u32) -> Vec<f32> {
    let n = src.ch;
    let mut res = src.crop(out);
    let mut nb = [0.0f32; MAXC];
    let by_channel = mode != DiffuseMode::Normal && matches!(ctx.mode, ColorMode::Rgb | ColorMode::Grayscale);
    let partly = |p: &[f32]| ctx.alpha && p.last().is_some_and(|a| *a > 0.0 && *a < 1.0);
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = xy(out, i);
        match mode {
            DiffuseMode::Anisotropic => {
                let me = luma(ctx, px);
                let mut best = (f32::MAX, (0, 0));
                // Random start so ties do not bias one direction.
                let start = (hash01(x, y, 3, seed) * 8.0) as usize;
                for k in 0..8 {
                    let (dx, dy) = RING[(start + k) % 8];
                    read_px(src, x + dx, y + dy, &mut nb[..n]);
                    let d = (luma(ctx, &nb[..n]) - me).abs();
                    if d < best.0 {
                        best = (d, (dx, dy));
                    }
                }
                let (dx, dy) = best.1;
                read_px(src, x + dx, y + dy, &mut nb[..n]);
                // Half-way move: anisotropic diffusion softens rather than shuffles.
                for c in 0..n {
                    px[c] = 0.5 * (px[c] + nb[c]);
                }
            }
            _ => {
                let (dx, dy) = RING[(hash01(x, y, 1, seed) * 8.0) as usize % 8];
                read_px(src, x + dx, y + dy, &mut nb[..n]);
                if by_channel && !partly(px) && !partly(&nb[..n]) {
                    darken_or_lighten(px, &nb[..n], ctx.alpha, mode == DiffuseMode::DarkenOnly);
                    continue;
                }
                if ctx.alpha && nb[n - 1] <= 0.0 && px[n - 1] > 0.0 && mode != DiffuseMode::Normal {
                    continue;
                }
                let take = match mode {
                    DiffuseMode::DarkenOnly => luma(ctx, &nb[..n]) < luma(ctx, px),
                    DiffuseMode::LightenOnly => luma(ctx, &nb[..n]) > luma(ctx, px),
                    _ => true,
                };
                if take {
                    px.copy_from_slice(&nb[..n]);
                }
            }
        }
    }
    res
}

/// Extrude parameters.
pub(crate) struct ExtrudeSpec {
    pub kind: ExtrudeType,
    pub size: f32,
    pub depth: f32,
    pub level_based: bool,
    pub solid_front: bool,
    pub mask_incomplete: bool,
    /// Edge against which `mask_incomplete` tests cells (`r` must end strictly before right/bottom):
    /// the selection's bounds inside the image when there is one, else `ctx.bounds` (#29803).
    pub incomplete_bounds: Rect,
    pub seed: u32,
}

/// Brightness factor of a pyramid face whose measured response is `1 + slope * height` (the top face,
/// `limit` above 1) or `1 - slope * height` (a darker face, `limit` below 1). The measured line holds
/// up to a knee; past it the factor eases toward `limit`, with no corner at the knee. Each darker face
/// has a limit of its own, so the faces of a high pyramid stay ordered and apart, after rounding to
/// 8 bits too (except in very dark cells), and no factor reaches zero.
fn pyramid_shade(slope: f32, height: f32, limit: f32) -> f32 {
    let x = slope * height;
    let (sign, knee) = if limit > 1.0 { (1.0, 0.3) } else { (-1.0, 0.4) };
    let span = (limit - 1.0).abs() - knee;
    let change = if x <= knee { x } else { knee + span * (1.0 - (-(x - knee) / span).exp()) };
    1.0 + sign * change
}

/// Share of its measured offset that a pyramid tip moves in a cell `cell` px wide, `longest` being the
/// longer axis of that offset. The measured offset holds up to a knee; past it the tip eases toward a
/// limit inside the cell, still moving further with more depth, so every face keeps room for pixel
/// centres. The limit is one pixel short of the cell's edge (a quarter of the cell in tiny cells).
fn pyramid_tip_scale(longest: f32, cell: f32) -> f32 {
    let limit = (cell / 2.0 - 1.0).max(cell / 4.0);
    let knee = 0.8 * limit;
    if longest <= knee {
        return 1.0;
    }
    let (over, span) = (longest - knee, limit - knee);
    (knee + span * over / (over + span)) / longest
}

/// Face factor of a pyramid cell `r` with tip `(tx, ty)` (#29799). The tip is kept inside `r` by the
/// caller; if it ever leaves, only front-facing triangles can cover `r`, so the result stays clipped
/// to the cell without painting neighbours.
fn pyramid_face_factor(r: Rect, (tx, ty): (f32, f32), (fx, fy): (f32, f32), height: f32) -> f32 {
    let (x0, y0, x1, y1) = (r.x0 as f32, r.y0 as f32, r.x1 as f32, r.y1 as f32);
    let tl = (x0 - tx, y0 - ty);
    let tr = (x1 - tx, y0 - ty);
    let br = (x1 - tx, y1 - ty);
    let bl = (x0 - tx, y1 - ty);
    let p = (fx - tx, fy - ty);
    let cross = |a: (f32, f32), b: (f32, f32)| a.0 * b.1 - a.1 * b.0;
    let faces = [
        (tl, tr, pyramid_shade(0.0108, height, 1.6)),
        (bl, tl, pyramid_shade(0.0086, height, 0.3)),
        (tr, br, pyramid_shade(0.0134, height, 0.2)),
        (br, bl, pyramid_shade(0.0169, height, 0.1)),
    ];
    let mut best = (f32::NEG_INFINITY, 1.0);
    for (a, b, factor) in faces {
        if cross(a, b) > 0.0 {
            let margin = cross(a, p).min(cross(p, b));
            if margin >= 0.0 {
                return factor;
            }
            if margin > best.0 {
                best = (margin, factor);
            }
        }
    }
    best.1
}

impl ExtrudeSpec {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        kind: ExtrudeType,
        size: f32,
        depth: f32,
        level_based: bool,
        solid_front: bool,
        mask_incomplete: bool,
        incomplete_bounds: Rect,
        seed: u32,
    ) -> Self {
        Self { kind, size, depth, level_based, solid_front, mask_incomplete, incomplete_bounds, seed }
    }

    /// Whether cell `r` is cut off by or ends on the right/bottom edge of `incomplete_bounds` (#29803).
    pub(super) fn incomplete(&self, r: &Rect) -> bool {
        let e = self.incomplete_bounds;
        r.x0 < e.x0 || r.y0 < e.y0 || r.x1 >= e.x1 || r.y1 >= e.y1
    }
}

/// Max shift of an extruded block's front face per pixel from the image centre (`depth / 160`).
pub(crate) fn extrude_reach(depth: f32) -> f32 {
    if depth.is_finite() { depth.clamp(0.0, 255.0) / 160.0 } else { 0.0 }
}

/// Inclusive range of grid cell indices along one axis that can sweep over any pixel centre in
/// `[p0, p1]`, given the bounds `centre`, grid `origin`, cell size `cs`, and max scale `reach`.
pub(super) fn extrude_cell_span(p0: f32, p1: f32, centre: f32, origin: i32, cs: i32, reach: f32) -> (i32, i32) {
    let (p0, p1, c, o, cs_f, inv) = (f64::from(p0), f64::from(p1), f64::from(centre), f64::from(origin), f64::from(cs), 1.0 / (1.0 + f64::from(reach)));
    let rx_lo = (p0 - cs_f).min(c + (p0 - c - cs_f) * inv);
    let rx_hi = p1.max(c + (p1 - c) * inv);
    let lo = (((rx_lo - o) / cs_f).floor() as i32).saturating_sub(1);
    let hi = (((rx_hi - o) / cs_f).ceil() as i32).saturating_add(1);
    (lo, hi)
}

/// How high a cell with this average colour rises with Level-based heights, 0 to 1: in RGB the plain
/// average of the three channels, not their luminance. The other modes were not measured and keep theirs.
fn level_height(ctx: &Ctx, col: &[f32]) -> f32 {
    let level = match (ctx.mode, col) {
        (ColorMode::Rgb, [r, g, b, ..]) => (r + g + b) / 3.0,
        _ => luma(ctx, col),
    };
    level.clamp(0.0, 1.0)
}

/// Top-left corner of the first cell of Extrude's grid. The grid is centred in `b`: its first line
/// is at half of what whole cells leave over, rounded down, and the first cell is the cut-off one
/// before that line, if there is one.
fn extrude_grid_origin(b: Rect, cs: i32) -> (i32, i32) {
    let start = |lo: i32, len: u32| match (len % cs as u32 / 2) as i32 {
        0 => lo,
        first_line => lo + first_line - cs,
    };
    (start(b.x0, b.width()), start(b.y0, b.height()))
}

/// Extrude: the bounds are cut into square cells. Blocks are pushed toward
/// the viewer (front faces shift away from the bounds' centre by their
/// height, with shaded sides); Pyramids raise four shaded triangular faces.
/// Heights are random or follow the cell's brightness.
pub(crate) fn extrude(src: &Image, out: Rect, ctx: &Ctx, spec: &ExtrudeSpec) -> Vec<f32> {
    extrude::blocks(src, out, ctx, spec).unwrap_or_else(|| extrude_direct(src, out, ctx, spec))
}

fn extrude_direct(src: &Image, out: Rect, ctx: &Ctx, spec: &ExtrudeSpec) -> Vec<f32> {
    let n = src.ch;
    let cs = spec.size.clamp(2.0, 255.0).round() as i32;
    let b = ctx.bounds;
    let (bcx, bcy) = ((b.x0 + b.x1) as f32 / 2.0, (b.y0 + b.y1) as f32 / 2.0);
    let reach = extrude_reach(spec.depth);
    let mut res = src.crop(out);
    let (x0, y0) = extrude_grid_origin(b, cs);
    let cell_rect = |gx: i32, gy: i32| Rect::new(x0 + gx * cs, y0 + gy * cs, x0 + (gx + 1) * cs, y0 + (gy + 1) * cs);
    // Average colour and height of a cell (cached per row, or for the whole call from 16 px cells up).
    let cell_info = |gx: i32, gy: i32| -> ([f32; MAXC], f32) {
        let r = cell_rect(gx, gy).intersect(&b);
        // Sparse sampling keeps big cells cheap; the average only colours faces.
        let acc = extrude::cell_average(src, ctx, r, cs);
        let h = if spec.level_based { level_height(ctx, &acc[..n]) } else { hash01(gx, gy, 21, spec.seed) };
        (acc, h)
    };
    let shade = |px: &mut [f32], col: &[f32], k: f32| {
        let cc = ncol(ctx, n);
        let sub = subtractive(ctx);
        for c in 0..cc {
            px[c] = if sub { 1.0 - (1.0 - col[c]) * k } else { col[c] * k }.clamp(0.0, 1.0);
        }
    };
    // From 16 px up the average samples sparsely and may rescan the whole cell (see `cell_average`), which is too
    // costly to repeat on every pixel row: those cells are kept for the whole call. Smaller cells are cheap and
    // only kept for the current row.
    let keep_all = cs >= 16;
    let mut cache: std::collections::HashMap<(i32, i32), ([f32; MAXC], f32)> = std::collections::HashMap::new();
    let w = out.width() as usize;
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = (out.x0 + (i % w) as i32, out.y0 + (i / w) as i32);
        // Before the bounds check: a row may start outside the bounds.
        if i % w == 0 && !keep_all {
            cache.clear();
        }
        if !b.contains(x, y) {
            continue;
        }
        let mut info = |gx: i32, gy: i32| -> ([f32; MAXC], f32) { *cache.entry((gx, gy)).or_insert_with(|| cell_info(gx, gy)) };
        let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
        let (gx, gy) = ((x - x0).div_euclid(cs), (y - y0).div_euclid(cs));
        match spec.kind {
            ExtrudeType::Pyramids => {
                let r = cell_rect(gx, gy);
                if spec.mask_incomplete && spec.incomplete(&r) {
                    continue;
                }
                let (col, h) = info(gx, gy);
                if extrude::empty(ctx, &col[..n]) {
                    continue;
                }
                let depth = if spec.depth.is_finite() { spec.depth.clamp(0.0, 255.0) } else { 0.0 };
                let height = h * depth;
                let (mx, my) = (r.x0 as f32 + cs as f32 / 2.0, r.y0 as f32 + cs as f32 / 2.0);
                // The tip leans away from the centre by its height, held inside the cell (direction kept).
                let (dx, dy) = ((mx - bcx) * height / 160.0, (my - bcy) * height / 160.0);
                let k = pyramid_tip_scale(dx.abs().max(dy.abs()), cs as f32);
                let tip = (mx + dx * k, my + dy * k);
                let factor = pyramid_face_factor(r, tip, (fx, fy), height);
                shade(px, &col, factor);
            }
            ExtrudeType::Blocks => {
                if spec.mask_incomplete && spec.incomplete(&cell_rect(gx, gy)) {
                    continue;
                }
                // Candidate blocks: cells whose swept faces can reach this pixel.
                let max_cx = ((i64::from(b.x1) - 1 - i64::from(x0)).div_euclid(i64::from(cs))) as i32;
                let max_cy = ((i64::from(b.y1) - 1 - i64::from(y0)).div_euclid(i64::from(cs))) as i32;
                let (cx0, cx1) = extrude_cell_span(fx, fx, bcx, x0, cs, reach);
                let (cy0, cy1) = extrude_cell_span(fy, fy, bcy, y0, cs, reach);
                let (cx0, cx1) = (cx0.max(0), cx1.min(max_cx));
                let (cy0, cy1) = (cy0.max(0), cy1.min(max_cy));
                let mut best: Option<(f32, i32, i32, u8)> = None; // (height, gx, gy, face: 0 front, 1..4 sides)
                for cy in cy0..=cy1 {
                    for cx in cx0..=cx1 {
                        let r = cell_rect(cx, cy);
                        if r.x1 <= b.x0 || r.y1 <= b.y0 || r.x0 >= b.x1 || r.y0 >= b.y1 {
                            continue;
                        }
                        if spec.mask_incomplete && spec.incomplete(&r) {
                            continue;
                        }
                        let (col, h) = info(cx, cy);
                        if best.is_some_and(|bb| bb.0 >= h) || extrude::empty(ctx, &col[..n]) {
                            continue;
                        }
                        // Front face offset grows with height and distance of the cell's top-left corner from the centre.
                        let half = cs as f32 / 2.0;
                        let (mx, my) = (r.x0 as f32 + half, r.y0 as f32 + half);
                        let off = reach * h;
                        let (ox, oy) = ((r.x0 as f32 - bcx) * off, (r.y0 as f32 - bcy) * off);
                        // Sweep t ∈ [0, 1] from base to front: inside if some t puts the pixel in the square.
                        let interval = |p: f32, m: f32, o: f32| -> Option<(f32, f32)> {
                            // |p − (m + o t)| ≤ half
                            if o.abs() < 1e-6 {
                                return ((p - m).abs() <= half).then_some((0.0, 1.0));
                            }
                            let (a, bb) = ((p - m - half) / o, (p - m + half) / o);
                            let (lo, hi) = (a.min(bb).max(0.0), a.max(bb).min(1.0));
                            (lo <= hi).then_some((lo, hi))
                        };
                        let (Some(ix), Some(iy)) = (interval(fx, mx, ox), interval(fy, my, oy)) else { continue };
                        let (lo, hi) = (ix.0.max(iy.0), ix.1.min(iy.1));
                        if lo > hi {
                            continue;
                        }
                        let face = if hi >= 1.0 {
                            0
                        } else if ix.1 < iy.1 {
                            // Left the square through an x side first.
                            if ox > 0.0 { 1 } else { 2 }
                        } else if oy > 0.0 {
                            3
                        } else {
                            4
                        };
                        best = Some((h, cx, cy, face));
                    }
                }
                let Some((h, cx, cy, face)) = best else { continue };
                let r = cell_rect(cx, cy);
                let off = reach * h;
                let (ox, oy) = ((r.x0 as f32 - bcx) * off, (r.y0 as f32 - bcy) * off);
                let col = info(cx, cy).0;
                if face == 0 {
                    if spec.solid_front {
                        shade(px, &col, 1.0);
                    } else {
                        // Image texture shifted with the face.
                        let (sx, sy) = ((fx - ox).floor() as i32, (fy - oy).floor() as i32);
                        let (sx, sy) = (sx.clamp(r.x0, r.x1 - 1), sy.clamp(r.y0, r.y1 - 1));
                        extrude::front(src, ctx, (sx, sy), &col, px);
                    }
                } else {
                    shade(px, &col, extrude::face_shade(face));
                }
            }
        }
    }
    res
}

/// How far a tile reaches into its cell, which starts `at` px along a side of `len` px: two pixels less than the cell, and
/// one pixel less than what is left of a cell that the end of the side cuts off, if that is 5 px or more.
fn tile_length(at: i32, cell: i32, len: i32) -> i32 {
    match len - at {
        left if left >= cell => cell - 2,
        left if left >= 5 => left - 1,
        _ => 0,
    }
}

/// Tiles: the bounds are cut into square cells, the shorter side over `count` rounded down. Each full cell's picture without its
/// last two columns and rows is a tile (for a cell that the right or bottom edge cuts off, see `tile_length`: one pixel less
/// than what is left if that is 5 px or more, else no tile). A tile moves by a random number of whole pixels to the right and down, up to
/// `max_offset` % of the cell. Later tiles, row by row, cover earlier ones, and the chosen fill takes the rest. With cells of
/// 5 px or less there is only the first tile (#32164, #32165, #32166).
/// Every pixel keeps its own alpha, and the background colour shows where a moved tile brings transparent pixels along (#32168).
#[allow(clippy::too_many_arguments)]
pub(crate) fn tiles(src: &Image, out: Rect, ctx: &Ctx, count: u32, max_offset: f32, fill: TileFill, colours: ([f32; 4], [f32; 4]), seed: u32) -> Vec<f32> {
    let n = src.ch;
    let b = ctx.bounds;
    let (width, height) = (b.width() as i32, b.height() as i32);
    let cell = width.min(height) / count.clamp(1, 99) as i32;
    let limit = (f64::from(cell) * f64::from(max_offset.clamp(0.0, 99.0)) / 100.0).floor();
    let shift = |cx: i32, cy: i32, axis: u32| (f64::from(hash01(cx, cy, axis, seed)) * (limit + 1.0)).floor().min(limit) as i32;
    // Where the tile of the cell (cx, cy) takes the pixel at (x, y) from, if it covers it. Counted from the bounds' corner.
    let covers = |cx: i32, cy: i32, x: i32, y: i32| {
        if cx < 0 || cy < 0 || (cell <= 5 && (cx, cy) != (0, 0)) {
            return None;
        }
        let from = (x - shift(cx, cy, 31), y - shift(cx, cy, 32));
        let (u, v) = (from.0 - cx * cell, from.1 - cy * cell);
        let inside = u >= 0 && v >= 0 && u < tile_length(cx * cell, cell, width) && v < tile_length(cy * cell, cell, height);
        inside.then_some(from)
    };
    // The last tile drawn over a pixel. None moves as far as a whole cell, nor left or up.
    let topmost = |x: i32, y: i32| {
        let (gx, gy) = (x.checked_div(cell)?, y.checked_div(cell)?);
        [(gx, gy), (gx - 1, gy), (gx, gy - 1), (gx - 1, gy - 1)].into_iter().find_map(|(cx, cy)| covers(cx, cy, x, y))
    };
    let fg = native(ctx, colours.0);
    let bg = native(ctx, colours.1);
    let cc = ncol(ctx, n);
    let mut res = src.crop(out);
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = xy(out, i);
        if !b.contains(x, y) || (ctx.alpha && px[cc] <= 0.0) {
            continue;
        }
        let px = &mut px[..cc];
        match topmost(x - b.x0, y - b.y0).map(|(x, y)| (b.x0 + x, b.y0 + y)) {
            Some(from) if from == (x, y) => {}
            Some(from) => {
                let alpha = if ctx.alpha { src.get(from.0, from.1, cc) } else { 1.0 };
                for (c, v) in px.iter_mut().enumerate() {
                    let tile = src.get(from.0, from.1, c);
                    *v = if alpha >= 1.0 { tile } else { bg[c] + (tile - bg[c]) * alpha };
                }
            }
            None => match fill {
                TileFill::Background => px.copy_from_slice(&bg[..cc]),
                TileFill::Foreground => px.copy_from_slice(&fg[..cc]),
                TileFill::Inverse => px.iter_mut().for_each(|v| *v = 1.0 - *v),
                TileFill::Unaltered => {}
            },
        }
    }
    res
}

/// How far a value may miss a level by rounding. 16-bit files made on a scale of 0 to 32768 hold half of the 256 levels
/// one step of 1/65535 off, so this is just over one step. It also covers 1 minus the ink of a CMYK pixel.
/// Samples of 32 bits are compared exactly (see `level_rounding`).
const LEVEL_ROUNDING: f32 = 2e-5;

/// What 1 minus the ink of a 32-bit CMYK pixel can be off by, far below a step of any 16-bit file.
const FLOAT_ROUNDING: f32 = 1e-6;

/// The allowance for a value that misses the level by rounding: none for floating-point samples, which hold their
/// value exactly, so that the line stays where an exact comparison puts it; only the ink of a CMYK pixel is turned
/// into light by a subtraction that is not exact.
fn level_rounding(sample: photocraft_color::SampleType, subtractive: bool) -> f32 {
    match sample {
        photocraft_color::SampleType::F32 if subtractive => FLOAT_ROUNDING,
        photocraft_color::SampleType::F32 => 0.0,
        _ => LEVEL_ROUNDING,
    }
}

/// Trace Contour: per channel, outlines where values cross `level` (0–255)
/// with a 1 px line (dark in additive models) on a white canvas.
/// Lower draws it on the pixels at or above the level that touch a lower one, Upper on
/// those at or below it that touch a higher one (#32261). In an 8-bit image Upper also
/// draws it on pure white next to anything darker, at every level (#32262).
/// In Lab it traces the lightness only (#32264). A transparent neighbour does not count (#32266).
pub(crate) fn trace_contour(src: &Image, out: Rect, ctx: &Ctx, level: f32, upper: bool, sample: photocraft_color::SampleType) -> Vec<f32> {
    let eight_bit = sample == photocraft_color::SampleType::U8;
    let n = src.ch;
    let cc = ncol(ctx, n);
    let traced = if ctx.mode == photocraft_color::ColorMode::Lab { 1 } else { cc };
    let sub = subtractive(ctx);
    let rounding = level_rounding(sample, sub);
    let bounds = ctx.bounds.intersect(&src.rect);
    let area = if bounds.is_empty() { src.rect } else { bounds };
    let t = level.clamp(0.0, 255.0) / 255.0;
    let read = |(x, y): (i32, i32), c: usize| src.get_edge(x, y, c, crate::image::Edge::Repeat, area);
    let value = |at: (i32, i32), c: usize| if sub { 1.0 - read(at, c) } else { read(at, c) };
    let mut res = src.crop(out);
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = xy(out, i);
        let near = [(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)].map(|at| (!ctx.alpha || read(at, cc) > 0.0).then_some(at));
        for (c, v) in px.iter_mut().enumerate().take(traced) {
            let own = value((x, y), c);
            // Whether this pixel, at `limit` or above it, touches one below it.
            let touches_lower = |limit: f32| own >= limit && near.iter().flatten().any(|at| value(*at, c) < limit);
            let line = if upper {
                let limit = t + rounding;
                let touches_higher = own <= limit && near.iter().flatten().any(|at| value(*at, c) > limit);
                touches_higher || (eight_bit && touches_lower(1.0 - rounding))
            } else {
                touches_lower(t - rounding)
            };
            let paper = if line { 0.0 } else { 1.0 };
            *v = if sub { 1.0 - paper } else { paper };
        }
    }
    res
}

/// Longest streak in pixels. Stagger uses the full bounds instead.
pub(crate) fn wind_reach(method: WindMethod) -> f32 {
    match method {
        WindMethod::Wind => 41.0,
        WindMethod::Blast => 50.0,
        WindMethod::Stagger => 0.0,
    }
}

/// Wind: bright areas streak downwind into darker ones (Blast: longer and denser);
/// Stagger turns each row up to the end of a dark run by part of that run ([`stagger`]).
pub(crate) fn wind(src: &Image, out: Rect, ctx: &Ctx, method: WindMethod, from_right: bool, seed: u32) -> Vec<f32> {
    wind::streaks(src, out, ctx, method, from_right, seed).unwrap_or_else(|| wind_direct(src, out, ctx, method, from_right, seed))
}

fn wind_direct(src: &Image, out: Rect, ctx: &Ctx, method: WindMethod, from_right: bool, seed: u32) -> Vec<f32> {
    if method == WindMethod::Stagger {
        return stagger::rows(src, out, ctx, from_right, seed);
    }
    let n = src.ch;
    let lmax = wind_reach(method) as i32;
    // Streaks move downwind: from the left they extend to the right (+x).
    let d = if from_right { -1 } else { 1 };
    let mut res = src.crop(out);
    let mut tmp = [0.0f32; MAXC];
    let mut tmp2 = [0.0f32; MAXC];
    let lum = |x: i32, y: i32, buf: &mut [f32; MAXC]| {
        read_px(src, x, y, &mut buf[..n]);
        luma(ctx, &buf[..n])
    };
    let w = out.width() as usize;
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = (out.x0 + (i % w) as i32, out.y0 + (i / w) as i32);
        // How much the best streak brightens this pixel, its weight, and its source.
        let mut best = (0.0f32, 0.0f32, x);
        let target = lum(x, y, &mut tmp);
        for k in 1..=lmax {
            // No half-open image contains i32::MAX. Farther sources are out of range too.
            let Some(s) = x.checked_sub(d * k).filter(|&s| s != i32::MAX) else { break };
            let bright = lum(s, y, &mut tmp);
            let next_luma = lum(s + d, y, &mut tmp2);
            let edge = wind::edge_strength(ctx.mode, method, bright, next_luma);
            if edge <= 0.0 {
                continue;
            }
            let Some(len) = wind::streak_len(method, s, y, bright - next_luma, lmax, seed) else {
                continue;
            };
            if (k as f32) > len {
                continue;
            }
            let wgt = wind::streak_weight(method, s, y, k, len, edge, seed);
            let gain = wgt * (bright - target);
            if gain > best.0 {
                best = (gain, wgt, s);
            }
        }
        if best.0 > 0.0 {
            read_px(src, best.2, y, &mut tmp[..n]);
            wind::carry(px, &tmp[..n], best.1);
        }
    }
    res
}

#[cfg(test)]
#[path = "diffuse_neighbour_tests.rs"]
mod diffuse_neighbour_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "diffuse_darken_lighten_tests.rs"]
mod diffuse_darken_lighten_tests;
