//! Window › Shapes and the Custom Shape tool: vector shape presets in groups, placed as shape
//! layers through `shape.create`.
//!
//! Built-in shapes were drawn from scratch for PhotoCraft in a 100 × 100 box with a small path
//! language ([`parse`]): `M x y`, `L x y…`, `C x1 y1 x2 y2 x y…`, `Q x1 y1 x y…`, `Z`, plus `O cx cy r`
//! (a circle) and `!` before `M`/`O` to subtract that subpath (holes). Shapes defined with Edit ›
//! Define Custom Shape are listed at the top level after the last group in the Shapes panel and the Shape picker.

use crate::presets::PresetsExt;
use crate::presets::presets_changed;
use photocraft_doc::vector::{Knot, Path, PathOp, Subpath};
use photocraft_geom::{Affine, Point, Rect};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Group, Named, always, bad, edit_groups, find, group_index, has_doc, req_str, str_param, unique_name};
use crate::commands::CommandSpec;
use crate::vector_cmds::path_json;
use crate::{EngineError, Result, Session};

mod csh;

#[cfg(test)]
#[path = "custom_shape_layer_name_tests.rs"]
mod custom_shape_layer_name_tests;

#[cfg(test)]
#[path = "custom_shape_duplicate_tests.rs"]
mod custom_shape_duplicate_tests;

#[cfg(test)]
#[path = "shapes_indexed_tests.rs"]
mod shapes_indexed_tests;
#[cfg(test)]
#[path = "shapes_name_length_tests.rs"]
mod shapes_name_length_tests;

#[cfg(test)]
#[path = "define_custom_shape_picker_tests.rs"]
mod define_custom_shape_picker_tests;

/// Group holding Edit › Define Custom Shape results (`EditState::custom_shapes`) in [`all_groups`], so lookups by name
/// find them. `shape.presets.list`, the Shape picker and the Shapes panel show them at the top level instead, after
/// the last group, as in Photoshop (#14296, #22432); this group is only the name lookups and `shape.presets.edit`
/// know them by.
pub const CUSTOM_GROUP: &str = "Custom Shapes";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub struct ShapePreset {
    pub name: String,
    pub path: Path,
    /// An imported library's opaque identity; old and locally drawn presets need none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

impl Named for ShapePreset {
    fn name(&self) -> &str {
        &self.name
    }
    fn set_name(&mut self, n: String) {
        self.name = n;
    }
}

fn circle(cx: f64, cy: f64, r: f64) -> Subpath {
    // Four cubic quarter arcs (κ = 0.5523).
    let k = r * 0.552_284_75;
    let knot = |x: f64, y: f64, ix: f64, iy: f64, ox: f64, oy: f64| Knot::smooth(Point::new(x, y), Point::new(ix, iy), Point::new(ox, oy));
    Subpath {
        closed: true,
        op: PathOp::Combine,
        knots: vec![
            knot(cx, cy - r, cx - k, cy - r, cx + k, cy - r),
            knot(cx + r, cy, cx + r, cy - k, cx + r, cy + k),
            knot(cx, cy + r, cx + k, cy + r, cx - k, cy + r),
            knot(cx - r, cy, cx - r, cy + k, cx - r, cy - k),
        ],
    }
}

/// Parse the path language described in the module docs.
pub fn parse(src: &str) -> std::result::Result<Path, String> {
    let toks: Vec<String> = src.replace(',', " ").replace('!', " ! ").split_whitespace().map(str::to_string).collect();
    let mut i = 0;
    let num = |i: &mut usize| -> std::result::Result<f64, String> {
        let v = toks.get(*i).ok_or("unexpected end")?.parse::<f64>().map_err(|_| format!("expected a number at `{}`", toks[*i]))?;
        *i += 1;
        Ok(v)
    };
    let is_num = |i: usize| toks.get(i).is_some_and(|t| t.parse::<f64>().is_ok());
    let mut subs: Vec<Subpath> = Vec::new();
    let mut cur: Option<Subpath> = None;
    let mut op = PathOp::Combine;
    let finish = |cur: &mut Option<Subpath>, subs: &mut Vec<Subpath>, closed: bool| {
        if let Some(mut s) = cur.take() {
            s.closed = closed;
            if closed && s.knots.len() > 1 {
                let (f, l) = (s.knots[0].anchor, s.knots[s.knots.len() - 1].anchor);
                if (f.x - l.x).abs() < 1e-9
                    && (f.y - l.y).abs() < 1e-9
                    && let Some(last) = s.knots.pop()
                {
                    s.knots[0].in_ctrl = last.in_ctrl;
                }
            }
            if !s.knots.is_empty() {
                subs.push(s);
            }
        }
    };
    while i < toks.len() {
        let t = toks[i].clone();
        i += 1;
        match t.as_str() {
            "!" => op = PathOp::Subtract,
            "M" => {
                finish(&mut cur, &mut subs, true);
                let (x, y) = (num(&mut i)?, num(&mut i)?);
                cur = Some(Subpath { closed: true, knots: vec![Knot::corner(x, y)], op });
                op = PathOp::Combine;
            }
            "L" => {
                let s = cur.as_mut().ok_or("L before M")?;
                while is_num(i) {
                    let (x, y) = (num(&mut i)?, num(&mut i)?);
                    s.knots.push(Knot::corner(x, y));
                }
            }
            "C" | "Q" => {
                let s = cur.as_mut().ok_or("curve before M")?;
                while is_num(i) {
                    let last = s.knots.last().ok_or("curve before M")?.anchor;
                    let (c1, c2, p) = if t == "C" {
                        let c1 = Point::new(num(&mut i)?, num(&mut i)?);
                        let c2 = Point::new(num(&mut i)?, num(&mut i)?);
                        (c1, c2, Point::new(num(&mut i)?, num(&mut i)?))
                    } else {
                        let q = Point::new(num(&mut i)?, num(&mut i)?);
                        let p = Point::new(num(&mut i)?, num(&mut i)?);
                        (
                            Point::new(last.x + (q.x - last.x) * 2.0 / 3.0, last.y + (q.y - last.y) * 2.0 / 3.0),
                            Point::new(p.x + (q.x - p.x) * 2.0 / 3.0, p.y + (q.y - p.y) * 2.0 / 3.0),
                            p,
                        )
                    };
                    if let Some(k) = s.knots.last_mut() {
                        k.out_ctrl = c1;
                    }
                    s.knots.push(Knot { anchor: p, in_ctrl: c2, out_ctrl: p, smooth: false });
                }
            }
            "Z" => finish(&mut cur, &mut subs, true),
            "O" => {
                finish(&mut cur, &mut subs, true);
                let mut c = circle(num(&mut i)?, num(&mut i)?, num(&mut i)?);
                c.op = op;
                op = PathOp::Combine;
                subs.push(c);
            }
            o => return Err(format!("unknown command `{o}`")),
        }
    }
    finish(&mut cur, &mut subs, true);
    if subs.is_empty() {
        return Err("empty path".into());
    }
    Ok(Path::new(subs))
}

/// Star / burst polygon with `n` points in the 100 box (`ratio` = inner / outer radius).
fn star(n: usize, ratio: f64, rot: f64) -> String {
    let mut s = String::new();
    for k in 0..2 * n {
        let r = if k % 2 == 0 { 50.0 } else { 50.0 * ratio };
        let a = rot + std::f64::consts::PI * k as f64 / n as f64 - std::f64::consts::FRAC_PI_2;
        s += &format!("{} {:.3} {:.3} ", if k == 0 { "M" } else { "L" }, 50.0 + r * a.cos(), 50.0 + r * a.sin());
    }
    s + "Z"
}

fn sun() -> String {
    let mut s = "O 50 50 22 ".to_string();
    for k in 0..12 {
        let a = std::f64::consts::TAU * k as f64 / 12.0;
        let p = |r: f64, da: f64| (50.0 + r * (a + da).cos(), 50.0 + r * (a + da).sin());
        let (b1, b2, tip) = (p(28.0, -0.12), p(28.0, 0.12), p(50.0, 0.0));
        s += &format!("M {:.3} {:.3} L {:.3} {:.3} L {:.3} {:.3} Z ", b1.0, b1.1, tip.0, tip.1, b2.0, b2.1);
    }
    s
}

fn flower() -> String {
    let mut s = String::new();
    for k in 0..6 {
        let a = std::f64::consts::TAU * k as f64 / 6.0 - std::f64::consts::FRAC_PI_2;
        s += &format!("O {:.3} {:.3} 18 ", 50.0 + 30.0 * a.cos(), 50.0 + 30.0 * a.sin());
    }
    s + "O 50 50 20 ! O 50 50 9"
}

fn shout() -> String {
    // A jagged burst stretched into a bubble, with a tail.
    let mut s = String::new();
    let n = 14;
    for k in 0..2 * n {
        let r = if k % 2 == 0 { 1.0 } else { 0.78 };
        let a = std::f64::consts::PI * k as f64 / n as f64;
        s += &format!("{} {:.3} {:.3} ", if k == 0 { "M" } else { "L" }, 50.0 + 50.0 * r * a.cos(), 40.0 + 40.0 * r * a.sin());
    }
    s + "Z M 30 70 L 14 100 L 46 74 Z"
}

/// Built-in groups (our own drawings).
pub fn builtin() -> Vec<Group<ShapePreset>> {
    let mk = |list: Vec<(&str, String)>| -> Vec<ShapePreset> {
        list.into_iter().filter_map(|(n, src)| parse(&src).ok().map(|path| ShapePreset { name: n.into(), path, id: None })).collect()
    };
    let s = |x: &str| x.to_string();
    vec![
        Group::new(
            "Symbols",
            mk(vec![
                ("Heart", s("M 50 92 C 20 70 0 52 0 30 C 0 12 14 0 28 0 C 40 0 47 8 50 16 C 53 8 60 0 72 0 C 86 0 100 12 100 30 C 100 52 80 70 50 92 Z")),
                ("Star", star(5, 0.4, 0.0)),
                ("Six-Point Star", star(6, 0.55, 0.0)),
                ("Burst", star(16, 0.72, 0.0)),
                ("Check Mark", s("M 5 55 L 20 40 L 38 58 L 82 12 L 97 27 L 38 88 Z")),
                ("Cross", s("M 20 5 L 50 35 L 80 5 L 95 20 L 65 50 L 95 80 L 80 95 L 50 65 L 20 95 L 5 80 L 35 50 L 5 20 Z")),
                ("Plus", s("M 38 0 L 62 0 L 62 38 L 100 38 L 100 62 L 62 62 L 62 100 L 38 100 L 38 62 L 0 62 L 0 38 L 38 38 Z")),
                ("Ring", s("O 50 50 50 ! O 50 50 32")),
                ("Lightning", s("M 58 0 L 18 56 L 44 56 L 34 100 L 82 38 L 55 38 L 70 0 Z")),
                ("Diamond", s("M 50 0 L 90 50 L 50 100 L 10 50 Z")),
            ]),
        ),
        Group::new(
            "Arrows",
            mk(vec![
                ("Arrow Right", s("M 0 35 L 55 35 L 55 15 L 100 50 L 55 85 L 55 65 L 0 65 Z")),
                ("Arrow Left", s("M 100 35 L 45 35 L 45 15 L 0 50 L 45 85 L 45 65 L 100 65 Z")),
                ("Arrow Up", s("M 35 100 L 35 45 L 15 45 L 50 0 L 85 45 L 65 45 L 65 100 Z")),
                ("Arrow Down", s("M 35 0 L 35 55 L 15 55 L 50 100 L 85 55 L 65 55 L 65 0 Z")),
                ("Double Arrow", s("M 0 50 L 25 20 L 25 38 L 75 38 L 75 20 L 100 50 L 75 80 L 75 62 L 25 62 L 25 80 Z")),
                ("Chevron", s("M 10 0 L 45 0 L 95 50 L 45 100 L 10 100 L 60 50 Z")),
                ("Curved Arrow", s("M 8 92 C 8 45 35 22 68 22 L 68 4 L 98 34 L 68 64 L 68 44 C 48 44 30 58 30 92 Z")),
            ]),
        ),
        Group::new(
            "Speech Bubbles",
            mk(vec![
                (
                    "Speech Bubble",
                    s(
                        "M 15 5 L 85 5 C 93 5 100 12 100 20 L 100 60 C 100 68 93 75 85 75 L 45 75 L 20 98 L 25 75 L 15 75 C 7 75 0 68 0 60 L 0 20 C 0 12 7 5 15 5 Z",
                    ),
                ),
                ("Round Bubble", s("M 50 5 C 78 5 100 22 100 42 C 100 62 78 79 50 79 C 44 79 38 78 33 77 L 12 95 L 18 72 C 7 65 0 54 0 42 C 0 22 22 5 50 5 Z")),
                ("Thought Bubble", s("M 50 5 C 78 5 100 20 100 38 C 100 56 78 71 50 71 C 22 71 0 56 0 38 C 0 20 22 5 50 5 Z O 22 82 8 O 9 95 5")),
                ("Shout Bubble", shout()),
            ]),
        ),
        Group::new(
            "Nature",
            mk(vec![
                (
                    "Leaf",
                    s(
                        "M 50 0 C 80 20 95 50 80 75 C 72 88 60 92 53 92 L 53 100 L 47 100 L 47 92 C 40 92 28 88 20 75 C 5 50 20 20 50 0 Z ! M 48.5 22 L 51.5 22 L 51.5 88 L 48.5 88 Z",
                    ),
                ),
                ("Sun", sun()),
                // The circle `45 50 45` without the circle `66 40 38`, as one outline: a subtracted circle that
                // reaches past the first would count in the box the shape is fitted by.
                (
                    "Crescent Moon",
                    s(
                        "M 83.110 73.930 C 74.877 87.042 60.482 95 45 95 C 20.147 95 0 74.853 0 50 C 0 25.147 20.147 5 45 5 C 46.819 5 48.637 5.110 50.443 5.330 C 36.787 11.458 28 25.032 28 40 C 28 60.987 45.013 78 66 78 C 71.943 78 77.803 76.606 83.110 73.930 Z",
                    ),
                ),
                (
                    "Cloud",
                    s("M 25 80 C 10 80 0 70 0 58 C 0 46 10 37 22 37 C 24 20 38 10 54 10 C 70 10 82 20 85 34 C 95 35 100 45 100 57 C 100 70 90 80 78 80 Z"),
                ),
                ("Raindrop", s("M 50 0 C 60 25 85 45 85 68 C 85 87 69 100 50 100 C 31 100 15 87 15 68 C 15 45 40 25 50 0 Z")),
                ("Flower", flower()),
                ("Tree", s("M 50 0 L 85 45 L 68 45 L 92 75 L 56 75 L 56 100 L 44 100 L 44 75 L 8 75 L 32 45 L 15 45 Z")),
            ]),
        ),
        Group::new(
            "Animals",
            mk(vec![
                ("Fish", s("M 0 50 C 15 25 45 15 70 32 L 96 12 L 88 50 L 96 88 L 70 68 C 45 85 15 75 0 50 Z ! O 20 45 4")),
                ("Cat", s("M 15 10 L 35 30 C 45 27 55 27 65 30 L 85 10 L 88 50 C 92 75 72 95 50 95 C 28 95 8 75 12 50 Z ! O 36 58 6 ! O 64 58 6")),
                ("Bird", s("M 0 40 C 15 30 35 32 50 50 C 65 32 85 30 100 40 C 85 40 65 48 50 70 C 35 48 15 40 0 40 Z")),
                (
                    "Butterfly",
                    s(
                        "M 50 30 C 40 5 5 0 5 25 C 5 45 30 50 45 50 C 25 55 10 75 25 90 C 38 100 48 80 50 65 C 52 80 62 100 75 90 C 90 75 75 55 55 50 C 70 50 95 45 95 25 C 95 0 60 5 50 30 Z",
                    ),
                ),
                (
                    "Paw Print",
                    s(
                        "M 50 50 C 68 50 82 66 82 80 C 82 92 70 96 60 94 C 55 93 52 91 50 91 C 48 91 45 93 40 94 C 30 96 18 92 18 80 C 18 66 32 50 50 50 Z O 18 42 10 O 37 22 11 O 63 22 11 O 82 42 10",
                    ),
                ),
                ("Rabbit", s("O 50 72 26 M 34 52 C 22 30 24 2 34 2 C 44 2 46 30 44 50 Z M 66 52 C 78 30 76 2 66 2 C 56 2 54 30 56 50 Z")),
            ]),
        ),
        Group::new(
            "Geometry",
            mk(vec![
                ("Pentagon", s("M 50 2 L 98 37 80 94 20 94 2 37 Z")),
                ("Hexagon", s("M 25 7 L 75 7 100 50 75 93 25 93 0 50 Z")),
                ("Octagon", s("M 30 2 L 70 2 98 30 98 70 70 98 30 98 2 70 2 30 Z")),
                ("Trapezoid", s("M 23 14 L 77 14 100 86 0 86 Z")),
                ("Parallelogram", s("M 28 14 L 100 14 72 86 0 86 Z")),
                ("Right Triangle", s("M 4 4 L 96 96 4 96 Z")),
                ("Semicircle", s("M 0 75 C 0 47.386 22.386 25 50 25 C 77.614 25 100 47.386 100 75 Z")),
                ("Quarter Circle", s("M 4 4 C 55 4 96 45 96 96 L 4 96 Z")),
                ("Arch", s("M 8 96 L 8 46 C 8 23 27 4 50 4 C 73 4 92 23 92 46 L 92 96 72 96 72 46 C 72 17 28 17 28 46 L 28 96 Z")),
                ("Hourglass", s("M 12 4 L 88 4 88 17 60 50 88 83 88 96 12 96 12 83 40 50 12 17 Z")),
            ]),
        ),
        Group::new(
            "Badges and Banners",
            mk(vec![
                ("Shield", s("M 50 2 Q 70 15 92 15 C 92 63 84 81 50 99 C 16 81 8 63 8 15 Q 30 15 50 2 Z")),
                ("Bookmark", s("M 17 2 L 83 2 83 98 50 76 17 98 Z")),
                ("Pennant", s("M 6 3 L 16 3 98 32 16 61 16 97 6 97 Z")),
                ("Ribbon Banner", s("M 0 22 L 100 22 83 50 100 78 0 78 17 50 Z")),
                ("Price Tag", s("M 4 4 L 49 4 98 53 53 98 4 49 Z ! O 24 24 8")),
                (
                    "Ticket",
                    s(
                        "M 2 18 L 98 18 98 39 C 82 39 82 61 98 61 L 98 82 2 82 2 61 C 18 61 18 39 2 39 Z ! M 64 26 L 71 26 71 40 64 40 Z ! M 64 46 L 71 46 71 54 64 54 Z ! M 64 60 L 71 60 71 74 64 74 Z",
                    ),
                ),
                ("Medal", s("M 25 52 L 10 96 30 87 40 99 50 66 60 99 70 87 90 96 75 52 Z O 50 36 34 ! O 50 36 21")),
                ("Crown", s("M 2 20 L 27 41 50 6 73 41 98 20 86 74 14 74 Z M 15 81 L 85 81 85 93 15 93 Z")),
                ("Hanging Sign", s("M 45 5 L 55 5 91 39 98 39 98 94 2 94 2 39 9 39 Z ! M 50 17 L 27 39 73 39 Z")),
                ("Label", s("M 0 50 L 19 20 81 20 100 50 81 80 19 80 Z")),
            ]),
        ),
        Group::new(
            "Interface",
            mk(vec![
                ("Home", s("M 1 46 L 50 3 99 46 85 46 85 95 61 95 61 61 39 61 39 95 15 95 15 46 Z")),
                ("Map Pin", s("M 50 99 C 41 87 12 59 12 39 C 12 18 29 1 50 1 C 71 1 88 18 88 39 C 88 59 59 87 50 99 Z ! O 50 39 15")),
                ("Search", s("M 54 65 L 65 54 99 88 88 99 Z O 38 38 36 ! O 38 38 23")),
                ("Lock", s("M 12 41 L 22 41 22 30 C 22 0 78 0 78 30 L 78 41 88 41 88 96 12 96 Z ! M 35 41 L 65 41 65 30 C 65 14 35 14 35 30 Z ! O 50 66 9")),
                ("Profile", s("O 50 26 23 M 6 95 C 6 68 28 54 50 54 C 72 54 94 68 94 95 Z")),
                ("Envelope", s("M 2 22 L 50 57 98 22 98 85 2 85 Z M 6 15 L 94 15 50 47 Z")),
                ("Folder", s("M 2 13 L 40 13 52 26 98 26 98 87 2 87 Z")),
                (
                    "Trash Can",
                    s(
                        "M 8 14 L 35 14 35 4 65 4 65 14 92 14 92 26 8 26 Z M 16 33 L 84 33 78 97 22 97 Z ! M 34 44 L 44 44 44 84 34 84 Z ! M 56 44 L 66 44 66 84 56 84 Z",
                    ),
                ),
                ("Menu", s("M 4 12 L 96 12 96 30 4 30 Z M 4 41 L 96 41 96 59 4 59 Z M 4 70 L 96 70 96 88 4 88 Z")),
                ("Cursor", s("M 9 2 L 91 51 56 58 76 91 60 99 40 66 19 94 Z")),
            ]),
        ),
        Group::new(
            "Media",
            mk(vec![
                ("Play", s("M 16 3 L 96 50 16 97 Z")),
                ("Pause", s("M 13 7 L 41 7 41 93 13 93 Z M 59 7 L 87 7 87 93 59 93 Z")),
                ("Fast Forward", s("M 2 13 L 50 46 50 13 100 50 50 87 50 54 2 87 Z")),
                ("Rewind", s("M 98 13 L 50 46 50 13 0 50 50 87 50 54 98 87 Z")),
                ("Music Note", s("M 30 17 L 88 3 88 71 76 71 76 26 42 34 42 82 30 82 Z O 25 82 17 O 71 71 17")),
                ("Camera", s("M 2 25 L 24 25 33 11 67 11 76 25 98 25 98 89 2 89 Z ! O 50 56 24 O 50 56 14")),
                ("Video Camera", s("M 2 19 L 62 19 62 81 2 81 Z M 70 36 L 98 19 98 81 70 64 Z")),
                ("Headphones", s("M 3 54 C 3 26 23 5 50 5 C 77 5 97 26 97 54 L 97 93 69 93 69 51 84 51 C 82 7 18 7 16 51 L 31 51 31 93 3 93 Z")),
                ("Speaker", s("M 4 33 L 25 33 59 7 59 93 25 67 4 67 Z M 72 23 Q 96 50 72 77 L 81 86 Q 115 50 81 14 Z")),
                (
                    "Equalizer",
                    s(
                        "M 2 33 L 16 33 16 67 2 67 Z M 23 14 L 37 14 37 86 23 86 Z M 43 24 L 57 24 57 76 43 76 Z M 63 2 L 77 2 77 98 63 98 Z M 84 37 L 98 37 98 63 84 63 Z",
                    ),
                ),
            ]),
        ),
        Group::new(
            "Outdoors",
            mk(vec![
                ("Mountain Range", s("M 0 91 L 36 9 60 59 74 30 100 91 Z ! M 36 34 L 24 61 36 55 49 61 Z")),
                ("Tent", s("M 2 91 L 45 18 39 8 47 3 50 9 53 3 61 8 55 18 98 91 67 91 50 49 33 91 Z")),
                (
                    "Lighthouse",
                    s(
                        "M 50 2 L 76 21 24 21 Z M 32 27 L 68 27 68 45 76 45 76 53 69 53 78 87 88 87 88 97 12 97 12 87 22 87 31 53 24 53 24 45 32 45 Z ! M 43 33 L 57 33 57 45 43 45 Z ! M 38 62 L 62 62 65 73 35 73 Z",
                    ),
                ),
                (
                    "Flame",
                    s(
                        "M 42 2 Q 74 21 67 51 Q 80 44 80 32 C 99 65 83 93 59 98 Q 72 80 48 58 Q 51 71 40 79 Q 33 86 40 98 C 9 87 5 60 23 35 L 30 51 Q 49 32 42 2 Z",
                    ),
                ),
                ("Sailboat", s("M 2 72 L 98 72 80 93 20 93 Z M 45 4 L 45 64 5 64 Z M 53 14 L 92 64 53 64 Z")),
                (
                    "Cactus",
                    s(
                        "M 39 98 L 39 68 Q 6 68 6 40 L 6 31 Q 6 14 23 24 L 23 40 Q 23 51 39 51 L 39 15 C 39 0 61 0 61 15 L 61 62 Q 77 62 77 51 L 77 42 C 77 31 94 31 94 42 L 94 51 Q 94 79 61 79 L 61 98 Z",
                    ),
                ),
                (
                    "Umbrella",
                    s(
                        "M 2 53 Q 6 13 45 11 L 45 2 55 2 55 11 Q 94 13 98 53 Q 76 43 55 53 L 55 80 C 55 104 20 104 20 80 L 31 80 C 31 90 44 90 44 80 L 44 53 Q 23 43 2 53 Z",
                    ),
                ),
                ("Compass", s("M 50 0 L 62 38 100 50 62 62 50 100 38 62 0 50 38 38 Z ! O 50 50 8")),
                ("Mushroom", s("M 2 54 C 2 27 24 5 50 5 C 76 5 98 27 98 54 Z ! O 30 34 8 ! O 54 21 7 ! O 72 39 9 M 36 61 L 64 61 72 95 28 95 Z")),
                ("Rainbow", s("M 1 75 C 1 10 99 10 99 75 L 87 75 C 87 26 13 26 13 75 Z M 20 75 C 20 35 80 35 80 75 L 68 75 C 68 51 32 51 32 75 Z")),
            ]),
        ),
        Group::new(
            "Games",
            mk(vec![
                ("Spade", s("M 50 1 C 39 17 5 36 5 56 C 5 80 29 87 44 71 L 33 98 67 98 56 71 C 71 87 95 80 95 56 C 95 36 61 17 50 1 Z")),
                ("Club", s("O 50 26 24 O 26 57 24 O 74 57 24 M 44 40 L 56 40 56 76 67 98 33 98 44 76 Z")),
                ("Dice", s("M 5 5 L 95 5 95 95 5 95 Z ! O 25 25 9 ! O 75 25 9 ! O 50 50 9 ! O 25 75 9 ! O 75 75 9")),
                ("Chess Pawn", s("O 50 23 21 M 35 38 L 65 38 71 49 61 49 Q 61 65 79 80 L 21 80 Q 39 65 39 49 L 29 49 Z M 16 86 L 84 86 84 98 16 98 Z")),
                (
                    "Chess Rook",
                    s("M 12 5 L 29 5 29 20 42 20 42 5 58 5 58 20 71 20 71 5 88 5 88 35 72 45 77 79 23 79 28 45 12 35 Z M 14 85 L 86 85 86 97 14 97 Z"),
                ),
                ("Sword", s("M 50 1 L 57 12 61 58 83 58 83 69 57 69 57 85 62 85 62 97 38 97 38 85 43 85 43 69 17 69 17 58 39 58 43 12 Z")),
                ("Gem", s("M 0 36 L 21 11 79 11 100 36 50 94 Z ! M 22 36 L 32 21 45 21 35 36 Z")),
                (
                    "Puzzle Piece",
                    s(
                        "M 5 25 L 35 25 C 18 0 68 0 51 25 L 76 25 76 50 C 100 33 100 83 76 66 L 76 95 51 95 C 68 70 18 70 35 95 L 5 95 5 66 C 30 83 30 33 5 50 Z",
                    ),
                ),
                ("Target", s("O 50 50 49 ! O 50 50 38 O 50 50 30 ! O 50 50 19 O 50 50 11")),
                (
                    "Trophy",
                    s(
                        "M 22 5 L 78 5 78 14 99 14 Q 99 53 70 54 Q 66 64 57 67 L 57 82 76 82 76 96 24 96 24 82 43 82 43 67 Q 34 64 30 54 Q 1 53 1 14 L 22 14 Z ! M 11 24 Q 14 40 26 43 L 22 24 Z ! M 89 24 Q 86 40 74 43 L 78 24 Z",
                    ),
                ),
            ]),
        ),
    ]
}

/// Edit › Define Custom Shape results, in the order defined.
pub fn custom_shapes(s: &Session) -> Vec<ShapePreset> {
    s.edit_state.custom_shapes.iter().map(|c| ShapePreset { name: c.name.clone(), path: c.path.clone(), id: None }).collect()
}

/// Whether there are defined custom shapes, so [`all_groups`] ends with their [`CUSTOM_GROUP`] group.
pub fn has_custom_shapes(s: &Session) -> bool {
    !s.edit_state.custom_shapes.is_empty()
}

/// Every shape a name lookup finds: the preset groups plus the Define Custom Shape results as a trailing
/// [`CUSTOM_GROUP`] group.
pub fn all_groups(s: &Session) -> Vec<Group<ShapePreset>> {
    let mut g = s.presets().shapes.clone();
    let custom = custom_shapes(s);
    if !custom.is_empty() {
        g.push(Group::new(CUSTOM_GROUP, custom));
    }
    g
}

fn lookup(s: &Session, name: &str, group: Option<&str>, cmd: &str) -> Result<ShapePreset> {
    let groups = all_groups(s);
    let (gi, ii) = find(&groups, name, group).ok_or_else(|| bad(cmd, format!("no shape \"{name}\" (see shape.presets.list)")))?;
    Ok(groups[gi].items[ii].clone())
}

/// The `preset` param as given: Define Custom Shape keeps a name's leading and trailing spaces, so a name is not
/// trimmed (#14291). `None` when it is missing or blank.
fn preset_name(p: &Value) -> Option<&str> {
    p.get("preset").and_then(Value::as_str).filter(|n| !n.trim().is_empty())
}

/// The `group` param of a shape lookup in `groups` (as [`all_groups`] lists them): as given when a group has exactly
/// that name (a saved or migrated library can have both `Set` and ` Set `), else trimmed. `None` when it is missing or
/// blank.
fn group_param<'a>(groups: &[Group<ShapePreset>], p: &'a Value) -> Option<&'a str> {
    let exact = p.get("group").and_then(Value::as_str).filter(|g| !g.trim().is_empty() && groups.iter().any(|x| x.name == *g));
    exact.or_else(|| str_param(p, "group"))
}

/// The groups of `groups` (as [`all_groups`] lists them) that a `group` name and a `position` count through, in order:
/// every group of that name. For [`CUSTOM_GROUP`] with `has_custom` (there are defined custom shapes, so the last group
/// is theirs) that last group comes first, so their positions are their indexes in `shape.presets.list`'s top-level
/// `shapes` also when a library group has the same name (CSH import, Migrate Presets, a saved library, a new preset or
/// a move into a group of that name). Without defined custom shapes, library groups of that name count in list order.
fn named_groups(groups: &[Group<ShapePreset>], group: &str, has_custom: bool) -> Vec<usize> {
    let mut named: Vec<usize> = groups.iter().enumerate().filter(|(_, g)| g.name == group).map(|(gi, _)| gi).collect();
    if has_custom
        && group == CUSTOM_GROUP
        && let Some(last) = named.pop()
    {
        named.insert(0, last);
    }
    named
}

/// The shape at `position` of `group` in `groups` (as [`all_groups`] lists them): (group index, index in the group).
/// The position counts through every group of that name ([`named_groups`]), so two groups of one name never share a
/// position (#14291). `has_custom`: `groups` ends with the defined custom shapes ([`has_custom_shapes`]).
pub fn shape_at_position(groups: &[Group<ShapePreset>], group: &str, position: usize, has_custom: bool) -> Option<(usize, usize)> {
    let mut left = position;
    for gi in named_groups(groups, group, has_custom) {
        let len = groups.get(gi)?.items.len();
        if left < len {
            return Some((gi, left));
        }
        left -= len;
    }
    None
}

/// The position of the shape at (group index `gi`, index `ii`) of `groups` (as [`all_groups`] lists them) in its
/// group's name: the inverse of [`shape_at_position`] (same `has_custom`).
pub fn shape_position(groups: &[Group<ShapePreset>], gi: usize, ii: usize, has_custom: bool) -> Option<usize> {
    let name = &groups.get(gi)?.name;
    let mut before = 0usize;
    for g in named_groups(groups, name, has_custom) {
        if g == gi {
            return before.checked_add(ii);
        }
        before = before.checked_add(groups.get(g)?.items.len())?;
    }
    None
}

/// The shape `p` names, as (group index, index in the group) of [`all_groups`]: `position` in `group` when given (two
/// custom shapes can share a name, #14291), else the first shape named `preset` (in `group` when given). With both,
/// `preset` must be the name at `position`, so a position that went stale is refused rather than another shape used.
/// `None` without `position` or `preset`.
fn locate(s: &Session, p: &Value, cmd: &str) -> Result<Option<(usize, usize)>> {
    let groups = all_groups(s);
    let has_custom = has_custom_shapes(s);
    let name = preset_name(p);
    let Some(position) = p.get("position") else {
        let Some(name) = name else { return Ok(None) };
        let found = match group_param(&groups, p) {
            Some(group) => {
                let named = named_groups(&groups, group, has_custom);
                // The name as given in every group of that name, then the trimmed name.
                let first = |name: &str| named.iter().find_map(|&gi| Some((gi, groups.get(gi)?.items.iter().position(|i| i.name == name)?)));
                first(name).or_else(|| first(name.trim()))
            }
            None => find(&groups, name, None).or_else(|| find(&groups, name.trim(), None)),
        };
        return found.map(Some).ok_or_else(|| bad(cmd, format!("no shape \"{name}\" (see shape.presets.list)")));
    };
    let position = position.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad(cmd, "`position` must be a whole number from 0"))?;
    let group = group_param(&groups, p).ok_or_else(|| bad(cmd, "`position` needs the shape's `group`"))?;
    if !groups.iter().any(|g| g.name == group) {
        return Err(bad(cmd, format!("no shape group \"{group}\" (see shape.presets.list)")));
    }
    let (gi, ii) = shape_at_position(&groups, group, position, has_custom).ok_or_else(|| bad(cmd, format!("group \"{group}\" has no shape {position}")))?;
    let shape = groups.get(gi).and_then(|g| g.items.get(ii)).ok_or_else(|| bad(cmd, format!("group \"{group}\" has no shape {position}")))?;
    if let Some(name) = name.filter(|n| *n != shape.name) {
        return Err(bad(cmd, format!("shape {position} of \"{group}\" is \"{}\", not \"{name}\"", shape.name)));
    }
    Ok(Some((gi, ii)))
}

/// IDs select the actual installed asset. A missing ID never falls through to a colliding name.
pub(crate) fn filter_path(s: &Session, p: &Value) -> Result<Path> {
    const CMD: &str = "filter.blur.shapeBlur";
    if let Some(value) = p.get("shapeId") {
        let id = value.as_str().filter(|id| !id.is_empty()).ok_or_else(|| bad(CMD, "shapeId must be a nonempty string"))?;
        let mut matches = s.presets().shapes.iter().flat_map(|g| &g.items).filter(|shape| shape.id.as_deref() == Some(id));
        let found = matches.next().ok_or_else(|| bad(CMD, format!("no installed shape with id \"{id}\"")))?;
        // Reimporting an unchanged library adds another display name for the same asset.
        // Different geometry under one ID is ambiguous and must not pick the first match.
        if matches.any(|shape| shape.path != found.path) {
            return Err(bad(CMD, format!("different installed shapes have id \"{id}\"")));
        }
        return Ok(found.path.clone());
    }
    let name = p.get("shapeName").and_then(Value::as_str).ok_or_else(|| bad(CMD, "a custom shape needs shapeId or shapeName"))?;
    Ok(lookup(s, name, None, CMD)?.path)
}

/// Coverage (0..1) of `path` fitted into a `size`² swatch with a small margin.
pub fn thumbnail(path: &Path, size: u32) -> Vec<f32> {
    let size = size.clamp(4, 512);
    let m = (size as f64 * 0.08).max(1.0);
    let fitted = fit(path, [m, m, size as f64 - 2.0 * m, size as f64 - 2.0 * m], true);
    photocraft_vector::path_coverage(&fitted, Rect::new(0, 0, size as i32, size as i32))
}

/// Map `path` (its control bounds) onto `rect` = [x, y, w, h]; `keep` preserves the aspect ratio
/// (centred in the rect).
pub fn fit(path: &Path, rect: [f64; 4], keep: bool) -> Path {
    let Some((x0, y0, x1, y1)) = path.control_bounds() else { return path.clone() };
    let (bw, bh) = ((x1 - x0).max(1e-9), (y1 - y0).max(1e-9));
    let (mut sx, mut sy) = (rect[2] / bw, rect[3] / bh);
    let (mut ox, mut oy) = (rect[0], rect[1]);
    if keep {
        let k = sx.min(sy);
        ox += (rect[2] - bw * k) / 2.0;
        oy += (rect[3] - bh * k) / 2.0;
        (sx, sy) = (k, k);
    }
    path.transform(&Affine { m: [sx, 0.0, 0.0, sy, ox - x0 * sx, oy - y0 * sy] })
}

fn list(s: &mut Session, _: &Value) -> Result<Value> {
    let item = |i: &ShapePreset| {
        let mut item = json!({"name": i.name, "subpaths": i.path.subpaths.len()});
        if let Some(id) = &i.id {
            item["id"] = json!(id);
        }
        item
    };
    let groups: Vec<Value> = s.presets().shapes.iter().map(|g| json!({"name": g.name, "shapes": g.items.iter().map(item).collect::<Vec<_>>()})).collect();
    // Define Custom Shape results sit at the top level, after the last group, in the order defined (#14296).
    let custom: Vec<Value> = s.edit_state.custom_shapes.iter().map(|c| json!({"name": c.name, "subpaths": c.path.subpaths.len()})).collect();
    Ok(json!({"groups": groups, "shapes": custom}))
}

// Admission runs before dispatch drops a floating selection. Refusing only in place would
// already have committed the moved pixels and added a History step (#31960).
fn can_place(s: &Session) -> std::result::Result<(), String> {
    has_doc(s)?;
    if s.active().is_some_and(|st| st.doc.mode == photocraft_color::ColorMode::Indexed) {
        return Err("cannot add a shape layer in Indexed Color mode".into());
    }
    Ok(())
}

fn place(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "shape.presets.place";
    can_place(s).map_err(|why| bad(CMD, why))?;
    let (gi, ii) = locate(s, p, CMD)?.ok_or_else(|| bad(CMD, "missing `preset` (or `group` and `position`)"))?;
    let shape = all_groups(s).swap_remove(gi).items.swap_remove(ii);
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let (w, h) = (d.doc.size.width as f64, d.doc.size.height as f64);
    let keep = p.get("keepAspect").and_then(Value::as_bool).unwrap_or(true);
    let rect = match p.get("rect").and_then(Value::as_array) {
        Some(a) if a.len() == 4 => {
            let v: Vec<f64> = a.iter().map(|x| x.as_f64().unwrap_or(0.0)).collect();
            // Negative sizes (dragging up/left) flip into a positive rect.
            let (x, wd) = if v[2] < 0.0 { (v[0] + v[2], -v[2]) } else { (v[0], v[2]) };
            let (y, hd) = if v[3] < 0.0 { (v[1] + v[3], -v[3]) } else { (v[1], v[3]) };
            if wd < 1.0 || hd < 1.0 {
                return Err(bad(CMD, "the shape rect is empty"));
            }
            [x, y, wd, hd]
        }
        _ => {
            let side = w.min(h) * 0.5;
            [(w - side) / 2.0, (h - side) / 2.0, side, side]
        }
    };
    let mut path = fit(&shape.path, rect, keep);
    // A lone Join is the preset's whole outline. It has no preceding contour to join, so when
    // adding the preset as a component, let shape.create apply the requested operation to it.
    if p.get("addTo").and_then(Value::as_u64).is_some()
        && let [contour] = path.subpaths.as_mut_slice()
        && contour.op == PathOp::Join
    {
        contour.op = PathOp::Combine;
    }
    // Layers are numbered per shape (Heart 1, Heart 2, Star 1), as Rectangle N / Ellipse N are.
    // A preset name already ending in a number is used as is: that case wasn't measured.
    let name = match str_param(p, "name") {
        Some(n) => n.to_string(),
        None if shape.name.rsplit_once(' ').is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) => shape.name.clone(),
        None => d.doc.next_layer_name(&shape.name),
    };
    let mut q = json!({"kind": "path", "path": path_json(&path), "name": name});
    for k in ["fill", "stroke", "useAlignedRendering", "addTo", "op", "historyName"] {
        if let Some(v) = p.get(k) {
            q[k] = v.clone();
        }
    }
    let mut r = super::call(s, "shape.create", q)?;
    r["preset"] = json!(shape.name);
    Ok(r)
}

fn new_preset(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "shape.presets.new";
    let id = match p.get("id") {
        None | Some(Value::Null) => None,
        Some(Value::String(id)) if !id.is_empty() => Some(id.clone()),
        _ => return Err(bad(CMD, "id must be a nonempty string")),
    };
    if id.as_deref().is_some_and(|id| s.presets().shapes.iter().flat_map(|g| &g.items).any(|shape| shape.id.as_deref() == Some(id))) {
        return Err(bad(CMD, "a shape with this id is already installed"));
    }
    let path = match p.get("path") {
        Some(v @ Value::Object(_)) => crate::vector_cmds::parse_path(v).map_err(|e| bad(CMD, e))?,
        Some(Value::String(src)) if src.trim_start().starts_with(['M', 'O', '!']) => parse(src).map_err(|e| bad(CMD, e))?,
        other => {
            let d = s.active().ok_or_else(|| bad(CMD, "no document (pass `path`)"))?;
            crate::edit_menu_cmds::current_path(&d.doc, d.active_layer, other.and_then(Value::as_str))
                .ok_or_else(|| bad(CMD, "select a path or shape layer first"))?
        }
    };
    if path.is_empty() {
        return Err(bad(CMD, "the path is empty"));
    }
    // Normalise into the 100 box so thumbnails and placing don't depend on where it was drawn.
    let path = fit(&path, [0.0, 0.0, 100.0, 100.0], true);
    let name = unique_name(&s.presets().shapes, str_param(p, "name").unwrap_or("Shape"));
    let gi = group_index(&mut s.presets_mut().shapes, str_param(p, "group"));
    let group = s.presets().shapes[gi].name.clone();
    s.presets_mut().shapes[gi].items.push(ShapePreset { name: name.clone(), path, id });
    presets_changed(s);
    Ok(json!({"name": name, "group": group}))
}

/// `name` cut to the length Define Custom Shape stores, never inside a character; `None` when it is short enough.
fn cut_name(name: &str) -> Option<&str> {
    name.char_indices().nth(crate::edit_menu_cmds::MAX_SHAPE_NAME).and_then(|(end, _)| name.get(..end))
}

fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "shape.presets.edit";
    let action = req_str(p, "action", CMD)?.to_string();
    // A renamed shape's name is cut where Define Custom Shape cuts it, before anything looks at it (#31963).
    let cut = (action == "rename").then(|| str_param(p, "name").and_then(cut_name)).flatten().map(|name| {
        let mut cut = p.clone();
        cut["name"] = json!(name);
        cut
    });
    let p = cut.as_ref().unwrap_or(p);
    // Define Custom Shape results live in the edit state; rename/delete them there. They are the last group of
    // `all_groups`, and may share a name, so a `position` picks one of them (#14291); a name alone is the first. A
    // `position` picks a preset of a group the same way: a preset can share its name with a custom shape, or with a
    // preset of another group (`shape.presets.reset` with `append`).
    let stored = s.presets().shapes.len();
    // A list of names to delete from a padded `group` a library group has exactly: each name must be in that group
    // (all or nothing), or the presets' edit would trim the group and delete from the other one.
    if action == "delete"
        && p.get("position").is_none()
        && let Some(Value::Array(names)) = p.get("preset")
        && p.get("group").and_then(Value::as_str).is_some_and(|g| g != g.trim() && s.presets().shapes.iter().any(|x| x.name == g))
    {
        let mut found = Vec::new();
        for name in names.iter().filter_map(Value::as_str) {
            let mut one = p.clone();
            one["preset"] = json!(name);
            let at = locate(s, &one, CMD)?.ok_or_else(|| bad(CMD, format!("no preset \"{name}\"")))?;
            found.push(at);
        }
        found.sort_unstable();
        found.dedup();
        for &(gi, i) in found.iter().rev() {
            if gi == stored {
                if i < s.edit_state.custom_shapes.len() {
                    s.edit_state.custom_shapes.remove(i);
                }
            } else if let Some(g) = s.presets_mut().shapes.get_mut(gi).filter(|g| i < g.items.len()) {
                g.items.remove(i);
            }
        }
        presets_changed(s);
        return Ok(json!({"deleted": found.len()}));
    }
    let at = match action.as_str() {
        "rename" | "delete" if p.get("position").is_some() => locate(s, p, CMD)?,
        // Without a position, the first shape of the name in `group` (in every group without one; a preset of that
        // name comes first), and only a custom one is renamed or deleted here; an unknown name gets the presets' error.
        // A padded `group` a library group has exactly (` Set ` next to `Set`) is handled here too: the presets'
        // edit would trim it and reach the other group.
        "rename" | "delete" => {
            let exact = p.get("group").and_then(Value::as_str).is_some_and(|g| g != g.trim() && s.presets().shapes.iter().any(|x| x.name == g));
            // A padded group must have the shape: its error is not swallowed, or the presets' edit would trim the
            // group and change the shape of that name in the other group.
            let found = if exact { locate(s, p, CMD)? } else { locate(s, p, CMD).ok().flatten() };
            found.filter(|(gi, _)| *gi == stored || exact)
        }
        _ => None,
    };
    let r = match (action.as_str(), at) {
        ("rename", Some((gi, i))) if gi == stored => {
            let to = req_str(p, "name", CMD)?;
            let c = s.edit_state.custom_shapes.get_mut(i).ok_or_else(|| bad(CMD, format!("no custom shape {i}")))?;
            c.name = to.to_string();
            json!({"name": to})
        }
        ("rename", Some((gi, i))) => {
            let to = req_str(p, "name", CMD)?.to_string();
            let groups = &mut s.presets_mut().shapes;
            let name = groups.get(gi).and_then(|g| g.items.get(i)).map(|item| item.name.clone()).ok_or_else(|| bad(CMD, format!("no shape {i}")))?;
            // Preset names stay unique, as a rename by name keeps them.
            if name != to && find(groups, &to, None).is_some() {
                return Err(bad(CMD, format!("a preset named \"{to}\" already exists")));
            }
            if let Some(item) = groups.get_mut(gi).and_then(|g| g.items.get_mut(i)) {
                item.name = to.clone();
            }
            json!({"name": to})
        }
        ("delete", Some((gi, i))) if gi == stored => {
            if i >= s.edit_state.custom_shapes.len() {
                return Err(bad(CMD, format!("no custom shape {i}")));
            }
            s.edit_state.custom_shapes.remove(i);
            json!({"deleted": 1})
        }
        ("delete", Some((gi, i))) => {
            let group = s.presets_mut().shapes.get_mut(gi).filter(|g| i < g.items.len()).ok_or_else(|| bad(CMD, format!("no shape {i}")))?;
            group.items.remove(i);
            json!({"deleted": 1})
        }
        ("rename" | "delete", _) if p.get("position").is_some() => return Err(bad(CMD, "`position` picks a shape to rename or delete")),
        (a, _) => edit_groups(&mut s.presets_mut().shapes, a, p, CMD)?,
    };
    presets_changed(s);
    Ok(r)
}

fn reset(s: &mut Session, p: &Value) -> Result<Value> {
    let mut b = builtin();
    if p.get("append").and_then(Value::as_bool).unwrap_or(false) {
        for g in &mut b {
            g.name = super::gradients::unique_group(&s.presets().shapes, &g.name);
        }
        s.presets_mut().shapes.extend(b);
    } else {
        s.presets_mut().shapes = b;
    }
    presets_changed(s);
    Ok(json!({"groups": s.presets().shapes.len()}))
}

/// `shape.presets.edit`'s params: the preset panels' group edits, plus `position` for custom shapes, which may share a
/// name (#14291).
const EDIT_PARAMS: &str = r##"{"action":"rename|delete|move|newGroup|renameGroup|deleteGroup","preset":name|[names] (rename/delete/move; a name is the first shape of that name),"group":name? (narrows the lookup; the group for renameGroup/deleteGroup),"position":n? (rename/delete: the shape at this index of `group`, as shape.presets.list lists it; a defined custom shape is in group "Custom Shapes" at its index in the list's top-level `shapes`, and a library group of that name counts on after them; `preset`, when given, must be its name),"name":str (rename: new name; newGroup/renameGroup: group name),"to":group (move),"index":n? (move)}"##;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        csh::spec(),
        CommandSpec {
            id: "shape.presets.list",
            label: "Shape Presets",
            menu: &[],
            shortcut: None,
            params: "{} → {groups:[{name,shapes:[{name,id?,subpaths}]}],shapes:[{name,subpaths}]}",
            enabled: always,
            run: list,
            journal: false,
        },
        CommandSpec {
            id: "shape.presets.place",
            label: "Place Custom Shape",
            menu: &[],
            shortcut: None,
            params: r##"{"preset":name (the first shape of that name),"group":name?,"position":n? (the shape at this index of `group`, as shape.presets.list lists it; a defined custom shape is in group "Custom Shapes" at its index in the list's top-level `shapes`, and a library group of that name counts on after them; picks one of two custom shapes of one name, and `preset`, when given, must be its name),"rect":[x,y,w,h]? (default: centred, half the canvas),"keepAspect":bool=true,"fill":…?=foreground,"stroke":…?,"useAlignedRendering":bool (new layer: false; addTo: preserve target when omitted),"name":str? (default: the shape's name numbered, "Heart 1", "Heart 2"),"addTo":layerId?,"op":"combine|subtract|intersect|exclude"?,"historyName":"Custom Shape Tool"|"Make Shape from Path"? (the History step name when the Custom Shape tool places it, or a drop from the Shapes panel; default New Shape Layer, or Add Shape with addTo)} → shape.info (Custom Shape tool / Shapes panel; fill and stroke as in shape.create)"##,
            enabled: can_place,
            run: place,
            journal: true,
        },
        CommandSpec {
            id: "shape.presets.new",
            label: "New Shape Preset",
            menu: &[],
            shortcut: None,
            params: r##"{"name":str="Shape","id":str? (an imported library's opaque identity),"group":name?,"path":{…path}|"M x y L …" (preset path language)|"work"|"layer" (the active layer's path or vector mask, before a saved path of that name)|saved path name? (default: work path, active shape layer or vector mask)}"##,
            enabled: always,
            run: new_preset,
            journal: true,
        },
        CommandSpec {
            id: "shape.presets.edit",
            label: "Edit Shape Presets",
            menu: &[],
            shortcut: None,
            params: EDIT_PARAMS,
            enabled: always,
            run: edit,
            journal: true,
        },
        CommandSpec {
            id: "shape.presets.reset",
            label: "Restore Default Shapes",
            menu: &[],
            shortcut: None,
            params: r##"{"append":bool=false}"##,
            enabled: always,
            run: reset,
            journal: true,
        },
    ]
}
