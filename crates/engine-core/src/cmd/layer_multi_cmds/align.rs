use photocraft_doc::Layer;

use super::moves::{move_layers, move_locks, with_links};
use super::selection::{selected, top_level};
use super::{Document, EngineError, LayerId, Rect, Result, Session, Value, bad, json};
use crate::damage::align_bounds_with;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Edge {
    Top,
    VCenter,
    Bottom,
    Left,
    HCenter,
    Right,
}

impl Edge {
    fn parse(k: &str) -> Option<Edge> {
        Some(match k {
            "topEdges" => Edge::Top,
            "verticalCenters" => Edge::VCenter,
            "bottomEdges" => Edge::Bottom,
            "leftEdges" => Edge::Left,
            "horizontalCenters" => Edge::HCenter,
            "rightEdges" => Edge::Right,
            _ => return None,
        })
    }
    fn vertical(self) -> bool {
        matches!(self, Edge::Top | Edge::VCenter | Edge::Bottom)
    }
    /// The edge's coordinate, doubled so centres stay integral.
    fn value2(self, r: &Rect) -> i64 {
        let (a, b) = if self.vertical() { (r.y0, r.y1) } else { (r.x0, r.x1) };
        match self {
            Edge::Top | Edge::Left => 2 * a as i64,
            Edge::Bottom | Edge::Right => 2 * b as i64,
            Edge::VCenter | Edge::HCenter => a as i64 + b as i64,
        }
    }
    fn delta(self, d: i32) -> (i32, i32) {
        if self.vertical() { (0, d) } else { (d, 0) }
    }
}

/// Keep layers that have content bounds, in the given order.
fn bounded_layers(doc: &Document, layers: Vec<LayerId>) -> Vec<(LayerId, Rect)> {
    let paints = photocraft_compose::shape_paint::ShapePaints::new(doc);
    layers.into_iter().filter_map(|id| Some((id, align_bounds_with(doc.layer(id)?, doc, &paints, doc.pixel_format().sample)?))).collect()
}

/// The refusal for a selected or joining linked layer whose position is locked, naming it (#18443). `lock_all` counts Lock All as well:
/// the command refuses it, while its menu state was not measured. The Background is locked in place by construction
/// and still takes part. Lock Position on an artboard holds only the board, not the layers on it (#18157), as for a
/// move. A locked layer together with a pixel selection was not measured either: there only `move_layers` refuses, when
/// the layer would have to move.
pub(super) fn position_locked(doc: &Document, sel: &[LayerId], lock_all: bool) -> Option<String> {
    let held = sel.iter().filter_map(|id| doc.layer(*id)).find(|l| {
        let locks = move_locks(doc, l.id);
        (locks.position || (lock_all && locks.all)) && !doc.is_background(l.id)
    })?;
    let pixel_selection = doc.selection.as_ref().is_some_and(|m| !m.content_bounds().is_empty());
    (!pixel_selection).then(|| format!("layer \"{}\" is position-locked", held.name))
}

/// Whether layers linked to the selected ones take part as if they were selected. Not measured together with a pixel
/// selection or with links that reach into groups or artboards: there linked layers keep travelling with their partner,
/// also those of another link in the same selection.
fn links_join(doc: &Document, sel: &[LayerId]) -> bool {
    if doc.selection.as_ref().is_some_and(|m| !m.content_bounds().is_empty()) {
        return false;
    }
    !with_links(doc, sel).iter().any(|id| doc.layer(*id).is_some_and(|l| l.link_group.is_some()) && doc.layers.index().parent(*id).is_some())
}

/// The layers linked to the selected ones that join an alignment (#18445) or a distribution (#30479) as if they were
/// selected.
pub(super) fn joining_partners(doc: &Document, sel: &[LayerId]) -> Vec<LayerId> {
    if !links_join(doc, sel) {
        return Vec::new();
    }
    with_links(doc, sel).into_iter().filter(|id| !sel.contains(id)).collect()
}

/// [`joining_partners`] for a distribution, or `None` where links do not join and linked layers follow their partner.
/// A linked group around a selected layer was not measured either, so it stops the joining as well (#30479).
pub(super) fn distribute_partners(doc: &Document, sel: &[LayerId]) -> Option<Vec<LayerId>> {
    let tree = doc.layers.index();
    let linked: Vec<LayerId> = with_links(doc, sel).into_iter().filter(|id| doc.layer(*id).is_some_and(|l| l.link_group.is_some())).collect();
    let in_linked_group = |id: &LayerId| std::iter::successors(tree.parent(*id), |p| tree.parent(*p)).any(|p| linked.contains(&p));
    (links_join(doc, sel) && !sel.iter().any(in_linked_group)).then(|| joining_partners(doc, sel))
}

/// The layers a distribution takes as items, whose position lock refuses it (#30481): the selected ones and the linked
/// `partners` that join them (#30479). A layer inside a selected group is no item, it travels with the group.
pub(super) fn distribute_items(doc: &Document, sel: &[LayerId], partners: &[LayerId]) -> Vec<LayerId> {
    top_level(doc, sel).into_iter().chain(partners.iter().copied()).collect()
}

pub(super) fn align(s: &mut Session, p: &Value, kind: &str) -> Result<Value> {
    let cmd = format!("layer.align.{kind}");
    let edge = Edge::parse(kind).ok_or_else(|| bad(&cmd, "unknown edge"))?;
    let sel = selected(s);
    let to = p.get("to").and_then(Value::as_str).unwrap_or("auto").to_string();
    let before = s.active().ok_or(EngineError::NoDocument)?.doc.clone();
    let partners = if to == "canvas" { Vec::new() } else { joining_partners(&before, &sel) };
    // Refused before anything moves, also when the locked layer would stay where it is. A joining
    // linked layer counts as a selected one (#18445).
    let held: Vec<LayerId> = sel.iter().chain(&partners).copied().collect();
    if let Some(refusal) = position_locked(&before, &held, true) {
        return Err(EngineError::Other(refusal));
    }
    // The History state is named after the entry (#18283).
    let name = match edge {
        Edge::Top => "Align Top Edges",
        Edge::VCenter => "Align Vertical Centers",
        Edge::Bottom => "Align Bottom Edges",
        Edge::Left => "Align Left Edges",
        Edge::HCenter => "Align Horizontal Centers",
        Edge::Right => "Align Right Edges",
    };
    let moved = s.edit_with_mockups(name, |doc, _| {
        let roots = top_level(doc, &sel);
        if roots.len() != sel.len() {
            return Err(EngineError::Other("a group cannot be aligned together with one of its own descendants".into()));
        }
        let items = bounded_layers(doc, roots);
        if items.is_empty() {
            return Err(EngineError::Other("the selected layers have no content to align".into()));
        }
        // The selection, when the layers align to it.
        let mut reference = None;
        // Linked layers join the alignment as if they were selected (#18445): each is aligned
        // to the reference by itself, and its bounds widen the reference.
        let linked_join = !partners.is_empty();
        let mut align_items = items.clone();
        align_items.extend(bounded_layers(doc, partners.clone()));
        let target = match to.as_str() {
            "canvas" => doc.bounds(),
            "selection" => {
                reference = doc.selection.as_ref();
                reference.map(|m| m.content_bounds()).ok_or_else(|| EngineError::Other("there is no selection to align to".into()))?
            }
            "auto" | "layers" => match (&doc.selection, sel.len()) {
                // Photoshop: with an active selection, the layers align to its bounds (Layer › Align
                // Layers to Selection), however many are selected.
                (Some(m), _) if to == "auto" && !m.content_bounds().is_empty() => {
                    reference = Some(m);
                    m.content_bounds()
                }
                // One layer with no selection aligns to the artboard it sits in, as in Photoshop
                // (#7945); an artboard itself aligns to the canvas; otherwise, two layers or a
                // selection are needed (#18442). With a linked partner it aligns to its own
                // bounds, and the partner to it (#18445).
                (None, 1) if to == "auto" => {
                    let id = sel[0];
                    if let (true, Some((_, own))) = (linked_join, items.first()) {
                        *own
                    } else {
                        match doc.artboard_of(id) {
                            Some(b) if b != id => board_or_canvas(doc, id),
                            Some(_) => doc.bounds(),
                            None => return Err(EngineError::Other("select two or more layers or make a selection to align to".into())),
                        }
                    }
                }
                _ => align_items.iter().fold(Rect::EMPTY, |a, (_, b)| a.union(b)),
            },
            other => return Err(bad(&cmd, format!("`to` must be auto|layers|selection|canvas, not `{other}`"))),
        };
        if target.is_empty() {
            return Err(EngineError::Other("nothing to align to".into()));
        }
        if matches!(edge, Edge::Left | Edge::Right) && sel.iter().chain(&partners).filter_map(|id| doc.layer(*id)).any(has_position_locked_descendant) {
            // Left and Right Edges still record their History step when a group cannot move.
            return Ok((0, Vec::new(), false));
        }
        let t2 = edge.value2(&target);
        // A centre can fall on a half pixel, which rounds towards +x / +y (#18282). A selection that is not a plain
        // rectangle was not measured as the reference and keeps rounding the other way.
        let half_pixel = align_items.iter().any(|(_, r)| (t2 - edge.value2(r)) % 2 != 0);
        let round_up = !(half_pixel && reference.is_some_and(|m| !plain_rectangle(m, target)));
        let moves: Vec<(LayerId, i32, i32)> = align_items
            .iter()
            .flat_map(|(id, r)| {
                let d = (t2 - edge.value2(r) + i64::from(round_up)).div_euclid(2) as i32;
                let (dx, dy) = edge.delta(d);
                // Joining linked layers move by their own delta; otherwise linked layers travel with
                // the layer they are linked to.
                let ids = if linked_join { vec![*id] } else { with_links(doc, &[*id]) };
                ids.into_iter().map(move |l| (l, dx, dy))
            })
            .collect();
        let moves = dedup_moves(doc, moves);
        let moved_ids = move_layers(doc, &before, &moves)?;
        let count = moved_ids.len();
        Ok((count, moved_ids, false))
    })?;
    Ok(json!({"moved": moved}))
}

fn has_position_locked_descendant(layer: &Layer) -> bool {
    layer.children().is_some_and(|children| children.iter().any(|child| child.locks.position || child.locks.all || has_position_locked_descendant(child)))
}

/// Whether a selection selects every pixel of its bounds fully: a rectangle with hard edges.
fn plain_rectangle(mask: &photocraft_raster::Surface, bounds: Rect) -> bool {
    let mut row = vec![0.0; bounds.width() as usize];
    (bounds.y0..bounds.y1).all(|y| {
        mask.sample_row_strided(y, bounds.x0, 1, 0, &mut row);
        row.iter().all(|v| *v >= 1.0)
    })
}

/// The bounds a lone layer aligns to: the artboard holding it, else the canvas. An artboard
/// itself aligns to the canvas.
fn board_or_canvas(doc: &Document, id: LayerId) -> Rect {
    doc.artboard_of(id).filter(|board| *board != id).and_then(|board| doc.layer(board)?.artboard().map(|a| a.rect)).unwrap_or_else(|| doc.bounds())
}

/// One move per layer (first wins), skipping layers nested in another moved layer.
fn dedup_moves(doc: &Document, moves: Vec<(LayerId, i32, i32)>) -> Vec<(LayerId, i32, i32)> {
    let mut out: Vec<(LayerId, i32, i32)> = Vec::new();
    for m in moves {
        if !out.iter().any(|o| o.0 == m.0) {
            out.push(m);
        }
    }
    let ids: Vec<LayerId> = out.iter().map(|m| m.0).collect();
    let keep = top_level(doc, &ids);
    out.retain(|m| keep.contains(&m.0));
    out
}

pub(super) fn distribute(s: &mut Session, kind: &str) -> Result<Value> {
    let mut sel = selected(s);
    let kind = kind.to_string();
    let before = s.active().ok_or(EngineError::NoDocument)?.doc.clone();
    // Where links join (see `distribute_partners`), linked layers are distributed as if they were selected, each by its own
    // move (#30479). A position-locked layer that takes part is refused before anything moves, also when it would stay
    // where it is (#30481).
    let partners = distribute_partners(&before, &sel);
    let linked_join = partners.is_some();
    let partners = partners.unwrap_or_default();
    if let Some(refusal) = position_locked(&before, &distribute_items(&before, &sel, &partners), true) {
        return Err(EngineError::Other(refusal));
    }
    sel.extend(partners);
    let name = match kind.as_str() {
        "topEdges" => "Distribute Top Edges",
        "verticalCenters" => "Distribute Vertical Centers",
        "bottomEdges" => "Distribute Bottom Edges",
        "leftEdges" => "Distribute Left Edges",
        "horizontalCenters" => "Distribute Horizontal Centers",
        "rightEdges" => "Distribute Right Edges",
        "horizontally" => "Distribute Horizontally",
        "vertically" => "Distribute Vertically",
        _ => "Distribute",
    };
    let moved = s.edit_with_mockups(name, |doc, _| {
        let mut items = bounded_layers(doc, top_level(doc, &sel));
        if items.len() < 3 {
            // Two bounded endpoints have nothing to move. A third independent layer
            // still counts for the history step, but a selected descendant does not.
            if items.len() == 2 && top_level(doc, &sel).len() >= 3 {
                return Ok((0, Vec::new(), false));
            }
            return Err(EngineError::Other("distributing needs three or more layers with content".into()));
        }
        let n = items.len();
        let mut moves = Vec::new();
        match kind.as_str() {
            "horizontally" | "vertically" => {
                // Equal gaps between neighbours; the outermost layers stay put.
                let v = kind == "vertically";
                let lo = |r: &Rect| if v { r.y0 } else { r.x0 } as i64;
                let hi = |r: &Rect| if v { r.y1 } else { r.x1 } as i64;
                // Keep bottom-to-top stack order when leading edges coincide.
                items.sort_by_key(|(_, r)| lo(r));
                let span = hi(&items[n - 1].1) - lo(&items[0].1);
                let total: i64 = items.iter().map(|(_, r)| hi(r) - lo(r)).sum();
                let gap = (span - total) as f64 / (n - 1) as f64;
                let mut cursor = lo(&items[0].1) as f64;
                for (id, r) in &items {
                    let want = cursor.round() as i64;
                    let d = (want - lo(r)) as i32;
                    moves.push(if v { (*id, 0, d) } else { (*id, d, 0) });
                    cursor += (hi(r) - lo(r)) as f64 + gap;
                }
            }
            k => {
                let edge = Edge::parse(k).ok_or_else(|| bad("layer.distribute", format!("unknown kind `{k}`")))?;
                items.sort_by_key(|(_, r)| edge.value2(r));
                let (first, last) = (edge.value2(&items[0].1) as f64, edge.value2(&items[n - 1].1) as f64);
                for (i, (id, r)) in items.iter().enumerate() {
                    let want2 = first + (last - first) * i as f64 / (n - 1) as f64;
                    // Half pixels go right or down even for a negative move (#30486).
                    let delta = (want2 - edge.value2(r) as f64) / 2.0;
                    let d = (delta + 0.5).floor() as i32;
                    let (dx, dy) = edge.delta(d);
                    moves.push((*id, dx, dy));
                }
            }
        }
        // A linked layer without content has no place in the row and still follows its partner.
        let own_move = |id: LayerId| linked_join && items.iter().any(|(item, _)| *item == id);
        let moves: Vec<_> = moves
            .into_iter()
            .flat_map(|(id, dx, dy)| with_links(doc, &[id]).into_iter().filter(move |l| *l == id || !own_move(*l)).map(move |l| (l, dx, dy)))
            .collect();
        let moves = dedup_moves(doc, moves);
        let moved_ids = move_layers(doc, &before, &moves)?;
        let count = moved_ids.len();
        Ok((count, moved_ids, false))
    })?;
    Ok(json!({"moved": moved}))
}

#[cfg(test)]
#[path = "align_group_own_child_tests.rs"]
mod align_group_own_child_tests;

#[cfg(test)]
#[path = "align_history_names_tests.rs"]
mod align_history_names_tests;

#[cfg(test)]
#[path = "distribute_spacing_order_tests.rs"]
mod distribute_spacing_order_tests;

#[cfg(test)]
#[path = "align_group_locked_child_tests.rs"]
mod align_group_locked_child_tests;

#[cfg(test)]
#[path = "align_half_pixel_tests.rs"]
mod align_half_pixel_tests;

#[cfg(test)]
#[path = "distribute_empty_layer_tests.rs"]
mod distribute_empty_layer_tests;

#[cfg(test)]
#[path = "align_position_lock_enabled_tests.rs"]
mod align_position_lock_enabled_tests;

#[cfg(test)]
#[path = "align_linked_layers_tests.rs"]
mod align_linked_layers_tests;

#[cfg(test)]
#[path = "distribute_half_pixel_tests.rs"]
mod distribute_half_pixel_tests;

#[cfg(test)]
#[path = "distribute_position_lock_enabled_tests.rs"]
mod distribute_position_lock_enabled_tests;

#[cfg(test)]
#[path = "distribute_linked_layers_tests.rs"]
mod distribute_linked_layers_tests;
