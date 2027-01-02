//! Parametric ("live") shapes → paths: rectangles with corner radii, ellipses, polygons, stars
//! and lines. Knots run clockwise on screen (y down), starting at the top.

use photocraft_doc::{Knot, LiveShape, Path, Subpath};
use photocraft_geom::Point;

/// Handle length of a quarter-circle cubic, `4/3·(√2 − 1)`.
pub const KAPPA: f64 = 0.552_284_749_830_793_4;

fn smooth(anchor: (f64, f64), inc: (f64, f64), out: (f64, f64)) -> Knot {
    Knot::smooth(Point::new(anchor.0, anchor.1), Point::new(inc.0, inc.1), Point::new(out.0, out.1))
}

/// Axis-aligned rectangle.
pub fn rect(x: f64, y: f64, w: f64, h: f64) -> Path {
    Path::new(vec![Subpath::polygon(&[(x, y), (x + w, y), (x + w, y + h), (x, y + h)])])
}

/// Clamps corner radii `[tl, tr, br, bl]` so adjacent radii never exceed a side (scaled down
/// uniformly, like CSS `border-radius`).
pub fn clamp_radii(w: f64, h: f64, radii: [f64; 4]) -> [f64; 4] {
    let r = radii.map(|v| v.max(0.0));
    let mut f: f64 = 1.0;
    for (a, b, side) in [(r[0], r[1], w), (r[1], r[2], h), (r[2], r[3], w), (r[3], r[0], h)] {
        if a + b > side && a + b > 0.0 {
            f = f.min(side / (a + b));
        }
    }
    r.map(|v| v * f)
}

/// Rectangle with corner radii `[top-left, top-right, bottom-right, bottom-left]`. A negative
/// width or height extends from the origin to the left or up, like [`ellipse`] and [`polygon`].
pub fn rounded_rect(x: f64, y: f64, w: f64, h: f64, radii: [f64; 4]) -> Path {
    let (x, w) = if w < 0.0 { (x + w, -w) } else { (x, w) };
    let (y, h) = if h < 0.0 { (y + h, -h) } else { (y, h) };
    let [tl, tr, br, bl] = clamp_radii(w, h, radii);
    if tl <= 0.0 && tr <= 0.0 && br <= 0.0 && bl <= 0.0 {
        return rect(x, y, w, h);
    }
    let (x1, y1) = (x + w, y + h);
    let mut k = Vec::with_capacity(8);
    let corner = |p: (f64, f64)| Knot::corner(p.0, p.1);
    let push_arc = |k: &mut Vec<Knot>, start: (f64, f64), end: (f64, f64), c_start: (f64, f64), c_end: (f64, f64), r: f64| {
        if r <= 0.0 {
            k.push(corner(start));
            return;
        }
        k.push(Knot { anchor: Point::new(start.0, start.1), in_ctrl: Point::new(start.0, start.1), out_ctrl: Point::new(c_start.0, c_start.1), smooth: false });
        k.push(Knot { anchor: Point::new(end.0, end.1), in_ctrl: Point::new(c_end.0, c_end.1), out_ctrl: Point::new(end.0, end.1), smooth: false });
    };
    // Each corner arc from the end of one edge to the start of the next (clockwise).
    push_arc(&mut k, (x1 - tr, y), (x1, y + tr), (x1 - tr + KAPPA * tr, y), (x1, y + tr - KAPPA * tr), tr);
    push_arc(&mut k, (x1, y1 - br), (x1 - br, y1), (x1, y1 - br + KAPPA * br), (x1 - br + KAPPA * br, y1), br);
    push_arc(&mut k, (x + bl, y1), (x, y1 - bl), (x + bl - KAPPA * bl, y1), (x, y1 - bl + KAPPA * bl), bl);
    push_arc(&mut k, (x, y + tl), (x + tl, y), (x, y + tl - KAPPA * tl), (x + tl - KAPPA * tl, y), tl);
    // Start at the top-left arc end so the first knot is on the top edge.
    let n = k.len();
    k.rotate_left(n - 1);
    // Drop duplicated consecutive anchors (zero-length straight edges).
    let mut out: Vec<Knot> = Vec::with_capacity(k.len());
    for kn in k {
        if let Some(last) = out.last_mut()
            && (last.anchor.x - kn.anchor.x).abs() < 1e-12
            && (last.anchor.y - kn.anchor.y).abs() < 1e-12
        {
            last.out_ctrl = kn.out_ctrl;
            continue;
        }
        out.push(kn);
    }
    if out.len() > 1 {
        let (f, l) = (out[0], out[out.len() - 1]);
        if (f.anchor.x - l.anchor.x).abs() < 1e-12 && (f.anchor.y - l.anchor.y).abs() < 1e-12 {
            out[0].in_ctrl = l.in_ctrl;
            out.pop();
        }
    }
    Path::new(vec![Subpath { closed: true, knots: out, op: Default::default() }])
}

/// Ellipse inscribed in the rectangle.
pub fn ellipse(x: f64, y: f64, w: f64, h: f64) -> Path {
    let (rx, ry) = (w / 2.0, h / 2.0);
    let (cx, cy) = (x + rx, y + ry);
    let (kx, ky) = (rx * KAPPA, ry * KAPPA);
    let knots = vec![
        smooth((cx, cy - ry), (cx - kx, cy - ry), (cx + kx, cy - ry)),
        smooth((cx + rx, cy), (cx + rx, cy - ky), (cx + rx, cy + ky)),
        smooth((cx, cy + ry), (cx + kx, cy + ry), (cx - kx, cy + ry)),
        smooth((cx - rx, cy), (cx - rx, cy + ky), (cx - rx, cy - ky)),
    ];
    Path::new(vec![Subpath { closed: true, knots, op: Default::default() }])
}

/// Regular polygon (or star when `star_ratio < 1`) inscribed in the rectangle's ellipse, first
/// vertex at the top.
pub fn polygon(x: f64, y: f64, w: f64, h: f64, sides: u32, star_ratio: f64) -> Path {
    let sides = sides.clamp(3, 100) as usize;
    let (rx, ry) = (w / 2.0, h / 2.0);
    let (cx, cy) = (x + rx, y + ry);
    let star = is_star(star_ratio);
    let count = if star { sides * 2 } else { sides };
    let pts: Vec<(f64, f64)> = (0..count)
        .map(|i| {
            let a = -std::f64::consts::FRAC_PI_2 + std::f64::consts::TAU * i as f64 / count as f64;
            let k = if star && i % 2 == 1 { star_ratio } else { 1.0 };
            (cx + rx * k * a.cos(), cy + ry * k * a.sin())
        })
        .collect();
    Path::new(vec![Subpath::polygon(&pts)])
}

/// Regular polygon (or star when `star_ratio < 1`) stretched so that its tight box is the rectangle
/// (#13298): an odd side count puts a vertex at the top centre, an even one a flat edge at the top.
/// The anchors run clockwise from the first vertex at or right of the top centre; a star's outer
/// points land where the polygon's vertices do, its inner points at `star_ratio` of the way in (as long as they stay
/// inside the outer points' box; past that the box is fitted to every point). A
/// negative size extends from the origin to the left or up, and the shape is the same.
pub fn polygon_in_box(x: f64, y: f64, w: f64, h: f64, sides: u32, star_ratio: f64) -> Path {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    let (x, w) = if w < 0.0 { (x + w, -w) } else { (x, w) };
    let (y, h) = if h < 0.0 { (y + h, -h) } else { (y, h) };
    let sides = sides.clamp(3, 100) as usize;
    let star = is_star(star_ratio);
    let count = if star { sides * 2 } else { sides };
    let start = -FRAC_PI_2 + if sides.is_multiple_of(2) { PI / sides as f64 } else { 0.0 };
    let unit = |i: usize, n: usize| {
        let a = start + TAU * i as f64 / n as f64;
        (a.cos(), a.sin())
    };
    // The tight box of every point the path emits, on the unit circle: a star's inner points can reach past the
    // polygon's own box (a high ratio on few sides), and the shape must still fill the dragged box.
    let unit_pts: Vec<(f64, f64)> = (0..count)
        .map(|i| {
            let (ux, uy) = unit(i, count);
            let k = if star && i % 2 == 1 { star_ratio } else { 1.0 };
            (k * ux, k * uy)
        })
        .collect();
    let (mut x0, mut x1, mut y0, mut y1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
    for &(ux, uy) in &unit_pts {
        (x0, x1, y0, y1) = (x0.min(ux), x1.max(ux), y0.min(uy), y1.max(uy));
    }
    let (sx, sy) = (w / (x1 - x0), h / (y1 - y0));
    let pts: Vec<(f64, f64)> = unit_pts.iter().map(|&(ux, uy)| (x + (ux - x0) * sx, y + (uy - y0) * sy)).collect();
    Path::new(vec![Subpath::polygon(&pts)])
}

/// The sharp outline of a live polygon: [`polygon_in_box`] with `fills_box`, else [`polygon`].
pub fn regular_polygon(x: f64, y: f64, w: f64, h: f64, sides: u32, star_ratio: f64, fills_box: bool) -> Path {
    if fills_box { polygon_in_box(x, y, w, h, sides, star_ratio) } else { polygon(x, y, w, h, sides, star_ratio) }
}

/// Triangle filling the rectangle: the apex at the centre of the top edge, then the bottom right
/// and the bottom left corner. A negative size extends from the origin to the left or up, and the
/// apex stays on top.
pub fn triangle(x: f64, y: f64, w: f64, h: f64) -> Path {
    let (x, w) = if w < 0.0 { (x + w, -w) } else { (x, w) };
    let (y, h) = if h < 0.0 { (y + h, -h) } else { (y, h) };
    Path::new(vec![Subpath::polygon(&[(x + w / 2.0, y), (x + w, y + h), (x, y + h)])])
}

/// Does `star_ratio` make [`polygon`] a star (inner points between its outer ones)?
fn is_star(star_ratio: f64) -> bool {
    star_ratio > 0.0 && star_ratio < 1.0
}

/// A plain polygon's radius applies to every vertex. A star's outer radius applies only to
/// its even-indexed vertices. The inner radius has its own control.
pub fn polygon_rounds_vertex(star_ratio: f64, i: usize) -> bool {
    !is_star(star_ratio) || i.is_multiple_of(2)
}

/// A rounded vertex: see [`fillet`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fillet {
    /// The arc's centre and its tangent points on the edge to the previous and the next vertex.
    pub centre: [f64; 2],
    pub from: [f64; 2],
    pub to: [f64; 2],
    /// The radius used (the one asked for, capped at what the edges allow).
    pub radius: f64,
    /// Unit direction from the vertex towards the arc's centre, and half the vertex's angle.
    pub bisector: [f64; 2],
    pub half_angle: f64,
}

struct CornerGeometry {
    toward_prev: [f64; 2],
    toward_next: [f64; 2],
    prev_len: f64,
    next_len: f64,
    // A straight vertex has valid edges but no arc.
    half_angle: Option<f64>,
}

impl CornerGeometry {
    fn new(prev: [f64; 2], v: [f64; 2], next: [f64; 2]) -> Option<Self> {
        let unit = |a: [f64; 2], b: [f64; 2]| {
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let len = dx.hypot(dy);
            (len.is_finite() && len > 1e-9).then(|| ([dx / len, dy / len], len))
        };
        let (toward_prev, prev_len) = unit(v, prev)?;
        let (toward_next, next_len) = unit(v, next)?;
        let cos = (toward_prev[0] * toward_next[0] + toward_prev[1] * toward_next[1]).clamp(-1.0, 1.0);
        let half_angle = cos.acos() / 2.0;
        (half_angle >= 1e-6).then_some(Self {
            toward_prev,
            toward_next,
            prev_len,
            next_len,
            half_angle: (half_angle <= std::f64::consts::FRAC_PI_2 - 1e-6).then_some(half_angle),
        })
    }

    fn arc(&self, v: [f64; 2], radius: f64) -> Option<Fillet> {
        let half_angle = self.half_angle?;
        let [u1, u2] = [self.toward_prev, self.toward_next];
        let t = radius / half_angle.tan();
        let (bx, by) = (u1[0] + u2[0], u1[1] + u2[1]);
        let bl = bx.hypot(by);
        if bl < 1e-9 {
            return None;
        }
        let bisector = [bx / bl, by / bl];
        let c = radius / half_angle.sin();
        Some(Fillet {
            centre: [v[0] + bisector[0] * c, v[1] + bisector[1] * c],
            from: [v[0] + u1[0] * t, v[1] + u1[1] * t],
            to: [v[0] + u2[0] * t, v[1] + u2[1] * t],
            radius,
            bisector,
            half_angle,
        })
    }
}

/// Where a vertex's rounding sits: the vertex `v` between neighbours `prev` and `next`, rounded
/// with radius `r`, capped so its tangent points stay within half of each edge (two neighbouring
/// roundings never overlap). `None` for `r <= 0` or a degenerate vertex (a zero-length edge, or
/// a straight or folded angle).
pub fn fillet(prev: [f64; 2], v: [f64; 2], next: [f64; 2], r: f64) -> Option<Fillet> {
    if r.is_nan() || r <= 0.0 {
        return None;
    }
    let corner = CornerGeometry::new(prev, v, next)?;
    let r = r.min(corner.prev_len.min(corner.next_len) / 2.0 * corner.half_angle?.tan());
    corner.arc(v, r)
}

fn star_corner_geometry(sharp: &Subpath) -> Option<Vec<CornerGeometry>> {
    let n = sharp.knots.len();
    if !sharp.closed || n < 6 || !n.is_multiple_of(2) {
        return None;
    }
    let point = |i: usize| {
        let p = sharp.knots[i % n].anchor;
        [p.x, p.y]
    };
    (0..n).map(|i| CornerGeometry::new(point(i + n - 1), point(i), point(i + 1))).collect()
}

fn clamp_star_radii(corners: &[CornerGeometry], outer_radius: f64, inner_radius: f64) -> (f64, f64) {
    // A live star has one inner and one outer radius. Use the tightest edge in each class,
    // including for a star stretched into a non-square box.
    let inner = corners
        .iter()
        .skip(1)
        .step_by(2)
        .filter_map(|c| c.half_angle.map(|angle| c.prev_len.min(c.next_len) * angle.tan()))
        .reduce(f64::min)
        .map_or(0.0, |limit| inner_radius.max(0.0).min(limit));
    let n = corners.len();
    let remaining = |length: f64, inner_corner: &CornerGeometry| {
        let used = inner_corner.half_angle.map_or(0.0, |angle| inner / angle.tan());
        let length_left = length - used;
        // At the cap, rounding in the division must not leave a tiny outer arc.
        if length_left > length * (8.0 * f64::EPSILON) { length_left } else { 0.0 }
    };
    let outer = corners
        .iter()
        .enumerate()
        .step_by(2)
        .filter_map(|(i, c)| {
            let angle = c.half_angle?;
            let prev = remaining(c.prev_len, &corners[(i + n - 1) % n]);
            let next = remaining(c.next_len, &corners[i + 1]);
            Some(prev.min(next) * angle.tan())
        })
        .reduce(f64::min)
        .map_or(0.0, |limit| outer_radius.max(0.0).min(limit));
    (outer, inner)
}

/// Effective `(outer, inner)` radii of the sharp alternating corners made by [`polygon`].
/// Inner arcs take edge length first. Outer arcs share the remainder of each edge with them.
pub fn star_corner_radii(sharp: &Subpath, outer_radius: f64, inner_radius: f64) -> (f64, f64) {
    star_corner_geometry(sharp).map_or((0.0, 0.0), |corners| clamp_star_radii(&corners, outer_radius, inner_radius))
}

fn round_star(mut path: Path, outer_radius: f64, inner_radius: f64) -> Path {
    let Some(star) = path.subpaths.first_mut() else { return path };
    if outer_radius.max(0.0) == 0.0 && inner_radius.max(0.0) == 0.0 {
        return path;
    }
    let Some(corners) = star_corner_geometry(star) else { return path };
    let (outer, inner) = clamp_star_radii(&corners, outer_radius, inner_radius);
    let mut knots = Vec::with_capacity(star.knots.len() * 2);
    for (i, (knot, corner)) in star.knots.iter().zip(&corners).enumerate() {
        let v = [knot.anchor.x, knot.anchor.y];
        let radius = if i.is_multiple_of(2) { outer } else { inner };
        if let Some(f) = (radius > 0.0).then(|| corner.arc(v, radius)).flatten() {
            push_fillet(&mut knots, v, f);
        } else {
            knots.push(Knot::corner(v[0], v[1]));
        }
    }
    star.knots = knots;
    path
}

fn push_fillet(knots: &mut Vec<Knot>, v: [f64; 2], f: Fillet) {
    // The arc as one cubic: handles 4/3 tan(sweep/4) r long, along the tangents
    // towards the vertex; the sweep is pi minus the vertex's angle.
    let sweep = std::f64::consts::PI - 2.0 * f.half_angle;
    let h = 4.0 / 3.0 * (sweep / 4.0).tan() * f.radius;
    let toward = |a: [f64; 2]| {
        let (dx, dy) = (v[0] - a[0], v[1] - a[1]);
        let l = dx.hypot(dy).max(1e-12);
        Point::new(a[0] + dx / l * h, a[1] + dy / l * h)
    };
    let (from, to) = (Point::new(f.from[0], f.from[1]), Point::new(f.to[0], f.to[1]));
    knots.push(Knot { anchor: from, in_ctrl: from, out_ctrl: toward(f.from), smooth: false });
    knots.push(Knot { anchor: to, in_ctrl: toward(f.to), out_ctrl: to, smooth: false });
}

/// `path` (closed subpaths of corner knots, as [`polygon`] makes) with every vertex rounded by a
/// circular arc of radius `r` tangent to both its edges, each capped as [`fillet`] does, like
/// Photoshop's rounded triangles and polygons. `r <= 0` leaves it sharp.
pub fn round_corners(path: Path, r: f64) -> Path {
    round_corners_where(path, r, |_| true)
}

/// [`round_corners`] for the vertices `rounds` picks by their index in the subpath; the others
/// stay sharp corners.
pub fn round_corners_where(path: Path, r: f64, rounds: impl Fn(usize) -> bool) -> Path {
    if r.is_nan() || r <= 0.0 {
        return path;
    }
    let subpaths = path
        .subpaths
        .into_iter()
        .map(|sp| {
            let n = sp.knots.len();
            if n < 3 || !sp.closed {
                return sp;
            }
            let pt = |i: usize| sp.knots.get(i % n).map_or([0.0; 2], |k| [k.anchor.x, k.anchor.y]);
            let mut knots = Vec::with_capacity(n * 2);
            for i in 0..n {
                let (prev, v, next) = (pt(i + n - 1), pt(i), pt(i + 1));
                let Some(f) = rounds(i).then(|| fillet(prev, v, next, r)).flatten() else {
                    knots.push(Knot::corner(v[0], v[1]));
                    continue;
                };
                push_fillet(&mut knots, v, f);
            }
            Subpath { knots, ..sp }
        })
        .collect();
    Path { subpaths, ..path }
}

/// A line drawn as a filled bar of `weight` px from `a` to `b`.
pub fn line(a: (f64, f64), b: (f64, f64), weight: f64) -> Path {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l = dx.hypot(dy);
    let hw = weight.max(0.0) / 2.0;
    let (nx, ny) = if l > 0.0 { (-dy / l * hw, dx / l * hw) } else { (0.0, hw) };
    Path::new(vec![Subpath::polygon(&[(a.0 + nx, a.1 + ny), (b.0 + nx, b.1 + ny), (b.0 - nx, b.1 - ny), (a.0 - nx, a.1 - ny)])])
}

/// Relative tolerance of an arrow line's 1 px minimums (its length here, and its head and shaft sizes in the engine's
/// live checks): a size equal to the minimum can land a few ulps under it after scale arithmetic, and is drawn the
/// same once clamped.
pub const ARROW_MIN_TOLERANCE: f64 = 1e-9;

/// A filled vector line with optional arrowheads at its endpoints (#6408).
/// `width` and `length` measure the head in document pixels, independently of the shaft weight.
/// `concavity` is -50..50 percent of `length`: the middle of the head's rear edge bends that far
/// toward the tip (positive) or away from it (negative); 0 is flat. Values outside are clamped, so
/// documents saved with the old 0..100 range still open (#13258). The shaft stops where the bent
/// rear edge crosses the shaft's edge, so a concave head stays open after filling.
///
/// The result is one closed outline of corner points, the shaft joined to each head (#13260): the
/// shaft's start side, the start head (where its rear edge meets the shaft, the outer corner, the
/// tip, the other outer corner), the shaft's other side and the end head the same way. So a stroke
/// follows only the outer outline. Heads that together reach past each other along the line, or a
/// head bent so far away from its tip that its rear middle lies past the other endpoint, keep the
/// older separate shaft and head subpaths.
// The arguments correspond to the stored LiveShape::ArrowLine parameters.
#[allow(clippy::too_many_arguments)]
pub fn arrow_line(a: (f64, f64), b: (f64, f64), weight: f64, start: bool, end: bool, width: f64, length: f64, concavity: f64) -> Path {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let distance = dx.hypot(dy);
    if !distance.is_finite() || !weight.is_finite() {
        return Path::default();
    }
    // Without arrowheads, use the ordinary line even for segments shorter than 1 px.
    if !start && !end {
        return line(a, b, weight);
    }
    if distance < 1.0 - ARROW_MIN_TOLERANCE {
        return Path::default();
    }
    let (ux, uy) = (dx / distance, dy / distance);
    let (vx, vy) = (-uy, ux);
    let size = (if length.is_finite() { length.max(0.1) } else { 1.0 }).min(distance * if start && end { 0.49 } else { 0.9 });
    let half = (if width.is_finite() { width.max(0.1) } else { 1.0 }) / 2.0;
    // The rear edge's bend toward the tip as a fraction of `size` (negative: away from the tip).
    let notch = if concavity.is_finite() { concavity.clamp(-50.0, 50.0) / 100.0 } else { 0.0 };
    // The shaft is as wide as the weight, down to 0 (a shaft only its stroke shows), as `line` draws it.
    let hw = weight.max(0.0) / 2.0;
    // The rear edge runs straight from each outer corner to its bent middle, so where it crosses
    // the shaft's edge it is bent by `notch` times how far that edge is from the corner; a head no
    // wider than the shaft meets it at its base. A head bent away from its tip reaches past its
    // base, so the shaft is capped to never turn inside out.
    let reach = size * (1.0 - notch * (1.0 - (hw / half).min(1.0)));
    let cap = if start && end { distance / 2.0 } else { distance };
    let inner = reach.min(cap);
    let shaft_a = if start { (a.0 + ux * inner, a.1 + uy * inner) } else { a };
    let shaft_b = if end { (b.0 - ux * inner, b.1 - uy * inner) } else { b };
    let side = |p: (f64, f64), d: f64| (p.0 + vx * d, p.1 + vy * d);
    // A head's tip, both outer corners and its rear edge's bent middle. Positive `sign` points
    // toward the tail of the head (away from its tip).
    let head = |tip: (f64, f64), sign: f64| {
        let base = (tip.0 + ux * sign * size, tip.1 + uy * sign * size);
        let rear_middle = (base.0 - ux * sign * size * notch, base.1 - uy * sign * size * notch);
        [tip, side(base, half), rear_middle, side(base, -half)]
    };
    let (start_head, end_head) = (start.then(|| head(a, 1.0)), end.then(|| head(b, -1.0)));
    // A head bent away from its tip puts its rear middle `size * (1 - notch)` behind the tip. One
    // outline only covers the line from `a` to `b`, so it holds only while that middle stays on it.
    let within = size * (1.0 - notch) <= distance;
    let pieces = if reach <= cap && within {
        // One outline. Where the shaft meets a head lies on the head's rear edge (or, for a head
        // no wider than the shaft, at its base), so the rear edge's middle and the shaft's end
        // under the head are inside the outline and are no anchors.
        let mut outline = vec![side(shaft_a, hw)];
        outline.extend(start_head.map_or_else(Vec::new, |h| vec![h[1], h[0], h[3]]));
        outline.extend([side(shaft_a, -hw), side(shaft_b, -hw)]);
        outline.extend(end_head.map_or_else(Vec::new, |h| vec![h[3], h[0], h[1]]));
        outline.push(side(shaft_b, hw));
        // A head as wide as the shaft puts its corner on the shaft's edge: one anchor, not two.
        let same = |p: (f64, f64), q: (f64, f64)| (p.0 - q.0).abs() <= 1e-9 && (p.1 - q.1).abs() <= 1e-9;
        outline.dedup_by(|p, q| same(*p, *q));
        if outline.len() > 1 && outline.first().zip(outline.last()).is_some_and(|(f, l)| same(*f, *l)) {
            outline.pop();
        }
        vec![Subpath::polygon(&outline)]
    } else {
        // Heads bent away from their tips that together reach past each other, or a head whose
        // bent rear middle reaches past the unheaded end (not measured in the reference): keep
        // the shaft and each head as separate subpaths.
        // A base bent toward the tip leaves a wedge between the shaft's end and the head that the
        // reference fills: the shaft's end follows the bent base to its middle, so it fills the
        // wedge without reaching past the head's flanks. A base bent away lies under the head.
        let wedge = |h: [(f64, f64); 4], from: usize, to: usize| -> Vec<(f64, f64)> {
            if notch <= 0.0 {
                return Vec::new();
            }
            let corners = hw > half;
            [(corners, h[from]), (true, h[2]), (corners, h[to])].into_iter().filter_map(|(keep, p)| keep.then_some(p)).collect()
        };
        let mut shaft = vec![side(shaft_a, hw), side(shaft_b, hw)];
        shaft.extend(end_head.map_or_else(Vec::new, |h| wedge(h, 1, 3)));
        shaft.extend([side(shaft_b, -hw), side(shaft_a, -hw)]);
        shaft.extend(start_head.map_or_else(Vec::new, |h| wedge(h, 3, 1)));
        let mut pieces = vec![Subpath::polygon(&shaft)];
        pieces.extend([start_head, end_head].into_iter().flatten().map(|h| Subpath::polygon(&h)));
        pieces
    };
    // Never return non-finite arrow geometry.
    // Large but valid scaled arrowheads remain unchanged.
    if pieces.iter().flat_map(|sp| &sp.knots).any(|k| !k.anchor.x.is_finite() || !k.anchor.y.is_finite()) {
        return Path::default();
    }
    Path::new(pieces)
}

/// The path of a live shape.
pub fn live_path(s: &LiveShape) -> Path {
    match s {
        LiveShape::Rect { rect: [x, y, w, h], radii } => rounded_rect(*x, *y, *w, *h, *radii),
        LiveShape::Ellipse { rect: [x, y, w, h] } => ellipse(*x, *y, *w, *h),
        LiveShape::Polygon { rect: [x, y, w, h], sides, star_ratio, corner_radius, inner_corner_radius, fills_box } => {
            let path = regular_polygon(*x, *y, *w, *h, *sides, *star_ratio, *fills_box);
            if is_star(*star_ratio) { round_star(path, *corner_radius, *inner_corner_radius) } else { round_corners(path, *corner_radius) }
        }
        LiveShape::Triangle { rect: [x, y, w, h], corner_radius } => round_corners(triangle(*x, *y, *w, *h), *corner_radius),
        LiveShape::Line { from, to, weight } => line((from[0], from[1]), (to[0], to[1]), *weight),
        LiveShape::ArrowLine { from, to, weight, start, end, width, length, concavity } => {
            arrow_line((from[0], from[1]), (to[0], to[1]), *weight, *start, *end, *width, *length, *concavity)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_finite_arrowhead_coordinates() {
        let path = arrow_line((1.5e308, 0.0), (1.5e308, 200.0), 8.0, false, true, f64::MAX, 50.0, 0.0);
        assert!(path.subpaths.is_empty());
    }

    /// A line resized to its reported minimum length (1 px) can land a few ulps under it; it is drawn, as the
    /// engine's live checks keep it (the line from [10,20] to [11,21] at W 1, H 12 is 0.999999999999998 long).
    #[test]
    fn draws_a_line_a_few_ulps_under_the_minimum_length() {
        let distance = 0.999_999_999_999_998_f64;
        let path = arrow_line((0.0, 0.0), (distance, 0.0), 3.0, false, true, 12.0, std::f64::consts::SQRT_2, 20.0);
        assert!(!path.subpaths.is_empty());
        // Clearly under the minimum, it is still not drawn.
        assert!(arrow_line((0.0, 0.0), (0.99, 0.0), 3.0, false, true, 12.0, 1.0, 0.0).subpaths.is_empty());
    }

    #[test]
    fn preserves_scaled_head_dimensions_above_ui_limit() {
        let path = arrow_line((0.0, 0.0), (20000.0, 0.0), 8.0, false, true, 5200.0, 5200.0, 0.0);
        // One outline (#13260): the head's outer corner on the +y side follows the tip.
        let outline = &path.subpaths[0].knots;
        assert_eq!(outline.len(), 7);
        assert!((outline[5].anchor.x - 14800.0).abs() < 1e-6);
        assert!((outline[5].anchor.y - 2600.0).abs() < 1e-6);
    }

    #[test]
    fn live_arrow_can_be_regenerated_after_edit() {
        let shape =
            LiveShape::ArrowLine { from: [10.0, 10.0], to: [200.0, 10.0], weight: 4.0, start: false, end: true, width: 31.0, length: 31.0, concavity: 50.0 };
        let before = live_path(&shape);
        assert_eq!(before.subpaths.len(), 1);
        let mut edited = shape;
        if let LiveShape::ArrowLine { width, .. } = &mut edited {
            *width = 60.0;
        }
        let after = live_path(&edited);
        assert_ne!(before, after);
    }
    /// The point at `t` of the cubic leaving `a` towards `b`.
    fn at(a: &Knot, b: &Knot, t: f64) -> [f64; 2] {
        let u = 1.0 - t;
        let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
        let p = [a.anchor, a.out_ctrl, b.in_ctrl, b.anchor];
        [p.iter().zip(w).map(|(p, w)| p.x * w).sum(), p.iter().zip(w).map(|(p, w)| p.y * w).sum()]
    }

    #[test]
    fn a_rounded_triangle_has_one_arc_per_vertex_on_a_true_circle() {
        let sharp = polygon(0.0, 0.0, 300.0, 300.0, 3, 1.0);
        assert_eq!(sharp.subpaths[0].knots.len(), 3);
        let p = round_corners(sharp.clone(), 20.0);
        let k = &p.subpaths[0].knots;
        assert_eq!(k.len(), 6, "two knots per rounded vertex");
        // Each arc stays 20 px from its centre along its length (one cubic, within 0.1 px).
        let verts: Vec<[f64; 2]> = sharp.subpaths[0].knots.iter().map(|k| [k.anchor.x, k.anchor.y]).collect();
        for i in 0..3 {
            let f = fillet(verts[(i + 2) % 3], verts[i], verts[(i + 1) % 3], 20.0).unwrap();
            assert!((f.radius - 20.0).abs() < 1e-9);
            assert_eq!([k[2 * i].anchor.x, k[2 * i].anchor.y], f.from);
            for t in [0.25, 0.5, 0.75] {
                let q = at(&k[2 * i], &k[2 * i + 1], t);
                let d = (q[0] - f.centre[0]).hypot(q[1] - f.centre[1]);
                assert!((d - 20.0).abs() < 0.1, "vertex {i} t {t}: {d}");
            }
        }
        // The edges between the arcs stay straight.
        assert_eq!((k[1].out_ctrl, k[2].in_ctrl), (k[1].anchor, k[2].anchor));
    }

    #[test]
    fn huge_radii_are_capped_and_zero_stays_sharp() {
        let sharp = polygon(0.0, 0.0, 100.0, 100.0, 6, 1.0);
        assert_eq!(round_corners(sharp.clone(), 0.0), sharp);
        assert_eq!(round_corners(sharp.clone(), f64::NAN), sharp);
        let p = round_corners(sharp, 1.0e9);
        // Capped: the tangent points of neighbouring vertices meet halfway along each edge.
        let k = &p.subpaths[0].knots;
        assert_eq!(k.len(), 12);
        for w in k.windows(2).skip(1).step_by(2) {
            let d = (w[0].anchor.x - w[1].anchor.x).hypot(w[0].anchor.y - w[1].anchor.y);
            assert!(d < 1e-6, "no straight left between arcs: {d}");
        }
        assert!(k.iter().all(|k| k.anchor.x.is_finite() && k.anchor.y.is_finite()));
    }

    #[test]
    fn a_star_rounds_its_outer_vertices_only() {
        let p = live_path(&LiveShape::Polygon {
            rect: [0.0, 0.0, 200.0, 200.0],
            sides: 5,
            star_ratio: 0.5,
            corner_radius: 6.0,
            inner_corner_radius: 0.0,
            fills_box: false,
        });
        assert_eq!(p.subpaths[0].knots.len(), 15);
    }

    #[test]
    fn rounded_rect_knots() {
        let p = rounded_rect(0.0, 0.0, 100.0, 50.0, [10.0; 4]);
        assert_eq!(p.subpaths[0].knots.len(), 8);
        let sharp = rounded_rect(0.0, 0.0, 100.0, 50.0, [0.0; 4]);
        assert_eq!(sharp.subpaths[0].knots.len(), 4);
        let mixed = rounded_rect(0.0, 0.0, 100.0, 50.0, [10.0, 0.0, 10.0, 0.0]);
        assert_eq!(mixed.subpaths[0].knots.len(), 6);
        assert_eq!(clamp_radii(10.0, 10.0, [10.0; 4]), [5.0; 4]);
    }

    #[test]
    fn negative_size_rect_extends_from_its_origin_like_the_ellipse() {
        // Issue #4203: a negative width/height drew the rectangle on the far side of its origin.
        let want = ellipse(50.0, 10.0, -20.0, 30.0).control_bounds().unwrap();
        let want_neg_h = ellipse(50.0, 40.0, -20.0, -30.0).control_bounds().unwrap();
        for radii in [[0.0; 4], [5.0; 4]] {
            let b = rounded_rect(50.0, 10.0, -20.0, 30.0, radii).control_bounds().unwrap();
            assert_eq!(b, want, "radii {radii:?}");
            assert_eq!(b, (30.0, 10.0, 50.0, 40.0), "radii {radii:?}");
            let b = rounded_rect(50.0, 40.0, -20.0, -30.0, radii).control_bounds().unwrap();
            assert_eq!(b, want_neg_h, "radii {radii:?}");
        }
    }

    #[test]
    fn star_vertices() {
        assert_eq!(polygon(0.0, 0.0, 10.0, 10.0, 5, 0.5).subpaths[0].knots.len(), 10);
        assert_eq!(polygon(0.0, 0.0, 10.0, 10.0, 6, 1.0).subpaths[0].knots.len(), 6);
        let top = polygon(0.0, 0.0, 10.0, 10.0, 3, 1.0).subpaths[0].knots[0].anchor;
        assert!((top.x - 5.0).abs() < 1e-9 && top.y.abs() < 1e-9);
    }
}

#[cfg(test)]
#[path = "star_outer_corner_radius_tests.rs"]
mod star_outer_corner_radius_tests;

#[cfg(test)]
#[path = "triangle_box_geometry_tests.rs"]
mod triangle_box_geometry_tests;

#[cfg(test)]
#[path = "polygon_box_geometry_tests.rs"]
mod polygon_box_geometry_tests;

#[cfg(test)]
#[path = "line_arrow_concavity_tests.rs"]
mod line_arrow_concavity_tests;

#[cfg(test)]
#[path = "line_arrow_outline_tests.rs"]
mod line_arrow_outline_tests;

#[cfg(test)]
mod line_arrow_6408_tests {
    use super::*;

    #[test]
    fn short_line_without_heads_matches_regular_line() {
        let a = (0.0, 0.0);
        let b = (0.25, 0.0);
        assert_eq!(arrow_line(a, b, 5.0, false, false, 52.0, 50.0, 0.0), line(a, b, 5.0));
    }

    #[test]
    fn plain_line_has_single_subpath() {
        let p = arrow_line((0.0, 0.0), (100.0, 0.0), 5.0, false, false, 52.0, 50.0, 0.0);
        assert_eq!(p.subpaths.len(), 1);
    }

    #[test]
    fn start_end_arrowheads_join_the_shaft_in_one_outline() {
        // #13260: the shaft and both heads are one closed outline of 10 corner points.
        let p = arrow_line((0.0, 0.0), (100.0, 0.0), 5.0, true, true, 52.0, 50.0, 25.0);
        assert_eq!(p.subpaths.len(), 1);
        assert_eq!(p.subpaths[0].knots.len(), 10);
    }

    #[test]
    fn degenerate_line_returns_empty_path() {
        let p = arrow_line((2.0, 2.0), (2.0, 2.0), 5.0, true, true, 52.0, 50.0, 0.0);
        assert!(p.subpaths.is_empty());
    }
}
