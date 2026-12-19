//! #12062: the Vertical Type tool has its own glyph (a T with a downward arrow), so the rail, the
//! T group's flyout and the options bar's tool preset picker tell it from the horizontal Type tool.

use craft::ui::primitives::has_icon;

use crate::icon_data::ICONS;
use crate::icons::{register, tool_icon};
use crate::state::Tool;

/// The two Type tools are different tools, so they show different glyphs: the vertical one draws the
/// T with a downward arrow, not the horizontal one's plain T.
#[test]
fn the_type_tools_show_different_glyphs() {
    register();
    assert_eq!(tool_icon(Tool::Type).name(), "type", "the horizontal Type tool keeps its glyph");
    assert_eq!(tool_icon(Tool::VerticalType).name(), "type-vertical");
    assert_ne!(tool_icon(Tool::VerticalType), tool_icon(Tool::Type));
}

/// The vertical glyph is PhotoCraft's own asset, not a catalog name, so the app set has to carry it:
/// an unregistered name paints nothing and only logs.
#[test]
fn the_vertical_glyph_is_an_app_icon() {
    register();
    assert!(has_icon(&tool_icon(Tool::VerticalType)), "the vertical glyph resolves");
    assert!(ICONS.iter().any(|&(name, _)| name == "type-vertical"), "it comes from the app's icon set");
}

/// The SVG document an app icon name registers, as the app embeds it.
fn glyph(name: &str) -> &'static str {
    let (_, bytes) = ICONS.iter().find(|(icon, _)| *icon == name).unwrap_or_else(|| panic!("{name} is not in the app's icon set"));
    std::str::from_utf8(bytes).expect("the icon asset is UTF-8")
}

/// A point on the glyph's 24 px grid.
type Point = (f32, f32);

/// A subpath on the glyph's 24 px grid: the vertices its pen moves between, whether a segment
/// between them is curved, and the points a curve or arc bends through. Those bend points bound the
/// drawing without being drawn through, so keeping them apart lets a shape test ask for straight
/// edges while a containment test still sees the whole stroke.
#[derive(Debug, Default, PartialEq)]
struct Subpath {
    vertices: Vec<Point>,
    bends: Vec<Point>,
    curved: bool,
}

impl Subpath {
    /// Every point the subpath's stroke can reach: the vertices and what its segments bend through.
    fn ink(&self) -> impl Iterator<Item = &Point> {
        self.vertices.iter().chain(&self.bends)
    }
}

/// The geometry of an SVG's paths, as points on its grid — the drawing the framework rasterises, not
/// a rasterised image (the rasteriser is crate-private in craft-libs).
fn subpaths(svg: &str) -> Vec<Subpath> {
    let mut out = Vec::new();
    for (at, _) in svg.match_indices("d=\"") {
        // `id="…"` ends in the same characters; a path's `d` follows whitespace.
        if !svg[..at].chars().next_back().is_some_and(char::is_whitespace) {
            continue;
        }
        let rest = &svg[at + 3..];
        parse(&rest[..rest.find('"').expect("the asset closes its path data")], &mut out);
    }
    out
}

/// Walks one path's commands, recording the vertices the pen moves between and, separately, the
/// points a curve or an arc bends through, so a bulge away from the endpoints is still measured; a
/// new `M` starts a subpath.
fn parse(d: &str, out: &mut Vec<Subpath>) {
    let mut path = Subpath::default();
    let (mut x, mut y) = (0.0f32, 0.0f32);
    // The last control points, whose reflection `S` and `T` draw through.
    let (mut cubic, mut quad) = (None::<(f32, f32)>, None::<(f32, f32)>);
    for (command, args) in commands(d) {
        let values = numbers(&args);
        let upper = command.to_ascii_uppercase();
        let relative = command.is_ascii_lowercase();
        let group = match upper {
            'M' | 'L' | 'T' => 2,
            'H' | 'V' => 1,
            'C' => 6,
            'S' | 'Q' => 4,
            'A' => 7,
            _ => 0,
        };
        if group == 0 {
            // `Z` draws the segment back to the subpath's start and leaves the pen there, so a closed
            // outline is not just its vertices and a relative command after it starts from the start.
            (cubic, quad) = (None, None);
            if let Some(&start) = path.vertices.first() {
                if path.vertices.last() != Some(&start) {
                    path.vertices.push(start);
                }
                (x, y) = start;
            }
            if path.vertices.len() > 1 {
                out.push(std::mem::take(&mut path));
            }
            continue;
        }
        for (index, values) in values.chunks(group).enumerate() {
            if values.len() < group {
                break;
            }
            let at = |value: f32, current: f32| if relative { current + value } else { value };
            // A drawing command after `Z` starts a new subpath at the pen, which `Z` left on the
            // closed subpath's start; without that vertex the segment's far end would stand alone.
            if upper != 'M' && path.vertices.is_empty() {
                path.vertices.push((x, y));
            }
            match upper {
                'M' => {
                    let (px, py) = (at(values[0], x), at(values[1], y));
                    if index == 0 && path.vertices.len() > 1 {
                        out.push(std::mem::take(&mut path));
                    }
                    (x, y) = (px, py);
                    path.vertices.push((x, y));
                    (cubic, quad) = (None, None);
                }
                'H' => {
                    x = at(values[0], x);
                    path.vertices.push((x, y));
                    (cubic, quad) = (None, None);
                }
                'V' => {
                    y = at(values[0], y);
                    path.vertices.push((x, y));
                    (cubic, quad) = (None, None);
                }
                _ => {
                    let (px, py) = (at(values[group - 2], x), at(values[group - 1], y));
                    match upper {
                        'C' => {
                            path.bends.push((at(values[0], x), at(values[1], y)));
                            path.bends.push((at(values[2], x), at(values[3], y)));
                            (cubic, quad) = (path.bends.last().copied(), None);
                            path.curved = true;
                        }
                        'S' => {
                            if let Some((cx, cy)) = cubic {
                                path.bends.push((2.0 * x - cx, 2.0 * y - cy));
                            }
                            path.bends.push((at(values[0], x), at(values[1], y)));
                            (cubic, quad) = (path.bends.last().copied(), None);
                            path.curved = true;
                        }
                        'Q' => {
                            let control = (at(values[0], x), at(values[1], y));
                            path.bends.push(control);
                            (cubic, quad) = (None, Some(control));
                            path.curved = true;
                        }
                        'T' => {
                            let control = quad.map(|(cx, cy)| (2.0 * x - cx, 2.0 * y - cy));
                            path.bends.extend(control);
                            (cubic, quad) = (None, control);
                            // A `T` after a cubic leaves no quadratic control to reflect, so its own
                            // segment is straight; earlier curvature still stands.
                            path.curved |= control.is_some();
                        }
                        'A' => {
                            // A curve stays inside the hull of its control points; an arc inside its
                            // ellipse, whose bounds are the corner points added here.
                            if let Some((left, top, right, bottom)) =
                                arc_bounds((x, y), (px, py), values[0], values[1], values[2], values[3] != 0.0, values[4] != 0.0)
                            {
                                path.bends.push((left, top));
                                path.bends.push((right, bottom));
                                path.curved = true;
                            }
                            (cubic, quad) = (None, None);
                        }
                        _ => (cubic, quad) = (None, None),
                    }
                    (x, y) = (px, py);
                    path.vertices.push((x, y));
                }
            }
        }
    }
    if path.vertices.len() > 1 {
        out.push(path);
    }
}

/// The bounds of the ellipse an SVG arc runs along, which contains the arc and any bulge away from
/// its endpoints; the arc's arguments are `rx ry rotation large-arc sweep`.
fn arc_bounds(from: (f32, f32), to: (f32, f32), rx: f32, ry: f32, rotation: f32, large_arc: bool, sweep: bool) -> Option<(f32, f32, f32, f32)> {
    let (rx, ry) = (rx.abs(), ry.abs());
    if rx <= 0.0 || ry <= 0.0 || from == to {
        return None;
    }
    let (sin, cos) = rotation.to_radians().sin_cos();
    let ((dx, dy), (mx, my)) = (((from.0 - to.0) / 2.0, (from.1 - to.1) / 2.0), ((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0));
    let (x1, y1) = (cos * dx + sin * dy, -sin * dx + cos * dy);
    // SVG 1.1 F.6.6: grow radii that are too small to reach the endpoints, then find the centre.
    let scale = (x1 * x1 / (rx * rx) + y1 * y1 / (ry * ry)).sqrt().max(1.0);
    let (rx, ry) = (rx * scale, ry * scale);
    let numerator = (rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1).max(0.0);
    let denominator = rx * rx * y1 * y1 + ry * ry * x1 * x1;
    let sign = if large_arc == sweep { -1.0 } else { 1.0 };
    let coefficient = sign * (numerator / denominator).sqrt();
    let (cx, cy) = (coefficient * rx * y1 / ry, -coefficient * ry * x1 / rx);
    let (center_x, center_y) = (cos * cx - sin * cy + mx, sin * cx + cos * cy + my);
    let (extent_x, extent_y) = ((rx * cos).hypot(ry * sin), (rx * sin).hypot(ry * cos));
    Some((center_x - extent_x, center_y - extent_y, center_x + extent_x, center_y + extent_y))
}

/// A path's command letters, each with the argument text that follows it.
fn commands(d: &str) -> Vec<(char, String)> {
    let mut out: Vec<(char, String)> = Vec::new();
    for ch in d.chars() {
        if "MmZzLlHhVvCcSsQqTtAa".contains(ch) {
            out.push((ch, String::new()));
        } else if let Some((_, args)) = out.last_mut() {
            args.push(ch);
        }
    }
    out
}

/// The numbers in a command's argument text, as SVG writes them: `1-1` is two numbers, a second dot
/// starts the next one (`1.2.3` is 1.2 and .3) and `1e2` is an exponent, not 1 and 2.
fn numbers(args: &str) -> Vec<f32> {
    let bytes = args.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() || bytes[i] == b',' {
            i += 1;
            continue;
        }
        let start = i;
        if bytes[i] == b'+' || bytes[i] == b'-' {
            i += 1;
        }
        let mut dot = false;
        while i < bytes.len() {
            match bytes[i] {
                b'0'..=b'9' => i += 1,
                b'.' if !dot => {
                    dot = true;
                    i += 1;
                }
                _ => break,
            }
        }
        // An exponent belongs to this number only with digits after it.
        if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
            let mut after = i + 1;
            if after < bytes.len() && (bytes[after] == b'+' || bytes[after] == b'-') {
                after += 1;
            }
            if after < bytes.len() && bytes[after].is_ascii_digit() {
                while after < bytes.len() && bytes[after].is_ascii_digit() {
                    after += 1;
                }
                i = after;
            }
        }
        if let Ok(value) = args[start..i].parse() {
            out.push(value);
        } else {
            i = start + 1;
        }
    }
    out
}

/// The helper reads the number forms SVG allows, so a glyph written with them is measured as the
/// rasteriser draws it.
#[test]
fn the_path_helper_reads_packed_and_exponent_numbers() {
    assert_eq!(numbers("1.2.3"), vec![1.2, 0.3], "a second dot starts the next number");
    assert_eq!(numbers("1e2-5"), vec![100.0, -5.0], "an exponent is part of its number");
    assert_eq!(numbers("12 6V5a1 1 0 0 1 1-1"), vec![12.0, 6.0, 5.0, 1.0, 1.0, 0.0, 0.0, 1.0, 1.0, -1.0], "a sign starts the next number");
}

/// `Z` closes back onto the subpath's start, both as a segment and as the pen's place.
#[test]
fn the_path_helper_closes_a_subpath_on_z() {
    let mut out = Vec::new();
    parse("M2 2h4v4Zm5 5l1 0", &mut out);
    assert_eq!(out.len(), 2, "the close ends the subpath");
    assert_eq!(out[0].vertices, vec![(2.0, 2.0), (6.0, 2.0), (6.0, 6.0), (2.0, 2.0)], "the close adds the segment back to the start");
    assert_eq!(out[1].vertices, vec![(7.0, 7.0), (8.0, 7.0)], "a relative move after Z starts from the subpath's start");

    // A drawing command after `Z` starts at that start too, so its first vertex is not lost.
    let mut out = Vec::new();
    parse("M2 2h4v4Zl100 0", &mut out);
    assert_eq!(out.len(), 2, "the line drawn after the close is a subpath of its own");
    assert_eq!(out[1].vertices, vec![(2.0, 2.0), (102.0, 2.0)], "the line starts at the pen the close left behind");
    assert_eq!(ink_bounds(&out).2, 102.0, "the line drawn after Z counts towards the drawing's bounds");
}

/// The drawing's bounds on the grid: left, top, right and bottom.
fn ink_bounds(paths: &[Subpath]) -> (f32, f32, f32, f32) {
    paths
        .iter()
        .flat_map(Subpath::ink)
        .fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |(left, top, right, bottom), &(x, y)| (left.min(x), top.min(y), right.max(x), bottom.max(y)))
}

/// The glyph is a plain T with a downward arrow at its left, as the reference application shows it:
/// the arrow's shaft and head sit left of the T, and its tip points down, below the crossbar.
#[test]
fn the_vertical_glyph_draws_the_type_and_a_downward_arrow() {
    register();
    let paths = subpaths(glyph("type-vertical"));
    assert_eq!(paths.len(), 5, "the T's bar, stem and foot, plus the arrow's shaft and head");

    // The T: a crossbar across the top, a stem down from it and a foot at the baseline.
    let bar = paths.iter().find(|p| p.ink().all(|&(_, y)| y < 7.0) && p.ink().any(|&(x, _)| x > 20.0)).expect("the glyph draws the T's crossbar");
    let stem = paths
        .iter()
        .find(|p| !p.curved && p.vertices.len() == 2 && p.vertices[0].0 == p.vertices[1].0 && (p.vertices[1].1 - p.vertices[0].1).abs() > 10.0)
        .expect("the glyph draws the T's stem as one straight segment");
    let foot = paths
        .iter()
        .find(|p| !p.curved && p.vertices.len() == 2 && p.vertices[0].1 == p.vertices[1].1 && p.vertices[0].1 > 19.0)
        .expect("the glyph draws the T's foot as one straight segment");
    assert!(stem.vertices[0].0 > 12.0, "the T is narrowed and moved right to leave room for the arrow");
    assert!(foot.vertices.iter().all(|&(x, _)| x > 12.0), "the foot sits under the stem, clear of the arrow");
    let bar_bottom = bar.ink().map(|p| p.1).fold(f32::MIN, f32::max);
    let stem_top = stem.vertices.iter().map(|p| p.1).fold(f32::MAX, f32::min);
    let stem_bottom = stem.vertices.iter().map(|p| p.1).fold(f32::MIN, f32::max);
    assert!(stem_top <= bar_bottom, "the stem meets the crossbar instead of stopping short of it");
    assert_eq!(stem_bottom, foot.vertices[0].1, "the stem reaches the foot");

    // The arrow: a shaft down the left, ending in a chevron of two straight edges whose middle
    // vertex is the tip.
    let head = paths
        .iter()
        .find(|p| {
            !p.curved
                && p.vertices.len() == 3
                && p.vertices[1].1 > p.vertices[0].1
                && p.vertices[1].1 > p.vertices[2].1
                // The two wings end on opposite sides of the apex; a retraced diagonal ends on one.
                && (p.vertices[0].0 - p.vertices[1].0) * (p.vertices[2].0 - p.vertices[1].0) < 0.0
        })
        .expect("the glyph draws a downward chevron as the arrow's head");
    let apex = head.vertices[1];
    let shaft = paths
        .iter()
        .find(|p| {
            !p.curved
                && p.vertices.len() == 2
                && p.vertices[0].0 == p.vertices[1].0
                && (p.vertices[1].0 - apex.0).abs() < 0.01
                && (p.vertices[1].1 - apex.1).abs() < 0.01
        })
        .expect("the arrow's shaft ends at its head's tip");
    assert!(shaft.vertices[0].1 < apex.1, "the shaft runs down to the tip, so the arrow points down");
    assert!(head.vertices.iter().all(|&(x, _)| x < 12.0), "the head stays in the left half, clear of the T");
    assert!(apex.1 > bar.ink().map(|p| p.1).fold(f32::MIN, f32::max), "the arrow points below the crossbar");
}

/// The glyph keeps the set's grid and stroke and the horizontal Type glyph's size, so the two Type
/// tools read as a pair rather than as a different icon family.
#[test]
fn the_vertical_glyph_keeps_the_type_glyph_s_grid_stroke_and_size() {
    register();
    let vertical = glyph("type-vertical");
    let horizontal = glyph("type");
    for attribute in
        ["viewBox=\"0 0 24 24\"", "fill=\"none\"", "stroke=\"currentColor\"", "stroke-width=\"2\"", "stroke-linecap=\"round\"", "stroke-linejoin=\"round\""]
    {
        assert!(vertical.contains(attribute), "the glyph keeps {attribute}, as the set's other glyphs do");
    }

    let (v, t) = (subpaths(vertical), subpaths(horizontal));
    assert_eq!(t.len(), 3, "the horizontal Type glyph is the plain T: crossbar, stem and foot");
    assert_ne!(v, t, "the vertical tool draws more than the horizontal tool's T");
    let (left, top, right, bottom) = ink_bounds(&v);
    assert!(left >= 1.0 && top >= 1.0 && right <= 23.0 && bottom <= 23.0, "the 2 px stroke stays on the grid: {:?}", (left, top, right, bottom));
    let (h_left, h_top, h_right, h_bottom) = ink_bounds(&t);
    for (edge, vertical, horizontal) in [("left", left, h_left), ("top", top, h_top), ("right", right, h_right), ("bottom", bottom, h_bottom)] {
        assert!((vertical - horizontal).abs() <= 2.0, "the {edge} edge sits with the horizontal Type glyph's: {vertical} against {horizontal}");
    }
}
