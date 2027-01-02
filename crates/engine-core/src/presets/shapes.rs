//! Window › Shapes and the Custom Shape tool: vector shape presets in groups, placed as shape
//! layers through `shape.create`.
//!
//! Built-in shapes were drawn from scratch for PhotoCraft in a 100 × 100 box with a small path
//! language ([`parse`]): `M x y`, `L x y…`, `C x1 y1 x2 y2 x y…`, `Q x1 y1 x y…`, `Z`, plus `O cx cy r`
//! (a circle) and `!` before `M`/`O` to subtract that subpath (holes). A shape defined with Edit ›
//! Define Custom Shape goes after the shape its `after` names: in a library group it is an item marked `defined`, outside
//! the groups it is in [`custom_shapes`], listed after the last group in the Shapes panel and the Shape picker.

use crate::presets::PresetsExt;
use crate::presets::presets_changed;
use photocraft_doc::vector::{Knot, Path, PathOp, Subpath};
use photocraft_geom::{Affine, Point, Rect};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Group, Named, always, bad, edit_groups, find, group_index, group_param, has_doc, req_str, str_param, unique_name};
use crate::commands::CommandSpec;
use crate::edit_menu_cmds::CustomShape;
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
    /// Defined with Edit › Define Custom Shape, which puts a shape in a group after a selected one (#31932).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub defined: bool,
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
        list.into_iter().filter_map(|(n, src)| parse(&src).ok().map(|path| ShapePreset { name: n.into(), path, id: None, defined: false })).collect()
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
    ]
}

/// The Define Custom Shape results outside the groups, in list order. [`defined_shapes`] has those in the groups too.
pub fn custom_shapes(s: &Session) -> Vec<ShapePreset> {
    s.edit_state.custom_shapes.iter().map(|c| ShapePreset { name: c.name.clone(), path: c.path.clone(), id: None, defined: true }).collect()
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

/// The shapes made with Define Custom Shape as (group index, index in the group) of [`all_groups`]: those in the preset
/// groups, then those outside the groups.
pub(crate) fn defined_shapes(s: &Session) -> Vec<(usize, usize)> {
    let groups = all_groups(s);
    let places = groups.iter().enumerate().flat_map(|(gi, g)| g.items.iter().enumerate().map(move |(ii, shape)| (gi, ii, shape)));
    places.filter(|(_, _, shape)| shape.defined).map(|(gi, ii, _)| (gi, ii)).collect()
}

/// The shapes at `places` ([`defined_shapes`]), as Export Presets writes them.
pub(crate) fn shapes_at(s: &Session, places: &[(usize, usize)]) -> Vec<CustomShape> {
    let groups = all_groups(s);
    let shape = |&(gi, ii): &(usize, usize)| groups.get(gi)?.items.get(ii).map(|i| CustomShape { name: i.name.clone(), path: i.path.clone() });
    places.iter().filter_map(shape).collect()
}

/// Puts `shape` in the place of the one at (group index, index in the group) of [`all_groups`].
pub(crate) fn replace_at(s: &mut Session, (gi, ii): (usize, usize), shape: CustomShape) {
    if let Some(group) = s.presets_mut().shapes.get_mut(gi) {
        if let Some(old) = group.items.get_mut(ii) {
            (old.name, old.path) = (shape.name, shape.path);
        }
    } else if let Some(old) = s.edit_state.custom_shapes.get_mut(ii) {
        *old = shape;
    }
}

/// The shape Define Custom Shape's `after` names, as [`locate`] finds it. `None` when it names no shape.
pub(crate) fn neighbour(s: &Session, after: &Value) -> Option<(usize, usize)> {
    locate(s, after, "edit.defineCustomShape").ok().flatten()
}

/// Puts `shape` right after the shape at (group index, index in the group) of [`all_groups`], in the same group.
pub(crate) fn insert_after(s: &mut Session, (gi, ii): (usize, usize), shape: CustomShape) {
    if let Some(group) = s.presets_mut().shapes.get_mut(gi) {
        let at = (ii + 1).min(group.items.len());
        group.items.insert(at, ShapePreset { name: shape.name, path: shape.path, id: None, defined: true });
    } else {
        // The defined custom shapes come after the preset groups.
        let defined = &mut s.edit_state.custom_shapes;
        let at = (ii + 1).min(defined.len());
        defined.insert(at, shape);
    }
    presets_changed(s);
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
    // The defined shapes outside the groups sit at the top level, after the last group (#14296).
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
    s.presets_mut().shapes[gi].items.push(ShapePreset { name: name.clone(), path, id, defined: false });
    presets_changed(s);
    Ok(json!({"name": name, "group": group}))
}

/// `name` cut to the length Define Custom Shape stores, never inside a character; `None` when it is short enough.
fn cut_name(name: &str) -> Option<&str> {
    name.char_indices().nth(crate::edit_menu_cmds::MAX_SHAPE_NAME).and_then(|(end, _)| name.get(..end))
}

/// The move `p` with its `position` counted as the preset groups count it: `shape.presets.list` puts the defined custom
/// shapes first in [`CUSTOM_GROUP`], and a move does not take those. `None` when `p` is right as it is.
fn move_source(s: &Session, p: &Value, cmd: &str) -> Result<Option<Value>> {
    let position = p.get("position").and_then(Value::as_u64);
    let Some(position) = position.filter(|_| group_param(&s.presets().shapes, p) == Some(CUSTOM_GROUP)) else { return Ok(None) };
    let defined = s.edit_state.custom_shapes.len() as u64;
    let position = position.checked_sub(defined).ok_or_else(|| bad(cmd, "a shape outside the groups can't be moved into one"))?;
    let mut source = p.clone();
    source["position"] = json!(position);
    Ok(Some(source))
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
    // The defined shapes outside the groups live in the edit state; rename/delete them there. They are the last group of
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
        ("move", _) => {
            let source = move_source(s, p, CMD)?;
            edit_groups(&mut s.presets_mut().shapes, "move", source.as_ref().unwrap_or(p), CMD)?
        }
        (a, _) => edit_groups(&mut s.presets_mut().shapes, a, p, CMD)?,
    };
    presets_changed(s);
    Ok(r)
}

/// Moves the defined shapes of the groups in front of those outside them, the order [`defined_shapes`] lists them in, so
/// replacing the groups loses none.
fn keep_defined_shapes(s: &mut Session) {
    let grouped = s.presets().shapes.iter().flat_map(|g| &g.items).filter(|i| i.defined);
    let grouped: Vec<CustomShape> = grouped.map(|i| CustomShape { name: i.name.clone(), path: i.path.clone() }).collect();
    s.edit_state.custom_shapes.splice(0..0, grouped);
}

fn reset(s: &mut Session, p: &Value) -> Result<Value> {
    let mut b = builtin();
    if p.get("append").and_then(Value::as_bool).unwrap_or(false) {
        for g in &mut b {
            g.name = super::gradients::unique_group(&s.presets().shapes, &g.name);
        }
        s.presets_mut().shapes.extend(b);
    } else {
        keep_defined_shapes(s);
        s.presets_mut().shapes = b;
    }
    presets_changed(s);
    Ok(json!({"groups": s.presets().shapes.len()}))
}

/// `shape.presets.edit`'s params: the preset panels' group edits, plus `position` for custom shapes, which may share a
/// name (#14291).
const EDIT_PARAMS: &str = r##"{"action":"rename|delete|move|newGroup|renameGroup|deleteGroup","preset":name|[names] (rename/delete/move; a name is the first shape of that name),"group":name? (narrows the lookup; the group for renameGroup/deleteGroup),"position":n? (rename/delete/move: the shape at this index of `group`, as shape.presets.list lists it; a defined custom shape is in group "Custom Shapes" at its index in the list's top-level `shapes`, and a library group of that name counts on after them; `preset`, when given, must be its name),"name":str (rename: new name; newGroup/renameGroup: group name),"to":group (move),"index":n? (move)}"##;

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
