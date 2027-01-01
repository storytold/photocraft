use super::blur::tent;
use super::distance::{INSIDE_EPS, bevel_dists, par_fill, par_units};
use super::paint::{apply_lut, bevel_contour_lut, contour_lut, lut_at, offset, satin_lut};
use super::{Bevel, BevelStyle, BevelTechnique, GlobalLight, Map, Pattern, Placement, PreparedPatterns, Rect};

/// Where a bevel's maps paint: inside the shape (with the layer), outside it (onto the
/// backdrop), or both (emboss styles: maps 0–1 inside, 2–3 outside).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BevelPaint {
    Inner,
    Outer,
    Both,
}

/// Height below which an outer bevel pixel counts as off the bevel (beyond the blur's reach):
/// above float noise of the running-sum blur (~3e-7), far below anything that shades.
pub const BEVEL_H_EPS: f32 = 1e-5;

/// Whether a bevel lit at `altitude` degrees is lit from the horizon: the altitude is within the
/// range where `sin(altitude)` is at most the 1e-3 floor the shadow division clamps to, on the
/// 0 side only (a negative altitude, or one near 180, keeps its shading). Shared by the CPU maps
/// and the GPU programs.
pub fn horizon_lit(altitude: f32) -> bool {
    (0.0..=1e-3_f32.asin().to_degrees()).contains(&altitude)
}

/// The only size at which an outer Smooth bevel was measured to shade `size` pixels outside the
/// shape (#25694), one more than its tent blur raises.
const OUTER_SMOOTH_REACH_SIZE: f32 = 7.0;

/// Bevel geometry shared by the CPU maps and the GPU programs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BevelGeom {
    pub paint: BevelPaint,
    /// Box width of the smooth height blur (size; half the size, rounded up, for emboss styles).
    pub width: f32,
    /// Height-map gradient scale: depth × width (smooth) or depth × size (chisel), signed by
    /// direction.
    pub depth: f32,
    /// Pillow emboss: the outside slopes face the other way.
    pub pillow: bool,
    /// Chisel Soft: extra tent width over the chiselled height map.
    pub chisel_soft: f32,
    /// A pixel takes the shading one step past the last raised height (a raised 4-neighbour: it
    /// still slopes). Emboss styles and outer Chisel bevels; an outer Smooth bevel only in the
    /// measured configuration (Size 7, no Soften, Contour or Texture), and then only away from
    /// anti-aliased and curved edges (see `reach_hard_radius`).
    pub reach_past: bool,
    /// When above 0, `reach_past` holds only for a pixel with no irregular shape pixel within this
    /// many pixels (a square window): a partially covered one (an anti-aliased edge) or a bend
    /// of a hard edge (a curved or diagonal edge; see `is_irregular`). The outer Smooth band
    /// reaches past straight hard edges only, any other edge keeps the band the blur raises.
    /// 0: no such condition.
    pub reach_hard_radius: i32,
}

pub fn bevel_geom(b: &Bevel) -> BevelGeom {
    let size = b.size.max(1.0);
    let emboss = matches!(b.style, BevelStyle::Emboss | BevelStyle::PillowEmboss);
    let paint = match b.style {
        BevelStyle::OuterBevel => BevelPaint::Outer,
        BevelStyle::Emboss | BevelStyle::PillowEmboss => BevelPaint::Both,
        BevelStyle::InnerBevel | BevelStyle::StrokeEmboss => BevelPaint::Inner,
    };
    // Emboss styles straddle the edge with half the size, rounded up to whole pixels: a 41 px
    // emboss blurs over 21 (psd-tools layer_effects: 20.5 left narrow letter parts up to
    // 5.7/255 dark, 21 is within 2.2).
    let width = if emboss { (size / 2.0).ceil() } else { size };
    let smooth = b.technique == BevelTechnique::Smooth;
    let sign = if b.up { 1.0 } else { -1.0 };
    let tent_radius = super::blur::tent_kernel(width).0;
    let reach_past = match paint {
        BevelPaint::Both => true,
        BevelPaint::Inner => false,
        // #25694 measured Size 7, Soften 0, with no Contour or Texture (both reshape the height
        // map), where the tent blur raises 6 pixels, one short of the size. Other sizes, Soften
        // and those elements are not measured and keep the blur's band.
        BevelPaint::Outer if smooth => size == OUTER_SMOOTH_REACH_SIZE && b.soften < 1.0 && b.contour.is_none() && b.texture.is_none(),
        BevelPaint::Outer => true,
    };
    // Only straight hard edges are measured for an outer Smooth bevel: an irregular pixel (a
    // partially covered one, an anti-aliased edge, or a bend of a curved or diagonal edge) within
    // the blur's reach of the pixel, plus the neighbour it reads, keeps the earlier band. The blur
    // radius and that neighbour: `tent_radius + 1`.
    let reach_hard_radius = if reach_past && paint == BevelPaint::Outer && smooth { tent_radius + 1 } else { 0 };
    BevelGeom {
        paint,
        width,
        // A bevel rises `depth × width / 2` px: Smooth with a slope falling from `depth` at the
        // edge (the tent), a chisel with the constant slope of its ramp (see `bevel_chisel_h`).
        depth: b.depth * if smooth { width } else { size / 2.0 } * sign,
        pillow: b.style == BevelStyle::PillowEmboss,
        chisel_soft: if b.technique == BevelTechnique::ChiselSoft { (size / 4.0).max(1.0) } else { 0.0 },
        reach_past,
        reach_hard_radius,
    }
}

/// Whether a pixel of `shape` is partially covered (an anti-aliased edge, or translucent).
fn is_partial(v: f32) -> bool {
    v > INSIDE_EPS && v < 1.0 - INSIDE_EPS
}

/// Whether the edge of `shape` is not a straight axis-aligned one at pixel `(x, y)`: the pixel is
/// partially covered, or the 2x2 block at `(x, y)` (its right and lower neighbours too; off the
/// map reads 0, as `Map::get` does) has no partially covered pixel and bends: three of its pixels covered (a concave corner) or two
/// diagonal ones. A straight edge only splits a block into two rows or two columns, and a
/// rectangle's corner covers one pixel of a block; a curve or a diagonal edge, without
/// anti-aliasing, steps in and out and shows both a convex and a concave corner. `fs_mpartial`
/// makes the same test.
fn is_irregular(shape: &Map, x: usize, y: usize) -> bool {
    let (xi, yi) = (x as i64, y as i64);
    if is_partial(shape.v[y * shape.w + x]) {
        return true;
    }
    // A block with a partially covered pixel is no hard-edge bend (that pixel marks itself).
    let at = |dx: i64, dy: i64| shape.get(xi + dx, yi + dy);
    if [(1, 0), (0, 1), (1, 1)].iter().any(|&(dx, dy)| is_partial(at(dx, dy))) {
        return false;
    }
    let on = |dx: i64, dy: i64| at(dx, dy) > 0.5;
    let (a, b, c, d) = (on(0, 0), on(1, 0), on(0, 1), on(1, 1));
    let covered = u8::from(a) + u8::from(b) + u8::from(c) + u8::from(d);
    covered == 3 || (covered == 2 && a == d)
}

/// For every pixel, whether an irregular pixel of `shape` (see [`is_irregular`]: an anti-aliased
/// edge, or a curved or diagonal one) lies within `r` pixels of it (a square window; pixels off
/// the map are not irregular).
/// `fs_mpartial` computes the same window in two passes.
fn partial_within(shape: &Map, r: i32) -> Vec<bool> {
    let (w, h) = (shape.w, shape.h);
    let r = r.max(0) as usize;
    // Along each row: a prefix count of irregular pixels, then the count in `x - r..=x + r`.
    let mut rows = vec![0u32; w * h];
    let mut prefix = vec![0u32; w + 1];
    for y in 0..h {
        for x in 0..w {
            prefix[x + 1] = prefix[x] + u32::from(is_irregular(shape, x, y));
        }
        for x in 0..w {
            rows[y * w + x] = prefix[(x + r + 1).min(w)] - prefix[x.saturating_sub(r)];
        }
    }
    // Down each column: the same window over the rows' counts, slid one row at a time.
    let mut out = vec![false; w * h];
    let mut count = vec![0u32; w];
    for y in 0..h.min(r + 1) {
        for x in 0..w {
            count[x] += rows[y * w + x];
        }
    }
    for y in 0..h {
        for x in 0..w {
            out[y * w + x] = count[x] > 0;
        }
        if y + r + 1 < h {
            for x in 0..w {
                count[x] += rows[(y + r + 1) * w + x];
            }
        }
        if y >= r {
            for x in 0..w {
                count[x] -= rows[(y - r) * w + x];
            }
        }
    }
    out
}

/// Bevel height map in `0..=1`. Smooth: the shape blurred by two box passes of the bevel
/// width. Chisel: linear ramps of the distance to the edge (size wide; emboss styles straddle the
/// edge), slightly blurred for Chisel Soft. The distance puts the edge by the anti-aliased
/// coverage of its pixels ([`bevel_dist_inside`]), so a facet is planar at any angle. Soften blurs
/// the result.
fn bevel_height(shape: &Map, b: &Bevel, g: &BevelGeom, tex: &TextureCtx, patterns: &PreparedPatterns<'_>) -> (Map, bool) {
    let size = b.size.max(1.0);
    let mut h = if b.technique == BevelTechnique::Smooth {
        let mut h = shape.clone();
        tent(&mut h, g.width);
        h
    } else {
        let [din, dout] = bevel_dists(shape, size);
        let soft = g.chisel_soft > 0.0;
        let w = shape.w;
        let v = par_fill(w, shape.h, 0.0, |y, row| {
            for (x, o) in row.iter_mut().enumerate() {
                let i = y * w + x;
                *o = bevel_chisel_h(g.paint, size, din[i], dout[i], soft);
            }
        });
        let mut h = Map { w, h: shape.h, v };
        // Inner and outer Chisel Soft are not blurred in Photoshop (their facets equal Chisel
        // Hard's across a straight edge); emboss styles keep the blur until measured.
        if soft && g.paint == BevelPaint::Both {
            tent(&mut h, g.chisel_soft);
        }
        h
    };
    // Contour element: the height profile through the contour.
    h = apply_lut(h, bevel_contour_lut(b));
    // Texture element: the pattern's luminance as extra height. `bevel_texture_gain` gives the
    // scale and the sign: a step at 100 % depth slopes like the bevel at its depth and raises the
    // light areas, except on a measured Inner Smooth bevel, where the gain is -1 (light areas
    // lowered, a step sloping `depth x width`).
    let mut textured = false;
    if let Some(t) = &b.texture
        && let Some(tile) = patterns.get(&t.id, &t.name)
    {
        textured = true;
        let place = bevel_texture_placement(b, g, tex.anchor, t);
        let k = t.depth * bevel_texture_gain(b, g);
        let (x0, y0) = (tex.rect.x0, tex.rect.y0);
        let w = h.w;
        par_units(
            h.v.len(),
            &mut h.v,
            w,
            &mut [] as &mut [()],
            0,
            || (),
            |_, y, row, _| {
                for (x, o) in row.iter_mut().enumerate() {
                    let p = tile.sample_area(&place, f64::from(x0 + x as i32) + 0.5, f64::from(y0 + y as i32) + 0.5);
                    let l = (0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]) * p[3];
                    *o += k * if t.invert { 1.0 - l } else { l };
                }
            },
        );
    }
    if b.soften >= 1.0 {
        tent(&mut h, b.soften);
    }
    (h, textured)
}

/// The factor of the Texture element's depth: the texture adds `depth × gain` × luminance to the
/// height, which the shading scales by `g.depth`.
///
/// #14841: Photoshop 27.11 shades an Inner Smooth bevel's texture at the bevel's own slope scale
/// and with the light areas lowered (Depth +100 %, Size 7: the light side of a pattern edge goes to
/// the full Multiply shadow where the dark side faces the light, and gets a 10 % highlight on the
/// opposite edge; Depth +1000 % tips that highlight into a slight shadow). So a full-contrast step
/// slopes `depth × width` there, downwards: gain -1. Other styles and techniques, Contour and
/// Soften with a texture (which #14841 leaves at today's behaviour), and Stroke Emboss, are not
/// measured and keep the older scale (a step sloping like the bevel at its depth, light areas
/// raised). The GPU builder calls this too.
pub fn bevel_texture_gain(b: &Bevel, g: &BevelGeom) -> f32 {
    if bevel_texture_measured(b, g) {
        -1.0
    } else if b.depth.abs() > 1e-6 {
        1.0 / (g.depth / b.depth).abs().max(1e-3)
    } else {
        1.0 / g.width.max(1.0)
    }
}

/// Whether `b` is the configuration #14841 measured a texture on: an Inner Bevel, Smooth, with no
/// Contour and no Soften. Only there the texture takes the gain, placement and gradient filter
/// the measurements gave ([`bevel_texture_gain`], [`bevel_texture_placement`],
/// the gradient filter of [`bevel_maps`]); every other case keeps its older behaviour.
pub fn bevel_texture_measured(b: &Bevel, g: &BevelGeom) -> bool {
    b.style == BevelStyle::InnerBevel && g.paint == BevelPaint::Inner && b.technique == BevelTechnique::Smooth && b.contour.is_none() && b.soften < 1.0
}

/// Where the Texture element samples its pattern. Measured bevels ([`bevel_texture_measured`])
/// at a scale above 100 % read the tile at each pixel's integer index rather than its centre
/// (texel `i` lands on document offset `i × scale`), as Pattern Overlay does
/// ([`Placement::overlay`], #14961): an edge inside the tile then spans three height steps
/// (0, ½, 1) instead of the four a centre-sampled one has (0, ¼, ¾, 1), which gives the 3 px
/// highlight profile #14841 records for Scale 200. Linked and unlinked textures alike: the shift
/// is the same, only the base of the origin differs. Only the origin moves, so the GPU builder
/// reads it through [`Placement::parts`] unchanged. Other bevels keep the pixel-centre sampling.
pub fn bevel_texture_placement(b: &Bevel, g: &BevelGeom, anchor: (f64, f64), t: &photocraft_doc::BevelTexture) -> Placement {
    let place = Placement::anchored(anchor, t.link, t.phase, t.scale, 0.0);
    if bevel_texture_measured(b, g) { place.at_texel_index() } else { place }
}

/// Where a bevel texture tiles: the maps' rectangle, the document's patterns and the linked
/// origin (the effects reference point, else the layer's top-left).
pub struct TextureCtx<'a> {
    pub rect: Rect,
    pub patterns: &'a [Pattern],
    pub anchor: (f64, f64),
}

/// Chiselled height from the inside / outside distances (keep in sync with `fs_mbevelh`).
///
/// Photoshop 27.11, measured across straight edges (sizes 10 and 20, depth 100 and 300): a chisel
/// facet has the constant slope `depth × size / (2 (size + 1))`, i.e. one height step of
/// `1 / (size + 1)` per pixel at the `depth × size / 2` scale of [`bevel_geom`]. Inner Hard's ramp
/// runs from half a pixel beyond the edge to `size + ½` (the facet is flat right up to the edge
/// pixel); Inner Soft starts a pixel further out, so its edge pixel is steeper; Outer Hard ends a
/// pixel further out. All within 1 level of Photoshop on those profiles.
pub fn bevel_chisel_h(paint: BevelPaint, size: f32, din: f32, dout: f32, soft: bool) -> f32 {
    let ramp = size + 1.0;
    match paint {
        BevelPaint::Outer if !soft => {
            let top = (size + 2.0) / ramp;
            if dout > 0.0 { ((size + 1.5 - dout) / ramp).clamp(0.0, top) } else { top }
        }
        // Outer Soft: Outer Hard's ramp a pixel shorter, with a steeper edge pixel.
        BevelPaint::Outer => {
            if dout > 0.0 {
                1.0 - ((dout + 0.5) / ramp).clamp(0.0, 1.0)
            } else {
                (size + 2.0) / ramp
            }
        }
        BevelPaint::Both => {
            let half = size / 2.0 + 0.5;
            if din > 0.0 { 0.5 + 0.5 * (din / half).clamp(0.0, 1.0) } else { 0.5 - 0.5 * (dout / half).clamp(0.0, 1.0) }
        }
        BevelPaint::Inner if soft => {
            if din > 0.0 {
                ((din + 1.5) / ramp).clamp(0.0, (size + 2.0) / ramp)
            } else {
                0.0
            }
        }
        BevelPaint::Inner => {
            if din > 0.0 {
                ((din + 0.5) / ramp).clamp(0.0, 1.0)
            } else {
                0.0
            }
        }
    }
}

/// Bevel highlight and shadow maps: `[hi, sh]` (inner or outer) or `[hi, sh, hi_out, sh_out]`
/// (emboss styles).
pub(super) fn bevel_maps(shape: &Map, b: &Bevel, light: &GlobalLight, tex: &TextureCtx, patterns: &PreparedPatterns<'_>) -> (Vec<Map>, BevelPaint) {
    bevel_maps_for(shape, b, light, tex, patterns, false)
}

/// [`bevel_maps`]; `stroke_band` is set for the Outer Bevel that Stroke Emboss builds over an
/// outside stroke, whose Smooth band keeps its earlier reach (no pixel past the blur) until
/// measured.
pub(super) fn bevel_maps_for(
    shape: &Map,
    b: &Bevel,
    light: &GlobalLight,
    tex: &TextureCtx,
    patterns: &PreparedPatterns<'_>,
    stroke_band: bool,
) -> (Vec<Map>, BevelPaint) {
    let g = bevel_geom(b);
    let (hmap, textured) = bevel_height(shape, b, &g, tex, patterns);
    // #14841: a measured textured bevel (see `bevel_texture_measured`) takes the slope of each
    // pixel from the height averaged over the three pixels across the difference, not over the
    // pixel's own row or column only: where a horizontal and a vertical pattern edge meet the
    // slope is a third of what a single edge gives, as the reference shows at those corner
    // pixels. Along a straight edge the two agree. The GPU reads it as `op.p3.y`.
    let smooth_gradient = textured && bevel_texture_measured(b, &g);
    let (angle, altitude) = if b.use_global_light { (light.angle, light.altitude) } else { (b.angle, b.altitude) };
    let (sa, ca) = angle.to_radians().sin_cos();
    let (se, ce) = altitude.to_radians().sin_cos();
    let light_v = [ca * ce, -sa * ce, se];
    // Region: 0 = inside (× the shape's alpha), 1 = under the layer's edge and outside.
    // A pixel is on the bevel where its height is raised. Emboss styles also shade the last pixel
    // past the blur's reach (a raised 4-neighbour: it still slopes; psd-tools layer_effects'
    // emboss shadow runs one row past it).
    // Outer bevels too: the pixel where the ramp reaches zero still slopes, so an outer chisel
    // bevel shades it at half strength, at `size + 1½` px out; a measured outer Smooth bevel
    // (Size 7, whose blur raises 6 pixels) shades `size` pixels outside the shape, away from
    // anti-aliased and curved edges (see `BevelGeom::reach_past`).
    // An outer Smooth bevel reaches past only away from irregular pixels (partially covered ones
    // and the bends of curved or diagonal edges), which are not measured.
    let reach_past = g.reach_past && !(stroke_band && b.technique == BevelTechnique::Smooth);
    let near_partial = (reach_past && g.reach_hard_radius > 0).then(|| partial_within(shape, g.reach_hard_radius));
    let on_bevel = |x: i64, y: i64| {
        hmap.get(x, y) > BEVEL_H_EPS
            || (reach_past
                && [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|(dx, dy)| hmap.get(x + dx, y + dy) > BEVEL_H_EPS)
                && near_partial.as_ref().is_none_or(|n| !n[y as usize * shape.w + x as usize]))
    };
    // The gloss contour remaps the shading `n · light` before it splits into highlight (above a
    // flat face's own, unmapped `sin(altitude)`) and shadow (below it). Applied to the highlight
    // and shadow amounts instead, a contour that starts high (Rolling Slope - Descending) lit
    // every pixel the light missed (#7360). With the mapped `lut(sin(altitude))` as the neutral,
    // a high light washed out whole faces: at altitude 69 that contour maps the flat 0.93 to
    // 0.16, so every slope above 0.16 took the full highlight where Photoshop only glints where
    // the shading nears 0. A contour that moves the flat shading lights or darkens the flat face
    // too, as Photoshop does (oracles bevel-inner-gloss-ramp-peak / -double-ring-aa: faces at
    // the full highlight and a 0.69 shadow). The Linear contour changes nothing either way.
    let gloss = contour_lut(&b.gloss_contour);
    // An inner bevel lit from the horizon (altitude 0) casts no shadow: a slope facing away from
    // the light stays unshaded instead of dividing by the clamped `sin(altitude)`. Other styles and
    // altitudes (a per-bevel altitude below 0 or near 180 included) keep the division.
    let no_shadow = g.paint == BevelPaint::Inner && horizon_lit(altitude);
    let shade_into = |depth: f32, region_kind: u8| -> (Map, Map) {
        let (mut hi, mut sh) = (Map::new(shape.w, shape.h, 0.0), Map::new(shape.w, shape.h, 0.0));
        // Rows on threads: every pixel reads only `hmap` and `shape`.
        par_units(
            hi.v.len(),
            &mut hi.v,
            shape.w,
            &mut sh.v,
            shape.w,
            || (),
            |_, y, hi_row, sh_row| {
                let y = y as i64;
                for x in 0..shape.w as i64 {
                    let i = y as usize * shape.w + x as usize;
                    let (gx, gy) = if smooth_gradient {
                        let col = |x: i64| (hmap.get(x, y - 1) + hmap.get(x, y) + hmap.get(x, y + 1)) * (1.0 / 3.0);
                        let row = |y: i64| (hmap.get(x - 1, y) + hmap.get(x, y) + hmap.get(x + 1, y)) * (1.0 / 3.0);
                        ((col(x + 1) - col(x - 1)) * 0.5 * depth, (row(y + 1) - row(y - 1)) * 0.5 * depth)
                    } else {
                        ((hmap.get(x + 1, y) - hmap.get(x - 1, y)) * 0.5 * depth, (hmap.get(x, y + 1) - hmap.get(x, y - 1)) * 0.5 * depth)
                    };
                    let n = [-gx, -gy, 1.0];
                    let len = (n[0] * n[0] + n[1] * n[1] + 1.0).sqrt();
                    let shade = (n[0] * light_v[0] + n[1] * light_v[1] + n[2] * light_v[2]) / len;
                    let region = if region_kind == 0 { shape.v[i] } else { f32::from(shape.v[i] < 1.0 - INSIDE_EPS && on_bevel(x, y)) };
                    let k = gloss.as_ref().map_or(shade, |l| lut_at(l, shade)) - se;
                    if k > 0.0 {
                        hi_row[x as usize] = (k / (1.0 - se).max(1e-3)).clamp(0.0, 1.0) * region;
                    } else if !no_shadow {
                        sh_row[x as usize] = (-k / se.max(1e-3)).clamp(0.0, 1.0) * region;
                    }
                }
            },
        );
        (hi, sh)
    };
    let maps = match g.paint {
        BevelPaint::Inner | BevelPaint::Outer => {
            let (hi, sh) = shade_into(g.depth, u8::from(g.paint == BevelPaint::Outer));
            vec![hi, sh]
        }
        BevelPaint::Both => {
            // One map per colour over the whole bevel: the inside half where the shape is (× its
            // alpha), the outside half (pillow: facing the other way) for the rest of each pixel.
            // A 1 % edge pixel of a pillow emboss takes the outside shading (Photoshop oracle
            // bevel-pillow-smooth), a 75 % one of an emboss mostly the inside (layer_effects).
            let (hi, sh) = shade_into(g.depth, 0);
            let (ho, so) = shade_into(if g.pillow { -g.depth } else { g.depth }, 1);
            let mix = |a: Map, b: Map| -> Map {
                let v = par_fill(a.w, a.h, 0.0, |y, row| {
                    for (x, o) in row.iter_mut().enumerate() {
                        let i = y * a.w + x;
                        let (x, y, s) = (a.v[i], b.v[i], shape.v[i]);
                        *o = if s > INSIDE_EPS { x } else { 0.0 } + y * (1.0 - s.min(1.0));
                    }
                });
                Map { w: a.w, h: a.h, v }
            };
            vec![mix(hi, ho), mix(sh, so)]
        }
    };
    (maps, g.paint)
}

/// The distance the two satin copies are offset by. Photoshop draws Distance 0 as 1 px (an
/// edge band of 2/size, measured in Photoshop 27.11), not as two copies cancelling out.
pub fn satin_distance(s: &photocraft_doc::effects::Satin) -> f32 {
    s.distance.max(1.0)
}

pub(super) fn satin_map(shape: &Map, s: &photocraft_doc::effects::Satin) -> Map {
    let (dx, dy) = offset(s.angle, satin_distance(s));
    // #14984: an Anti-aliased Satin takes both copies from the shape a third of a pixel towards
    // the top-left (`satin_aa_shift`): the pattern moves, its Distance does not. The final clip
    // below stays on the layer's own shape.
    let aa = super::paint::satin_aa_shift(s.anti_alias, &s.contour, s.size);
    let mut a = shape.shifted(dx + aa, dy + aa, 0.0);
    let mut b = shape.shifted(-dx + aa, -dy + aa, 0.0);
    if s.size == 1.0 {
        // #14983: the measured edge has one quarter-strength pixel on either side.
        super::blur::size_one_blur(&mut a);
        super::blur::size_one_blur(&mut b);
    } else {
        // Two box passes of the satin size (fitted: 0.2 % mean error on psd-tools layer_effects).
        tent(&mut a, s.size);
        tent(&mut b, s.size);
    }
    let m = Map { w: shape.w, h: shape.h, v: a.v.iter().zip(&b.v).map(|(x, y)| (x - y).abs()).collect() };
    let mut m = apply_lut(m, satin_lut(&s.contour));
    if s.invert {
        // #14981: Photoshop inverts after the contour, so Invert is the exact opposite of the same Satin without it.
        m = m.map(|v| 1.0 - v);
    }
    for (v, a) in m.v.iter_mut().zip(&shape.v) {
        *v *= a;
    }
    m
}
