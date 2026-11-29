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

/// A subpath on the glyph's 24 px grid: the points its drawing commands visit.
type Subpath = Vec<(f32, f32)>;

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

/// Walks one path's commands, recording the points each one draws to or bends around, so a curve or
/// an arc that bulges away from its endpoints is still measured; a new `M` starts a subpath.
fn parse(d: &str, out: &mut Vec<Subpath>) {
    let mut points = Subpath::new();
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
            (cubic, quad) = (None, None);
            if points.len() > 1 {
                out.push(std::mem::take(&mut points));
            }
            continue;
        }
        for (index, values) in values.chunks(group).enumerate() {
            if values.len() < group {
                break;
            }
            let at = |value: f32, current: f32| if relative { current + value } else { value };
            match upper {
                'M' => {
                    let (px, py) = (at(values[0], x), at(values[1], y));
                    if index == 0 && points.len() > 1 {
                        out.push(std::mem::take(&mut points));
                    }
                    (x, y) = (px, py);
                    points.push((x, y));
                    (cubic, quad) = (None, None);
                }
                'H' => {
                    x = at(values[0], x);
                    points.push((x, y));
                    (cubic, quad) = (None, None);
                }
                'V' => {
                    y = at(values[0], y);
                    points.push((x, y));
                    (cubic, quad) = (None, None);
                }
                _ => {
                    let (px, py) = (at(values[group - 2], x), at(values[group - 1], y));
                    let mut drawn = Subpath::new();
                    match upper {
                        'C' => {
                            drawn.push((at(values[0], x), at(values[1], y)));
                            drawn.push((at(values[2], x), at(values[3], y)));
                            (cubic, quad) = (drawn.last().copied(), None);
                        }
                        'S' => {
                            if let Some((cx, cy)) = cubic {
                                drawn.push((2.0 * x - cx, 2.0 * y - cy));
                            }
                            drawn.push((at(values[0], x), at(values[1], y)));
                            (cubic, quad) = (drawn.last().copied(), None);
                        }
                        'Q' => {
                            let control = (at(values[0], x), at(values[1], y));
                            drawn.push(control);
                            (cubic, quad) = (None, Some(control));
                        }
                        'T' => {
                            let control = quad.map(|(cx, cy)| (2.0 * x - cx, 2.0 * y - cy));
                            drawn.extend(control);
                            (cubic, quad) = (None, control);
                        }
                        'A' => {
                            // A curve stays inside the hull of its control points; an arc inside its
                            // ellipse, whose bounds are the corner points added here.
                            if let Some((left, top, right, bottom)) =
                                arc_bounds((x, y), (px, py), values[0], values[1], values[2], values[3] != 0.0, values[4] != 0.0)
                            {
                                drawn.push((left, top));
                                drawn.push((right, bottom));
                            }
                            (cubic, quad) = (None, None);
                        }
                        _ => (cubic, quad) = (None, None),
                    }
                    (x, y) = (px, py);
                    drawn.push((x, y));
                    points.extend(drawn);
                }
            }
        }
    }
    if points.len() > 1 {
        out.push(points);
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

/// The numbers in a command's argument text (`1-1` is two numbers, as SVG writes them).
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
        while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
            i += 1;
        }
        if let Ok(value) = args[start..i].parse() {
            out.push(value);
        } else {
            i = start + 1;
        }
    }
    out
}

/// The drawing's bounds on the grid: left, top, right and bottom.
fn ink_bounds(paths: &[Subpath]) -> (f32, f32, f32, f32) {
    paths
        .iter()
        .flatten()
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
    let bar = paths.iter().find(|p| p.iter().all(|&(_, y)| y < 7.0) && p.iter().any(|&(x, _)| x > 20.0)).expect("the glyph draws the T's crossbar");
    let stem = paths.iter().find(|p| p.len() == 2 && p[0].0 == p[1].0 && (p[1].1 - p[0].1).abs() > 10.0).expect("the glyph draws the T's stem");
    let foot = paths.iter().find(|p| p.len() == 2 && p[0].1 == p[1].1 && p[0].1 > 19.0).expect("the glyph draws the T's foot");
    assert!(stem[0].0 > 12.0, "the T is narrowed and moved right to leave room for the arrow");
    assert!(foot.iter().all(|&(x, _)| x > 12.0), "the foot sits under the stem, clear of the arrow");

    // The arrow: a shaft down the left, ending in a chevron whose middle point is the tip.
    let head = paths.iter().find(|p| p.len() == 3 && p[1].1 > p[0].1 && p[1].1 > p[2].1).expect("the glyph draws a downward chevron as the arrow's head");
    let apex = head[1];
    let shaft = paths
        .iter()
        .find(|p| p.len() == 2 && p[0].0 == p[1].0 && (p[1].0 - apex.0).abs() < 0.01 && (p[1].1 - apex.1).abs() < 0.01)
        .expect("the arrow's shaft ends at its head's tip");
    assert!(shaft[0].1 < apex.1, "the shaft runs down to the tip, so the arrow points down");
    assert!(head.iter().all(|&(x, _)| x < 12.0), "the head stays in the left half, clear of the T");
    assert!(apex.1 > bar.iter().map(|p| p.1).fold(f32::MIN, f32::max), "the arrow points below the crossbar");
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
