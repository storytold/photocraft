//! Picture Frame designs beyond the first sixteen (#31595): bevelled frames and line boxes, each with straight,
//! rounded, notched or doubled corners, and eight more ornament arrangements.
//!
//! Every design is generated from geometry written here. None is traced or copied from another product's artwork, and
//! the names are plain descriptions of what is drawn (`docs/feature-names.md`).

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, SQRT_2, TAU};

use photocraft_geom::Rect;

use super::{FRAME_YELLOW, FrameLayout, FrameSpec, Prim, Rng, flower, leaf, shade, wave_off};

/// The Margin at which the box was measured.
const MEASURED_MARGIN: f32 = 14.0;
/// The largest inset (at Margin 100) as a share of the shorter side.
const MAX_INSET: f32 = 0.3;
/// The share of the canvas' shorter side that one step of Margin moves a frame or line box in from the edge, up to
/// [`MEASURED_MARGIN`].
const MARGIN_SHARE: f32 = 17.0 / 300.0 / MEASURED_MARGIN;
/// The Size at which the width was measured.
const MEASURED_SIZE: f32 = 20.0;
/// The share of the canvas' shorter side that one step of Size adds to a frame's width, up to [`MEASURED_SIZE`].
const WIDTH_SHARE: f32 = 15.0 / 300.0 / MEASURED_SIZE;
/// How dark a bevel's top and left sides are at its outer edge, as a share of the frame colour.
const DARK: f32 = 0.5;
/// How far a bevel's right and bottom sides go from the frame colour towards white, at the middle of the frame.
const LIGHT: f32 = 0.48;
/// The most outlines one band is built from. A wider band spaces them further apart and makes them thicker.
const MAX_OUTLINES: usize = 2048;
/// The most ornaments one of the designs here places along the frame.
const MAX_ORNAMENTS: usize = 16_384;

/// How a frame or line box turns its four corners.
#[derive(Clone, Copy, PartialEq)]
enum Corner {
    Straight,
    Rounded,
    Notched,
    Doubled,
}

/// Draws the design of `layout` when it is one of this module's. False for the first sixteen.
pub(super) fn draw(layout: &FrameLayout, spec: &FrameSpec, canvas: Rect, out: &mut Vec<Prim>, rng: &mut Rng) -> bool {
    let (bevel, corner) = match layout.style {
        "bevelStraight" => (true, Corner::Straight),
        "bevelRounded" => (true, Corner::Rounded),
        "bevelNotched" => (true, Corner::Notched),
        "bevelDoubled" => (true, Corner::Doubled),
        "lineBoxStraight" => (false, Corner::Straight),
        "lineBoxRounded" => (false, Corner::Rounded),
        "lineBoxNotched" => (false, Corner::Notched),
        "lineBoxDoubled" => (false, Corner::Doubled),
        _ => return ornaments(layout, out, rng),
    };
    let frame = FrameBox::new(spec, canvas, corner);
    if bevel {
        frame.bevel(out, layout.vine, spec.invert);
    } else {
        frame.line_box(out, layout.vine, layout.thick);
    }
    true
}

/// The outer edge of a frame or line box, its width and the size of its corners.
struct FrameBox {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    width: f32,
    corner_size: f32,
    corner: Corner,
}

impl FrameBox {
    /// Margin moves the box in from the canvas edge and Size sets its width, both in shares of the shorter side, so a
    /// frame looks the same on a small and a large canvas.
    fn new(spec: &FrameSpec, canvas: Rect, corner: Corner) -> Self {
        let (cw, ch) = (canvas.width().max(1) as f32, canvas.height().max(1) as f32);
        let short = cw.min(ch).max(8.0);
        let number = |v: f32, or: f32, hi: f32| if v.is_finite() { v.clamp(1.0, hi) } else { or };
        // Margin and Size both run from 1, as the command's ranges do: a recorded 0 plays as 1.
        // Margin is linear up to the measured 14; from there it runs on to the largest inset at 100, so the top of the
        // range still moves the frame.
        let margin = number(spec.margin, 1.0, 100.0);
        let share = if margin <= MEASURED_MARGIN {
            MARGIN_SHARE * margin
        } else {
            let at_measured = MARGIN_SHARE * MEASURED_MARGIN;
            at_measured + (MAX_INSET - at_measured) * (margin - MEASURED_MARGIN) / (100.0 - MEASURED_MARGIN)
        };
        let inset = (short * share).min(short * MAX_INSET);
        // The frame keeps half of the box free, so two corners never meet on a side.
        // Size is linear up to the measured 20; from there it runs on to the widest frame the box allows at 100.
        let cap = 0.25 * (short - 2.0 * inset);
        let size = number(spec.size, 1.0, 100.0);
        let at_measured = short * WIDTH_SHARE * MEASURED_SIZE;
        let width = if size <= MEASURED_SIZE {
            short * WIDTH_SHARE * size
        } else {
            at_measured + (cap - at_measured).max(0.0) * (size - MEASURED_SIZE) / (100.0 - MEASURED_SIZE)
        };
        let width = width.min(cap).max(1.0);
        Self {
            x0: canvas.x0 as f32 + inset,
            y0: canvas.y0 as f32 + inset,
            x1: canvas.x0 as f32 + cw - inset,
            y1: canvas.y0 as f32 + ch - inset,
            width,
            corner_size: width * 1.2,
            corner,
        }
    }

    /// The closed path `d` pixels inside the outer edge, clockwise from the top-left corner. A rounded corner is a
    /// quarter circle around a centre every inset shares, a notched one a quarter circle cut out around the box's own
    /// corner point, so the paths of all insets run parallel.
    fn outline(&self, d: f32) -> Vec<(f32, f32)> {
        let mut pts = Vec::new();
        let corners = [(self.x0, self.y0, 1.0, 1.0), (self.x1, self.y0, -1.0, 1.0), (self.x1, self.y1, -1.0, -1.0), (self.x0, self.y1, 1.0, -1.0)];
        for (k, (ox, oy, sx, sy)) in corners.into_iter().enumerate() {
            let quarter = k as f32 * FRAC_PI_2;
            let c = self.corner_size;
            match self.corner {
                Corner::Rounded if c - d > 0.5 => {
                    let centre = (ox + sx * c, oy + sy * c);
                    arc(&mut pts, centre, c - d, PI + quarter, PI + quarter + FRAC_PI_2);
                }
                Corner::Notched => {
                    let radius = c + d;
                    let half = FRAC_PI_4 - (d / radius).clamp(0.0, 1.0).asin();
                    let mid = FRAC_PI_4 + quarter;
                    arc(&mut pts, (ox, oy), radius, mid + half, mid - half);
                }
                _ => pts.push((ox + sx * d, oy + sy * d)),
            }
        }
        if let Some(&first) = pts.first() {
            pts.push(first);
        }
        pts
    }

    /// A solid band from `d0` to `d1` pixels inside the outer edge: outlines a pixel apart that overlap into a closed
    /// surface. A part that faces up or left is dark and one that faces right or down is light, which makes the mitre
    /// at the two mixed corners. Inverted, the band is dark all round with a light line along its inner edge.
    fn band(&self, out: &mut Vec<Prim>, colour: [f32; 4], d0: f32, d1: f32, invert: bool) {
        let width = (d1 - d0).max(0.1);
        let count = (width.ceil() as usize).clamp(1, MAX_OUTLINES);
        let step = ((width - 1.0) / count as f32).max(0.0);
        let radius = if width <= 1.0 { width / 2.0 } else { step / 2.0 + 0.5 };
        let inner_line = (width * 0.14).max(2.0).min(width * 0.5);
        for j in 0..count {
            let d = d0 + radius + j as f32 * step;
            let t = if count > 1 { j as f32 / (count - 1) as f32 } else { 0.5 };
            let dark = toned(colour, DARK + 0.12 * t, 0.0);
            let light = toned(colour, 1.0, LIGHT + 0.04 - 0.08 * t);
            let flat = invert.then(|| if d1 - d <= inner_line { toned(colour, 1.0, LIGHT) } else { dark });
            let pts = self.outline(d);
            for (a, b) in pts.iter().zip(pts.iter().skip(1)) {
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let len = (dx * dx + dy * dy).sqrt();
                if len < 1e-4 {
                    continue;
                }
                // The outward normal of a clockwise path is (dy, -dx).
                let facing = (dx - dy) / (len * SQRT_2);
                let col = flat.unwrap_or_else(|| mix(light, dark, (0.5 + 2.2 * facing).clamp(0.0, 1.0)));
                out.push(Prim::capsule(*a, *b, radius, radius, col, col));
            }
        }
    }

    /// A solid frame. Doubled corners make it two frames, one inside the other.
    fn bevel(&self, out: &mut Vec<Prim>, colour: [f32; 4], invert: bool) {
        let w = self.width;
        if self.corner == Corner::Doubled {
            self.band(out, colour, 0.0, w * 0.4, invert);
            self.band(out, colour, w * 0.6, w, invert);
        } else {
            self.band(out, colour, 0.0, w, invert);
        }
    }

    /// A thin line along the frame's outer edge, in the frame colour. Doubled corners add a second line where a
    /// bevelled frame of the same Size has its inner edge.
    fn line_box(&self, out: &mut Vec<Prim>, colour: [f32; 4], thick: f32) {
        let line = (2.0 * thick).clamp(1.0, self.width.max(1.0));
        let mut insets = vec![line / 2.0];
        if self.corner == Corner::Doubled {
            insets.push(self.width.max(3.0 * line) - line / 2.0);
        }
        for d in insets {
            let pts = self.outline(d);
            for (a, b) in pts.iter().zip(pts.iter().skip(1)) {
                out.push(Prim::capsule(*a, *b, line / 2.0, line / 2.0, colour, colour));
            }
        }
    }
}

/// Points of the arc around `centre` from angle `a0` to `a1` (radians, clockwise on screen when rising), ends
/// included, close enough together that the chords stay within a fraction of a pixel of the circle.
fn arc(pts: &mut Vec<(f32, f32)>, centre: (f32, f32), radius: f32, a0: f32, a1: f32) {
    let n = ((radius.max(0.0).sqrt() * 2.4).ceil() as usize).clamp(4, 64);
    for k in 0..=n {
        let a = a0 + (a1 - a0) * k as f32 / n as f32;
        pts.push((centre.0 + radius * a.cos(), centre.1 + radius * a.sin()));
    }
}

/// `c` scaled by `k`, then moved `white` of the way to white. Alpha is kept.
fn toned(c: [f32; 4], k: f32, white: f32) -> [f32; 4] {
    let ch = |v: f32| {
        let v = (v * k).clamp(0.0, 1.0);
        v + (1.0 - v) * white.clamp(0.0, 1.0)
    };
    [ch(c[0]), ch(c[1]), ch(c[2]), c[3]]
}

fn mix(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t, a[3] + (b[3] - a[3]) * t]
}

fn rgb(c: [f32; 4]) -> [f32; 3] {
    [c[0], c[1], c[2]]
}

fn angle_of(v: (f32, f32)) -> f32 {
    v.1.atan2(v.0)
}

/// The ornament designs added to the first sixteen. False when `layout`'s design is not one of them.
fn ornaments(l: &FrameLayout, out: &mut Vec<Prim>, rng: &mut Rng) -> bool {
    match l.style {
        "leafPairs" => leaf_pairs(l, out, rng),
        "dotTrail" => dot_trail(l, out),
        "twinVines" => twin_vines(l, out),
        "cornerBlooms" => corner_blooms(l, out, rng),
        "leafSprays" => leaf_sprays(l, out, rng),
        "beadedLine" => beaded_line(l, out),
        "dashes" => dashes(l, out),
        "flowersAndLeaves" => flowers_and_leaves(l, out, rng),
        _ => return false,
    }
    true
}

/// How many ornaments go round the frame and how far apart: the layout's own, or fewer and wider apart once the
/// count passes the limit, so they still go all the way round.
fn steps(l: &FrameLayout) -> (usize, f32) {
    if l.count <= MAX_ORNAMENTS { (l.count, l.step) } else { (MAX_ORNAMENTS, l.total / MAX_ORNAMENTS as f32) }
}

/// A straight line along the four sides.
fn rule(l: &FrameLayout, out: &mut Vec<Prim>, radius: f32, colour: [f32; 4]) {
    let b = &l.b;
    let corners = [(b.x0, b.y0), (b.x0 + b.w, b.y0), (b.x0 + b.w, b.y0 + b.h), (b.x0, b.y0 + b.h)];
    for k in 0..4 {
        out.push(Prim::capsule(corners[k], corners[(k + 1) % 4], radius, radius, colour, colour));
    }
}

/// Two leaves side by side at every step, pointing forwards and backwards along the frame in turn.
fn leaf_pairs(l: &FrameLayout, out: &mut Vec<Prim>, rng: &mut Rng) {
    let (count, step) = steps(l);
    for k in 0..count {
        let (p, t, _) = l.b.at(k as f32 * step + step * 0.5);
        let along = angle_of(t) + if k % 2 == 0 { 0.0 } else { PI } + l.turn;
        let len = l.unit * rng.range(1.0, 1.3);
        leaf(out, p, along + 0.55, len, l.lf);
        leaf(out, p, along - 0.55, len, shade(rgb(l.lf), 0.85));
        out.push(Prim::disc(p, l.unit * 0.16, l.vine));
    }
}

/// Dots in three sizes, large to small and again, on a path that sways across the frame line.
fn dot_trail(l: &FrameLayout, out: &mut Vec<Prim>) {
    let (count, step) = steps(l);
    let n = (count * 3).min(MAX_ORNAMENTS);
    // Three dots to a step, or as many as the limit leaves, spread over the whole frame.
    let gap = if n == count * 3 { step / 3.0 } else { l.total / n as f32 };
    for k in 0..n {
        let s = k as f32 * gap;
        let (p, _, nn) = l.b.at(s);
        let o = wave_off(s, l.unit * 0.35, gap * 9.0);
        let r = l.unit * [0.4, 0.26, 0.15][k % 3];
        let c = (p.0 + nn.0 * o, p.1 + nn.1 * o);
        out.push(Prim::ellipse(c, r, r, 0.0, shade(rgb(l.fl), 1.15), shade(rgb(l.fl), 0.75)));
    }
}

/// Two stems that sway in opposite directions and cross at every step, with a leaf on each crest.
fn twin_vines(l: &FrameLayout, out: &mut Vec<Prim>) {
    let (count, step) = steps(l);
    let amp = l.unit * 0.5;
    let wl = step * 2.0;
    l.vine_path(out, amp, wl, l.vine, l.thick);
    l.vine_path(out, -amp, wl, shade(rgb(l.vine), 1.3), l.thick);
    for k in 0..count {
        let s = k as f32 * step + step * 0.5;
        let (p, _, nn) = l.b.at(s);
        let o = wave_off(s, amp, wl);
        for side in [1.0f32, -1.0] {
            let q = (p.0 + nn.0 * o * side, p.1 + nn.1 * o * side);
            let away = angle_of((nn.0 * o * side, nn.1 * o * side));
            leaf(out, q, away + l.turn, l.unit * 0.8, l.lf);
        }
    }
}

/// A thin line round the frame, a flower with two leaves on each corner and a bud halfway along each side.
fn corner_blooms(l: &FrameLayout, out: &mut Vec<Prim>, rng: &mut Rng) {
    let b = &l.b;
    rule(l, out, l.thick, l.vine);
    let starts = [0.0, b.w, b.w + b.h, 2.0 * b.w + b.h];
    let sides = [b.w, b.h, b.w, b.h];
    for e in 0..4 {
        let (corner, t, nn) = b.at(starts[e] + 0.001);
        // Along this side and back along the one before it.
        leaf(out, corner, angle_of(t) + 0.35 + l.turn, l.unit * 1.5, l.lf);
        leaf(out, corner, angle_of(nn) - 0.35 + l.turn, l.unit * 1.5, l.lf);
        flower(out, corner, l.unit * 0.9, 6, l.fl, FRAME_YELLOW, rng.f() * TAU + l.turn);
        let (mid, _, _) = b.at(starts[e] + sides[e] * 0.5);
        out.push(Prim::ellipse(mid, l.unit * 0.32, l.unit * 0.32, 0.0, shade(rgb(l.fl), 1.15), shade(rgb(l.fl), 0.75)));
    }
}

/// A fan of five leaves at every step, opening to the outside and the inside in turn.
fn leaf_sprays(l: &FrameLayout, out: &mut Vec<Prim>, rng: &mut Rng) {
    let (count, step) = steps(l);
    for k in 0..count {
        let (p, _, nn) = l.b.at(k as f32 * step + step * 0.5);
        let side = if k % 2 == 0 { -1.0 } else { 1.0 };
        let middle = angle_of((nn.0 * side, nn.1 * side)) + l.turn;
        for j in 0..5 {
            let off = j as f32 - 2.0;
            let len = l.unit * (1.15 - 0.18 * off.abs()) * rng.range(0.9, 1.1);
            leaf(out, p, middle + off * 0.42, len, shade(rgb(l.lf), 0.8 + 0.08 * j as f32));
        }
        out.push(Prim::disc(p, l.unit * 0.2, l.vine));
    }
}

/// A straight line with a large bead at every third step and two small ones between.
fn beaded_line(l: &FrameLayout, out: &mut Vec<Prim>) {
    rule(l, out, l.thick, l.vine);
    let (count, step) = steps(l);
    for k in 0..count {
        let (p, _, _) = l.b.at(k as f32 * step);
        if k % 3 == 0 {
            let r = l.unit * 0.42;
            out.push(Prim::ellipse(p, r, r, 0.0, shade(rgb(l.fl), 1.15), shade(rgb(l.fl), 0.75)));
        } else {
            out.push(Prim::disc(p, l.unit * 0.2, shade(rgb(l.vine), 1.3)));
        }
    }
}

/// Short strokes with gaps between them, in as many rows as Lines asks for.
fn dashes(l: &FrameLayout, out: &mut Vec<Prim>) {
    let radius = l.thick * 1.2;
    let (mut count, mut step) = steps(l);
    // Every row has its own dashes, so the rows share the limit: fewer, wider apart, still all the way round.
    let per_row = (MAX_ORNAMENTS / l.lines.max(1)).max(1);
    if count > per_row {
        (count, step) = (per_row, l.total / per_row as f32);
    }
    for li in 0..l.lines {
        let off = (li as f32 - (l.lines - 1) as f32 / 2.0) * l.thick * 4.0;
        for k in 0..count {
            let start = k as f32 * step + step * 0.2;
            // In four pieces, so a dash that meets a corner bends round it.
            let at = |j: usize| {
                let (p, _, nn) = l.b.at(start + step * 0.6 * j as f32 / 4.0);
                (p.0 + nn.0 * off, p.1 + nn.1 * off)
            };
            for j in 0..4 {
                out.push(Prim::capsule(at(j), at(j + 1), radius, radius, l.vine, l.vine));
            }
        }
    }
}

/// Flowers and pairs of leaves in turn, with no stem.
fn flowers_and_leaves(l: &FrameLayout, out: &mut Vec<Prim>, rng: &mut Rng) {
    let (count, step) = steps(l);
    for k in 0..count {
        let (p, t, _) = l.b.at(k as f32 * step);
        if k % 2 == 0 {
            flower(out, p, l.unit * 0.6, 6, l.fl, FRAME_YELLOW, rng.f() * TAU + l.turn);
        } else {
            let along = angle_of(t) + l.turn;
            leaf(out, p, along, l.unit * 1.1, l.lf);
            leaf(out, p, along + PI, l.unit * 1.1, l.lf);
        }
    }
}
