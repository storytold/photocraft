//! `layer.place` and `layer.stack` (#33210): a layer placed inside or beside the canvas, a rectangle
//! or another layer, and several layers set in a row or column with equal gaps. Scripts and agents
//! say where a layer goes in terms of what is already there, instead of reading bounds and working
//! out a point for `layer.setPosition`.

use photocraft_compose::shape_paint::ShapePaints;
use photocraft_doc::Layer;
use photocraft_geom::Affine;

use super::align::dedup_moves;
use super::moves::{move_layers_fitting, position_locked, with_links};
use super::{Document, EngineError, LayerContent, LayerId, Rect, Result, Session, Value, bad, int_i32, json};

const PLACE: &str = "layer.place";
const STACK: &str = "layer.stack";

/// A rectangle by its top-left corner and size, wide enough that no placement overflows on the way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Area {
    at: [i64; 2],
    size: [i64; 2],
}

impl Area {
    fn of(r: Rect) -> Self {
        Self { at: [r.x0.into(), r.y0.into()], size: [r.width().into(), r.height().into()] }
    }

    fn end(&self, axis: usize) -> i64 {
        self.at[axis] + self.size[axis]
    }

    /// Smaller by `margin` on each side; `None` when nothing is left.
    fn inset(&self, margin: [i64; 2]) -> Option<Self> {
        let inner = Self { at: [0, 1].map(|i| self.at[i] + margin[i]), size: [0, 1].map(|i| self.size[i] - 2 * margin[i]) };
        inner.size.iter().all(|s| *s > 0).then_some(inner)
    }

    fn union(&self, other: &Self) -> Self {
        let at = [0, 1].map(|i| self.at[i].min(other.at[i]));
        Self { at, size: [0, 1].map(|i| self.end(i).max(other.end(i)) - at[i]) }
    }

    fn json(&self) -> Value {
        json!([self.at[0], self.at[1], self.size[0], self.size[1]])
    }
}

/// Where something `size` long starts in `lo..lo + len`: at the near edge (0), in the middle (0.5,
/// rounded down) or at the far edge (1). Something longer than the span hangs over the other side.
fn start(factor: f64, lo: i64, len: i64, size: i64) -> i64 {
    if factor <= 0.0 {
        lo
    } else if factor >= 1.0 {
        lo + len - size
    } else {
        lo + (len - size).div_euclid(2)
    }
}

/// A side of the target to go beside: the axis it is on, and whether it is the far one.
#[derive(Clone, Copy, Debug)]
struct Side {
    axis: usize,
    far: bool,
}

/// Where a box goes.
#[derive(Clone, Copy, Debug)]
enum Spot {
    /// In `area`, at these factors (0, 0.5 or 1 per axis), `margin` away from its edges.
    Inside { area: Area, at: (f64, f64), margin: [i64; 2] },
    /// Beside `area`, `gap` away, lined up along the side by `align`.
    Beside { area: Area, side: Side, gap: i64, align: f64 },
}

impl Spot {
    fn corner(&self, size: [i64; 2]) -> [i64; 2] {
        match *self {
            Self::Inside { area, at, margin } => {
                let f = [at.0, at.1];
                [0, 1].map(|i| {
                    // The margin counts from the edge the box goes to; a centred axis has none.
                    let inward = if f[i] <= 0.0 {
                        margin[i]
                    } else if f[i] >= 1.0 {
                        -margin[i]
                    } else {
                        0
                    };
                    start(f[i], area.at[i], area.size[i], size[i]) + inward
                })
            }
            Self::Beside { area, side, gap, align } => [0, 1].map(|i| {
                if i != side.axis {
                    start(align, area.at[i], area.size[i], size[i])
                } else if side.far {
                    area.end(i) + gap
                } else {
                    area.at[i] - gap - size[i]
                }
            }),
        }
    }
}

/// What a layer shows, without its effects: a text's letters, a shape past the canvas too, a group's
/// visible children, a picture as far as its layer mask shows it, an artboard's or frame's rectangle.
/// An unlinked mask doesn't count: it stays where it is when the layer moves.
fn drawn(l: &Layer, doc: &Document, paints: &ShapePaints<'_>) -> Option<Rect> {
    let r = if let Some(board) = l.artboard() {
        board.rect
    } else if let Some(frame) = &l.frame {
        frame.bounds()
    } else {
        let content = match &l.content {
            LayerContent::Group(g) => g.children.iter().filter(|c| c.visible).filter_map(|c| drawn(c, doc, paints)).fold(Rect::EMPTY, |a, b| a.union(&b)),
            _ => crate::damage::align_bounds_with(l, doc, paints, doc.pixel_format().sample)?,
        };
        counted_mask(l).map_or(content, |m| crate::transform_cmds::mask_shows(m, content))
    };
    (!r.is_empty()).then_some(r)
}

/// The layer mask that cuts what a layer shows and moves with it.
fn counted_mask(l: &Layer) -> Option<&photocraft_doc::LayerMask> {
    l.mask.as_ref().filter(|m| m.enabled && m.linked && m.density >= 1.0)
}

fn drawn_area(doc: &Document, id: LayerId) -> Result<Area> {
    let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    drawn(l, doc, &ShapePaints::new(doc)).map(Area::of).ok_or_else(|| EngineError::Other(format!("layer \"{}\" draws nothing to measure", l.name)))
}

fn doc_of(s: &Session) -> Result<&Document> {
    Ok(&s.active().ok_or(EngineError::NoDocument)?.doc)
}

fn name_of(doc: &Document, id: LayerId) -> &str {
    doc.layer(id).map_or("", |l| l.name.as_str())
}

fn given<'a>(p: &'a Value, key: &str) -> Option<&'a Value> {
    p.get(key).filter(|v| !v.is_null())
}

fn px(cmd: &str, p: &Value, key: &str) -> Result<i64> {
    match given(p, key) {
        None => Ok(0),
        Some(_) => Ok(int_i32(cmd, p, key)?.ok_or_else(|| bad(cmd, format!("`{key}` must be a number of pixels")))?.into()),
    }
}

fn four_px(cmd: &str, key: &str, v: &[Value]) -> Result<[i32; 4]> {
    let four: Vec<i32> = v.iter().filter_map(Value::as_f64).filter(|n| n.fract() == 0.0 && n.abs() <= f64::from(i32::MAX)).map(|n| n as i32).collect();
    match four[..] {
        [x, y, w, h] if v.len() == 4 && w > 0 && h > 0 => Ok([x, y, w, h]),
        _ => Err(bad(cmd, format!("`{key}` as a rectangle is [x, y, width, height] in whole pixels, with a width and height above 0"))),
    }
}

/// `margin`: one number, or `[left and right, top and bottom]`.
fn margin(cmd: &str, p: &Value) -> Result<[i64; 2]> {
    let Some(Value::Array(both)) = given(p, "margin") else { return Ok([px(cmd, p, "margin")?; 2]) };
    match both[..] {
        [ref x, ref y] => Ok([px(cmd, &json!({"margin": x}), "margin")?, px(cmd, &json!({"margin": y}), "margin")?]),
        _ => Err(bad(cmd, "`margin` is a number, or two: [left and right, top and bottom]")),
    }
}

/// `at` as `layer.setPosition` names its anchors, also spelled `bottom-right`.
fn at_factors(cmd: &str, name: &str) -> Result<(f64, f64)> {
    let mut words = name.split(['-', '_', ' ']);
    let mut anchor = words.next().unwrap_or_default().to_string();
    for word in words {
        let mut letters = word.chars();
        anchor.extend(letters.next().map(|c| c.to_ascii_uppercase()));
        anchor.push_str(letters.as_str());
    }
    crate::image_cmds::anchor_factors(cmd, &anchor)
        .map_err(|_| bad(cmd, "`at` must be one of topLeft|top|topRight|left|center|right|bottomLeft|bottom|bottomRight"))
}

fn align_factor(cmd: &str, p: &Value) -> Result<f64> {
    match given(p, "align").map(Value::as_str) {
        None | Some(Some("center")) => Ok(0.5),
        Some(Some("start")) => Ok(0.0),
        Some(Some("end")) => Ok(1.0),
        Some(_) => Err(bad(cmd, "`align` must be start|center|end")),
    }
}

fn side(p: &Value) -> Result<Option<Side>> {
    let Some(v) = given(p, "side") else { return Ok(None) };
    let (axis, far) = match v.as_str() {
        Some("left") => (0, false),
        Some("right") => (0, true),
        Some("above") => (1, false),
        Some("below") => (1, true),
        _ => return Err(bad(PLACE, "`side` must be above|below|left|right")),
    };
    Ok(Some(Side { axis, far }))
}

/// A parameter that means nothing beside the others given is refused, not dropped.
fn refuse_keys(cmd: &str, p: &Value, keys: &[&str], why: &str) -> Result<()> {
    match keys.iter().find(|k| given(p, k).is_some()) {
        Some(key) => Err(bad(cmd, format!("`{key}` {why}"))),
        None => Ok(()),
    }
}

/// What `to` names: its area, and the layer when it is one. Without `to`, the artboard `home` is on,
/// else the canvas.
fn target(s: &Session, cmd: &str, p: &Value, home: LayerId) -> Result<(Area, Option<LayerId>)> {
    let doc = doc_of(s)?;
    let id = match given(p, "to") {
        None => match doc.artboard_of(home).filter(|board| *board != home) {
            Some(board) => board,
            None => return Ok((Area::of(doc.bounds()), None)),
        },
        Some(Value::String(word)) if word == "canvas" => return Ok((Area::of(doc.bounds()), None)),
        Some(Value::Array(v)) => {
            let [x, y, w, h] = four_px(cmd, "to", v)?;
            return Ok((Area { at: [x.into(), y.into()], size: [w.into(), h.into()] }, None));
        }
        Some(v) => named_layer(s, cmd, "to", v)?,
    };
    Ok((drawn_area(doc, id)?, Some(id)))
}

/// The layer `v` names, as a `layer` parameter does. A recorded step tells layers of one name apart by
/// `occurrence`, counted in document order.
fn named_layer(s: &Session, cmd: &str, key: &str, v: &Value) -> Result<LayerId> {
    if let (Some(name), Some(nth)) = (v.get("name").and_then(Value::as_str), v.get("occurrence")) {
        let nth = nth.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad(cmd, "`occurrence` must be 0 or more"))?;
        let layers = doc_of(s)?.walk();
        let found = layers.iter().filter(|(_, _, l)| l.name == name).nth(nth).map(|(_, _, l)| l.id);
        return found.ok_or_else(|| bad(cmd, format!("`{key}`: no layer named \"{name}\" at occurrence {nth}")));
    }
    let id = crate::commands::explicit_layer(s, &json!({"layer": v}))?.ok_or_else(|| bad(cmd, format!("`{key}` must name a layer")))?;
    doc_of(s)?.layer(id).map(|l| l.id).ok_or(EngineError::NoLayer(id))
}

/// Refuses a placement of `ids` that can't come out as asked: a hidden or locked layer, or one that
/// carries the target along (`to` inside it or linked to it) or changes it (it is in the group `to`).
fn check_moves(doc: &Document, ids: &[LayerId], to: Option<LayerId>) -> Result<Vec<LayerId>> {
    let refuse = |why: String| Err(EngineError::Other(why));
    if let Some(&hidden) = ids.iter().find(|id| !crate::hidden_target::shown(doc, **id)) {
        return refuse(format!("layer \"{}\" is hidden; show it before placing it", name_of(doc, hidden)));
    }
    let moving = with_links(doc, ids);
    if let Some(&held) = moving.iter().find(|id| position_locked(doc, **id)) {
        let hint = if doc.is_background(held) { "; layer.new.layerFromBackground makes the Background a layer that moves" } else { "" };
        return refuse(format!("layer \"{}\" is position-locked{hint}", name_of(doc, held)));
    }
    let Some((to, to_path)) = to.and_then(|to| Some((to, doc.path_of(to)?))) else { return Ok(moving) };
    let fixed = doc.layer(to).is_some_and(|l| l.artboard().is_some() || l.frame.is_some());
    for &id in &moving {
        let Some(path) = doc.path_of(id) else { continue };
        let (layer, target) = (name_of(doc, id), name_of(doc, to));
        if id == to && ids.contains(&id) {
            return refuse(format!("layer \"{layer}\" can't be placed relative to itself"));
        }
        if to_path.starts_with(&path) {
            return refuse(format!(
                "\"{target}\" moves together with \"{layer}\" (it is linked to it or inside it), so neither can be placed relative to the other"
            ));
        }
        if path.starts_with(&to_path) && !fixed {
            return refuse(format!("layer \"{layer}\" is inside the group \"{target}\", whose bounds change with it; place it relative to another layer"));
        }
    }
    Ok(moving)
}

fn offset(to: i64, from: i64, cmd: &str) -> Result<i32> {
    i32::try_from(to - from).map_err(|_| bad(cmd, "the place is outside the 32-bit coordinate range"))
}

/// `fit`: whether the layer covers the area (or stays within it) at its own proportions.
fn cover(p: &Value) -> Result<Option<bool>> {
    match given(p, "fit").map(Value::as_str) {
        None => Ok(None),
        Some(Some("contain")) => Ok(Some(false)),
        Some(Some("cover")) => Ok(Some(true)),
        Some(_) => Err(bad(PLACE, "`fit` must be contain|cover")),
    }
}

/// `size` scaled in proportion to fit within `area`, or to cover it, in whole pixels so the edges stay sharp.
fn fitted(size: [i64; 2], area: [i64; 2], cover: bool) -> [i64; 2] {
    let scale = [0, 1].map(|i| area[i] as f64 / size[i] as f64);
    let scale = if cover { scale[0].max(scale[1]) } else { scale[0].min(scale[1]) };
    size.map(|s| ((s as f64 * scale).round() as i64).max(1))
}

pub fn place(s: &mut Session, p: &Value) -> Result<Value> {
    let id = crate::commands::layer_param(s, p)?;
    let (at, side, cover) = (given(p, "at"), side(p)?, cover(p)?);
    let (area, to) = target(s, PLACE, p, id)?;
    let doc = doc_of(s)?;
    let from = drawn_area(doc, id)?;
    let spot = if let Some(side) = side {
        refuse_keys(PLACE, p, &["at", "margin", "fit"], "is for a place inside `to`, not beside it (`side` takes `gap` and `align`)")?;
        if given(p, "to").is_none() {
            return Err(bad(PLACE, "`side` needs `to`: the layer or rectangle to go beside"));
        }
        Spot::Beside { area, side, gap: px(PLACE, p, "gap")?, align: align_factor(PLACE, p)? }
    } else {
        refuse_keys(PLACE, p, &["gap", "align"], "goes with `side`; inside `to`, use `at` and `margin`")?;
        let at = match at {
            Some(v) => at_factors(PLACE, v.as_str().unwrap_or_default())?,
            None if cover.is_some() => (0.5, 0.5),
            None => return Err(bad(PLACE, "say where: `at` (a corner, an edge or center of `to`) or `side` (above|below|left|right of it)")),
        };
        Spot::Inside { area, at, margin: margin(PLACE, p)? }
    };
    let moving = check_moves(doc, &[id], to)?;
    let size = match (cover, spot) {
        (Some(cover), Spot::Inside { area, margin, .. }) => {
            let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
            if !matches!(l.content, LayerContent::Raster(_) | LayerContent::Smart(_)) {
                return Err(bad(PLACE, format!("`fit` scales pictures and smart objects; layer \"{}\" is neither", l.name)));
            }
            // The feather keeps its width in pixels when the mask is scaled, and a soft edge covers nothing.
            if counted_mask(l).is_some_and(|m| m.feather > 0.0) {
                return Err(bad(
                    PLACE,
                    format!(
                        "`fit` can't scale the feathered mask of layer \"{}\"; set its feather to 0 (layer.layerMask.edit), fit, then set it again",
                        l.name
                    ),
                ));
            }
            if moving.len() > 1 {
                return Err(bad(PLACE, format!("`fit` scales one layer; layer \"{}\" is linked to others, unlink it first", l.name)));
            }
            let inner = area.inset(margin).ok_or_else(|| bad(PLACE, "`margin` leaves no room inside `to`"))?;
            fitted(from.size, inner.size, cover)
        }
        _ => from.size,
    };
    let corner = spot.corner(size);
    if size == from.size {
        let (dx, dy) = (offset(corner[0], from.at[0], PLACE)?, offset(corner[1], from.at[1], PLACE)?);
        let moves = moving.into_iter().map(|l| (l, dx, dy)).collect();
        move_all(s, "Place Layer", moves)?;
    } else {
        check_range(Area { at: corner, size })?;
        // The drawn rectangle maps onto the whole pixels of its new one.
        let scale = [0, 1].map(|i| size[i] as f64 / from.size[i] as f64);
        let shift = [0, 1].map(|i| corner[i] as f64 - from.at[i] as f64 * scale[i]);
        let map = Affine { m: [scale[0], 0.0, 0.0, scale[1], shift[0], shift[1]] };
        let before = doc_of(s)?.clone();
        let shift = s.edit("Place Layer", |doc, _| {
            crate::transform_cmds::transform_to_pixels(doc, id, map)?;
            move_layers_fitting(doc, &before, &[(id, 0, 0)])
        })?;
        crate::artboard_cmds::follow_shift(s, shift);
    }
    Ok(json!({"layer": id.0, "bounds": drawn_area(doc_of(s)?, id)?.json()}))
}

/// Refuses a rectangle past the 32-bit coordinates, where pixels would be cut off.
fn check_range(area: Area) -> Result<()> {
    let fits = [area.at[0], area.at[1], area.end(0), area.end(1)].iter().all(|v| i32::try_from(*v).is_ok());
    if fits { Ok(()) } else { Err(EngineError::Other("the place is outside the 32-bit coordinate range".into())) }
}

/// Moves the layers in one step; none when nothing moves.
fn move_all(s: &mut Session, name: &str, moves: Vec<(LayerId, i32, i32)>) -> Result<()> {
    let before = doc_of(s)?.clone();
    let moves: Vec<_> = dedup_moves(&before, moves).into_iter().filter(|m| (m.1, m.2) != (0, 0)).collect();
    if moves.is_empty() {
        return Ok(());
    }
    for &(id, dx, dy) in &moves {
        // All of its pixels, also those a mask hides; a layer without any has no edge to lose.
        let Some(r) = before.layer(id).and_then(|l| crate::damage::align_bounds(l, &before, before.pixel_format().sample)) else { continue };
        let old = Area::of(r);
        check_range(Area { at: [old.at[0] + i64::from(dx), old.at[1] + i64::from(dy)], size: old.size })?;
    }
    let shift = s.edit(name, |doc, _| move_layers_fitting(doc, &before, &moves))?;
    crate::artboard_cmds::follow_shift(s, shift);
    Ok(())
}

pub fn stack(s: &mut Session, p: &Value) -> Result<Value> {
    let named = given(p, "layers").and_then(Value::as_array).filter(|l| l.len() > 1);
    let named = named.ok_or_else(|| bad(STACK, "`layers` must list two or more layers, first to last"))?;
    let ids = named.iter().map(|v| named_layer(s, STACK, "layers", v)).collect::<Result<Vec<_>>>()?;
    let axis = match given(p, "direction").map(Value::as_str) {
        Some(Some("row")) => 0,
        None | Some(Some("column")) => 1,
        Some(_) => return Err(bad(STACK, "`direction` must be row|column")),
    };
    let (gap, align) = (px(STACK, p, "gap")?, align_factor(STACK, p)?);
    let at = given(p, "at").map(|v| at_factors(STACK, v.as_str().unwrap_or_default())).transpose()?;
    if at.is_none() {
        refuse_keys(STACK, p, &["to", "margin"], "goes with `at`: where the whole stack goes in it")?;
    }
    let margin = margin(STACK, p)?;
    let (area, to) = target(s, STACK, p, ids[0])?;
    let doc = doc_of(s)?;
    // A layer named twice, or together with a group it is in, can't take two places.
    let tops = super::top_level(doc, &ids);
    if let Some(&twice) = ids.iter().enumerate().find(|(i, id)| !tops.contains(id) || ids[..*i].contains(id)).map(|(_, id)| id) {
        return Err(bad(STACK, format!("layer \"{}\" is listed twice, or is inside another listed layer", name_of(doc, twice))));
    }
    check_moves(doc, &ids, at.and(to))?;
    let from = ids.iter().map(|id| drawn_area(doc, *id)).collect::<Result<Vec<_>>>()?;
    // The first layer stays; each next one goes after the one before, lined up with the first.
    let mut placed: Vec<Area> = Vec::with_capacity(from.len());
    for item in &from {
        let Some((first, last)) = placed.first().zip(placed.last()) else {
            placed.push(*item);
            continue;
        };
        let side = Side { axis, far: true };
        let mut corner = Spot::Beside { area: *last, side, gap, align }.corner(item.size);
        corner[1 - axis] = start(align, first.at[1 - axis], first.size[1 - axis], item.size[1 - axis]);
        placed.push(Area { at: corner, size: item.size });
    }
    let whole = placed.iter().skip(1).fold(placed[0], |all, one| all.union(one));
    let by = match at {
        Some(at) => {
            let corner = Spot::Inside { area, at, margin }.corner(whole.size);
            [corner[0] - whole.at[0], corner[1] - whole.at[1]]
        }
        None => [0, 0],
    };
    let mut moves = Vec::with_capacity(ids.len());
    for ((id, old), new) in ids.iter().zip(&from).zip(&placed) {
        moves.push((*id, offset(new.at[0] + by[0], old.at[0], STACK)?, offset(new.at[1] + by[1], old.at[1], STACK)?));
    }
    // Layers linked to a stacked one, and not stacked themselves, travel with it.
    let partners: Vec<_> = moves.iter().flat_map(|&(id, dx, dy)| with_links(doc, &[id]).into_iter().map(move |l| (l, dx, dy))).collect();
    let stacked = moves.clone();
    moves.extend(partners);
    let kept = dedup_moves(doc, moves);
    if let Some((held, ..)) = stacked.iter().find(|m| !kept.contains(m)) {
        return Err(EngineError::Other(format!("layer \"{}\" is inside a group linked to another listed layer; unlink it first", name_of(doc, *held))));
    }
    move_all(s, "Stack Layers", kept)?;
    let doc = doc_of(s)?;
    let now = ids.iter().map(|id| drawn_area(doc, *id)).collect::<Result<Vec<_>>>()?;
    let whole = now.iter().skip(1).fold(now[0], |all, one| all.union(one));
    let layers: Vec<Value> = ids.iter().zip(&now).map(|(id, r)| json!({"layer": id.0, "bounds": r.json()})).collect();
    Ok(json!({"bounds": whole.json(), "layers": layers}))
}
