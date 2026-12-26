//! Clip groups follow layers as they are added, moved and deleted, as in Photoshop (#2203).
//!
//! A clipped layer clips to the nearest unclipped layer below it (its base); a base and the run of
//! clipped layers directly above it form a clip group. Photoshop keeps those groups whole while
//! the stack changes, by these rules (measured in Photoshop 27.11, the table on #2203):
//!
//! 1. A layer added or moved joins the clip group it lands in: it is clipped when the layer
//!    directly above its new slot is clipped (unless that layer is one of its own group travelling
//!    with it).
//! 2. A clipped layer moved stays clipped while it still sits on a clip group: the layer below its
//!    new slot is clipped, or was in its group (`B, C1*, C2*` + Bring Forward on C1 → `B, C2*, C1*`).
//!    Otherwise it is released (`B, C*, U` + Bring Forward on C → `B, U, C`).
//! 3. When a base is moved away or deleted, the layers that were clipped to it are released. Rule
//!    1 reads the stack before this release, so a base moved up into its own group joins it while
//!    the layers it left are released (`B, C1*, C2*` + Bring Forward on B → `C1, B*, C2`).
//! 4. A clipped layer left with nothing below it to clip to is released.

use std::collections::{BTreeSet, HashMap, HashSet};

use photocraft_doc::{Document, Layer, LayerContent, LayerId};

/// The sibling list holding the layer at `path`, and the layer's index in it.
fn siblings<'a>(doc: &'a Document, path: &[usize]) -> Option<(&'a [Layer], usize)> {
    let (&idx, parent) = path.split_last()?;
    let list = if parent.is_empty() { &doc.layers[..] } else { doc.layer_at(parent)?.children()? };
    Some((list, idx))
}

/// The layer `delta` slots above (+) or below (−) `id` among its siblings.
fn neighbour(doc: &Document, id: LayerId, delta: isize) -> Option<&Layer> {
    let path = doc.path_of(id)?;
    let (list, idx) = siblings(doc, &path)?;
    list.get(idx.checked_add_signed(delta)?)
}

/// Where `id` sits: its group and the layer `delta` slots above (+) or below (−) it.
pub(crate) fn place(doc: &Document, id: LayerId, delta: isize) -> Option<(Option<LayerId>, Option<LayerId>)> {
    let path = doc.path_of(id)?;
    let (_, parent) = path.split_last()?;
    Some((doc.layer_at(parent).map(|group| group.id), neighbour(doc, id, delta).map(|layer| layer.id)))
}

/// The clip group `id` belongs to, base first, when it has one (a clipped layer, or a base with
/// layers clipped to it).
fn group_of(doc: &Document, id: LayerId) -> Vec<LayerId> {
    let Some(path) = doc.path_of(id) else { return Vec::new() };
    let Some((list, idx)) = siblings(doc, &path) else { return Vec::new() };
    let base = list.iter().take(idx.saturating_add(1)).rposition(|l| !l.clipped);
    let Some(base) = base else { return Vec::new() };
    let group: Vec<LayerId> = list.iter().skip(base).enumerate().take_while(|(i, l)| *i == 0 || l.clipped).map(|(_, l)| l.id).collect();
    if group.len() > 1 { group } else { Vec::new() }
}

/// The base `id` clips to (itself when it is a base), when it is in a clip group.
pub(crate) fn base_of(doc: &Document, id: LayerId) -> Option<LayerId> {
    group_of(doc, id).first().copied()
}

/// The layers clipped to `id`: the clipped run directly above it. Empty when `id` is itself
/// clipped (it is not a base) or nothing is clipped to it.
pub(crate) fn clipped_to(doc: &Document, id: LayerId) -> Vec<LayerId> {
    match group_of(doc, id).split_first() {
        Some((&base, rest)) if base == id => rest.to_vec(),
        _ => Vec::new(),
    }
}

/// The clipped layers directly above `id` among its siblings (Release Clipping Mask releases them
/// with it).
pub(crate) fn clipped_above(doc: &Document, id: LayerId) -> Vec<LayerId> {
    let Some(path) = doc.path_of(id) else { return Vec::new() };
    let Some((list, idx)) = siblings(doc, &path) else { return Vec::new() };
    list.iter().skip(idx.saturating_add(1)).take_while(|l| l.clipped).map(|l| l.id).collect()
}

/// Release the clipped layers directly above the duplicate `copy`, as the reference application does when Duplicate Layer
/// puts a copy inside a clip group (#32898): they would clip to the copy, or past it to its base. The copy keeps the
/// clipping it has. An artboard's copy changes nothing (not measured).
pub(crate) fn release_above_copy(doc: &mut Document, copy: LayerId) {
    release_above_copies(doc, &[copy], &[]);
}

/// [`release_above_copy`] for several copies at once, leaving the layers in `keep` clipped: the originals and copies of
/// one Duplicate Layer, which keep their own clipping while other copies sit below them. Once a layer of a run is released,
/// the layers above it in that run are released too, kept or not, as they would clip to the released layer. Each sibling list holding a copy
/// is passed over once, so a long clipped run is not scanned again for every copy in it.
pub(crate) fn release_above_copies(doc: &mut Document, copies: &[LayerId], keep: &[LayerId]) {
    // Every path is read before the first change, so the layer index is built once.
    let parents: BTreeSet<Vec<usize>> = copies
        .iter()
        .filter_map(|&copy| {
            let mut path = doc.path_of(copy)?;
            path.pop()?;
            Some(path)
        })
        .collect();
    let copies: HashSet<LayerId> = copies.iter().copied().collect();
    let keep: HashSet<LayerId> = keep.iter().copied().collect();
    for parent in parents {
        let list: &mut [Layer] = if parent.is_empty() {
            &mut doc.layers[..]
        } else {
            match doc.layer_at_mut(&parent).and_then(Layer::children_mut) {
                Some(children) => children.as_mut_slice(),
                None => continue,
            }
        };
        // Whether only clipped layers lie between this one and a copy below it.
        let mut above_copy = false;
        // Whether this run already lost a layer: the kept layers above it would clip to a released
        // layer instead of to their own base, so they are released too.
        let mut released = false;
        for l in list.iter_mut() {
            let in_run = above_copy && l.clipped;
            if in_run && (released || !keep.contains(&l.id)) {
                l.clipped = false;
                released = true;
            }
            if !in_run {
                released = false;
            }
            above_copy = in_run || (copies.contains(&l.id) && l.artboard().is_none());
        }
    }
}

/// Whether the run of sibling layers `placed` sits inside a clip group: the layer right above the
/// topmost one is clipped, so a layer added there joins that group (rule 1).
pub(crate) fn lands_inside_group(doc: &Document, placed: &[LayerId]) -> bool {
    let top = placed.iter().filter_map(|&id| Some((doc.path_of(id)?, id))).max();
    top.is_some_and(|(_, id)| neighbour(doc, id, 1).is_some_and(|l| l.clipped))
}

/// The clip groups of layers about to move or be deleted, read before they leave their slots.
#[derive(Default)]
pub(crate) struct Before {
    moving: Vec<LayerId>,
    /// Each moving layer that was clipped.
    clipped: Vec<LayerId>,
    /// Each moving layer's clip group (base first), when it had one.
    groups: Vec<(LayerId, Vec<LayerId>)>,
    /// The layers that lose their base: those clipped to a moving base, except the moving ones.
    left: Vec<LayerId>,
}

impl Before {
    /// Read the clip groups of `moving` (moved or deleted together).
    pub(crate) fn read(doc: &Document, moving: &[LayerId]) -> Self {
        let clipped = moving.iter().copied().filter(|&id| doc.layer(id).is_some_and(|l| l.clipped)).collect();
        let groups = moving.iter().map(|&id| (id, group_of(doc, id))).filter(|(_, g)| !g.is_empty()).collect();
        let mut left: Vec<LayerId> = moving.iter().flat_map(|&id| clipped_to(doc, id)).filter(|id| !moving.contains(id)).collect();
        left.dedup();
        Self { moving: moving.to_vec(), clipped, groups, left }
    }

    /// [`Before::read`] for layers about to be deleted, with none placed elsewhere: [`settle`] then needs only the layers
    /// they leave behind (rule 3). Keeping each deleted layer's group would grow with the square of its size.
    pub(crate) fn deleting(doc: &Document, doomed: &HashSet<LayerId>) -> Self {
        let mut left = Vec::new();
        let mut stack: Vec<&[Layer]> = vec![&doc.layers];
        while let Some(list) = stack.pop() {
            let mut base_doomed = false;
            for l in list {
                if !l.clipped {
                    base_doomed = doomed.contains(&l.id);
                } else if base_doomed && !doomed.contains(&l.id) {
                    left.push(l.id);
                }
                if let Some(children) = l.children() {
                    stack.push(children);
                }
            }
        }
        Self { left, ..Self::default() }
    }

    /// Map clip groups whose base travels with the copies to their new ids. The originals
    /// stay at the source, so there are no layers left behind to release. Only for copies that
    /// land outside a clip group ([`lands_inside_group`]): copies dropped inside one join it.
    pub(crate) fn for_copies(doc: &Document, sources: &[LayerId], copies: &[Layer]) -> Self {
        if copies.len() < 2 || !copies.iter().any(|layer| layer.clipped) {
            return Self::default();
        }
        let ids: HashMap<_, _> = sources.iter().copied().zip(copies.iter().map(|layer| layer.id)).collect();
        let mut before = Self { moving: copies.iter().map(|layer| layer.id).collect(), ..Self::default() };
        for (&source, copy) in sources.iter().zip(copies) {
            let group = group_of(doc, source);
            let Some(&base) = group.first().and_then(|id| ids.get(id)) else { continue };
            if copy.id != base {
                before.clipped.push(copy.id);
            }
            before.groups.push((copy.id, group.into_iter().filter_map(|id| ids.get(&id).copied()).collect()));
        }
        before
    }

    /// [`Before::read`] for layers gathered into `block`, of which only `moved` left their place: the whole block
    /// travels together, and only a base that moved leaves layers behind.
    pub(crate) fn gathered(doc: &Document, block: &[LayerId], moved: &[LayerId]) -> Self {
        if moved.is_empty() {
            return Self::default();
        }
        let mut before = Self::read(doc, block);
        let lost = Self::read(doc, moved).left;
        before.left.retain(|id| lost.contains(id));
        before
    }

    fn group(&self, id: LayerId) -> &[LayerId] {
        self.groups.iter().find(|(m, _)| *m == id).map_or(&[], |(_, g)| g)
    }
}

fn set_clipped(doc: &mut Document, id: LayerId, clipped: bool) {
    if let Some(l) = doc.layer_mut(id) {
        l.clipped = clipped;
    }
}

/// After `placed` were added or moved (`before` read before they moved; default for new layers):
/// each placed layer joins or leaves clip groups by rules 1–2, topmost first so a run of placed
/// layers joins together, or is clipped anyway when `force` (New Layer's Use Previous Layer to
/// Create Clipping Mask). Then the layers that lost their base are released (rule 3), and any
/// clipped layer with nothing below it (rule 4).
pub(crate) fn settle(doc: &mut Document, placed: &[LayerId], before: &Before, force: bool) {
    let mut order: Vec<(Vec<usize>, LayerId)> = placed.iter().filter_map(|&id| Some((doc.path_of(id)?, id))).collect();
    // Paths sort bottom to top within a sibling list: walk them from the top.
    order.sort();
    // What was clipped on arrival: layers lifted with a filter layer are judged again from this.
    let arrived: Vec<LayerId> = placed.iter().copied().filter(|&id| doc.layer(id).is_some_and(|l| l.clipped)).collect();
    for (_, id) in order.into_iter().rev() {
        let joins = joins_group(doc, id, before);
        if is_filter(doc, id) {
            // A filter layer is never clipped (#11408): landing in a clip group, it goes above
            // that group instead, which keeps its base, as a new filter layer does. The placed
            // layers directly above it go with it, so the moved block keeps its order.
            if joins {
                let lifted = lift_past_clipped(doc, id, placed);
                // What they took on in the slot they left must not clip the ones above them.
                for &above in &lifted {
                    set_clipped(doc, above, arrived.contains(&above));
                }
                for &above in lifted.iter().rev() {
                    let joins = joins_group(doc, above, before);
                    let filter = is_filter(doc, above);
                    set_clipped(doc, above, !filter && (force || joins || stays_clipped(doc, above, before)));
                }
            }
            set_clipped(doc, id, false);
            continue;
        }
        set_clipped(doc, id, force || joins || stays_clipped(doc, id, before));
    }
    for &id in &before.left {
        if !placed.contains(&id) {
            set_clipped(doc, id, false);
        }
    }
    release_orphans(doc);
}

fn is_filter(doc: &Document, id: LayerId) -> bool {
    doc.layer(id).is_some_and(|l| matches!(l.content, LayerContent::Filter(_)))
}

/// Rule 1: the layer directly above `id` is clipped and not one of its own group travelling with it.
fn joins_group(doc: &Document, id: LayerId, before: &Before) -> bool {
    let group = before.group(id);
    neighbour(doc, id, 1).is_some_and(|a| a.clipped && !(before.moving.contains(&a.id) && group.contains(&a.id)))
}

/// Rule 2: a clipped layer moved still sits on a clip group.
fn stays_clipped(doc: &Document, id: LayerId, before: &Before) -> bool {
    let group = before.group(id);
    before.clipped.contains(&id) && neighbour(doc, id, -1).is_some_and(|b| b.clipped || group.contains(&b.id))
}

/// Move `id`, with the `placed` layers directly above it among its siblings, up past the run of
/// clipped layers that sits on top of them, keeping their order. Returns the placed layers that
/// went with `id`, bottom to top. When nothing but placed layers is clipped above `id`, `id` alone
/// goes above the clipped run.
fn lift_past_clipped(doc: &mut Document, id: LayerId, placed: &[LayerId]) -> Vec<LayerId> {
    let Some(path) = doc.path_of(id) else { return Vec::new() };
    let Some((&idx, parent)) = path.split_last() else { return Vec::new() };
    let list = if parent.is_empty() { Some(&mut *doc.layers) } else { doc.layer_at_mut(parent).and_then(Layer::children_mut) };
    let Some(list) = list else { return Vec::new() };
    if idx >= list.len() {
        return Vec::new();
    }
    let with: Vec<LayerId> = list.iter().skip(idx + 1).map(|l| l.id).take_while(|id| placed.contains(id)).collect();
    let block = with.len() + 1;
    let run = list.iter().skip(idx + block).take_while(|l| l.clipped).count();
    if run > 0 {
        list[idx..idx + block + run].rotate_left(block);
        return with;
    }
    let run = list.iter().skip(idx + 1).take_while(|l| l.clipped).count();
    if run > 0 {
        let layer = list.remove(idx);
        list.insert(idx + run, layer);
    }
    Vec::new()
}

/// Before [`settle`], for layers gathered into `block` (bottom to top): above a filter layer of the block, release a
/// clipped one unless the layer right below it is of its old clip group. Left clipped, it would send the filter above
/// it (#11408), out of the block's order. A released layer leaves `before`'s clipped ones, so rule 2 doesn't clip it
/// again. `old` is the document before the move.
pub(crate) fn release_above_filters(old: &Document, doc: &mut Document, block: &[LayerId], before: &mut Before) {
    let mut above_filter = false;
    for pair in block.windows(2) {
        let (below, id) = (pair[0], pair[1]);
        above_filter |= is_filter(doc, below);
        if above_filter && !group_of(old, id).contains(&below) {
            set_clipped(doc, id, false);
            before.clipped.retain(|&clipped| clipped != id);
        }
    }
}

/// Rule 4: release the clipped layers at the bottom of a sibling list (nothing below to clip to).
/// The compositor already draws such a run unclipped, so this changes no pixels. Every list is
/// visited once from an explicit stack, so a deep document can't recurse without bound.
pub(crate) fn release_orphans(doc: &mut Document) {
    let mut stack: Vec<&mut Vec<Layer>> = vec![&mut doc.layers];
    while let Some(list) = stack.pop() {
        for l in list.iter_mut().take_while(|l| l.clipped) {
            l.clipped = false;
        }
        for l in list {
            if let Some(ch) = l.children_mut() {
                stack.push(ch);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use crate::Session;

    /// A document holding `spec` (bottom to top, `*` = clipped) above its Background.
    fn stack(spec: &str) -> Session {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
        for name in spec.split_whitespace() {
            let id = s.execute("layer.new.layer", json!({"name": name.trim_end_matches('*')})).unwrap()["layer"].clone();
            if name.ends_with('*') {
                s.execute("layer.setProps", json!({"layer": id, "clipped": true})).unwrap();
            }
        }
        assert_eq!(shown(&s), spec);
        s
    }

    /// The stack above the Background, as [`stack`] writes it.
    fn shown(s: &Session) -> String {
        let doc = &s.active().unwrap().doc;
        let names = doc.layers.iter().skip(1).map(|l| format!("{}{}", l.name, if l.clipped { "*" } else { "" }));
        names.collect::<Vec<_>>().join(" ")
    }

    fn id(s: &Session, name: &str) -> Value {
        let doc = &s.active().unwrap().doc;
        json!(doc.walk().into_iter().find(|(_, _, l)| l.name == name).unwrap().2.id.0)
    }

    fn run(s: &mut Session, cmd: &str, p: Value) {
        s.execute(cmd, p).unwrap_or_else(|e| panic!("{cmd}: {e}"));
    }

    fn select(s: &mut Session, name: &str) {
        let l = id(s, name);
        run(s, "layer.select", json!({"layer": l}));
    }

    /// New Layer joins the clip group it lands in (#2203 rows 1–6).
    #[test]
    fn new_layer_joins_the_group_it_lands_in() {
        for (spec, active, want) in [("B C*", "B", "B N* C*"), ("B C*", "C", "B C* N"), ("B C1* C2*", "C1", "B C1* N* C2*"), ("B U", "B", "B N U")] {
            let mut s = stack(spec);
            select(&mut s, active);
            run(&mut s, "layer.new.layer", json!({"name": "N"}));
            assert_eq!(shown(&s), want, "{spec}, {active} active");
        }
        // Use Previous Layer to Create Clipping Mask.
        let mut s = stack("B");
        run(&mut s, "layer.new.layer", json!({"name": "N", "clipToPrevious": true}));
        assert_eq!(shown(&s), "B N*");
        // The report: three new layers with the base active all join its group.
        let mut s = stack("tpl Cont*");
        for n in ["L1", "L2", "L3"] {
            select(&mut s, "tpl");
            run(&mut s, "layer.new.layer", json!({"name": n}));
        }
        assert_eq!(shown(&s), "tpl L3* L2* L1* Cont*");
    }

    /// Duplicate Layer releases the clipped layers above the copies, which keep the clipping of their sources (#32898).
    #[test]
    fn duplicate_layer_releases_the_clipped_layers_above_the_copies() {
        for (selected, want) in [
            (vec!["B"], "B B copy C1 C2"),
            (vec!["C1"], "B C1* C1 copy* C2"),
            (vec!["B", "C1"], "B C1* B copy C1 copy* C2"),
            (vec!["B", "C1", "C2"], "B C1* C2* B copy C1 copy* C2 copy*"),
        ] {
            let mut s = stack("B C1* C2*");
            for (i, name) in selected.iter().enumerate() {
                let l = id(&s, name);
                run(&mut s, "layer.select", json!({"layer": l, "mode": if i == 0 { "replace" } else { "add" }}));
            }
            run(&mut s, "layer.duplicate", json!({}));
            assert_eq!(shown(&s), want, "{selected:?}");
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(shown(&s), "B C1* C2*", "{selected:?}: undo");
        }
        // An artboard in the selection puts each copy right above its original; the ordinary copies still release the
        // unselected clipped layers above them, and the selected originals keep their clipping.
        // Once the run lost a layer, the kept layers above it are released too: they would clip to the released one.
        for (selected, want) in [
            (vec!["B"], "B B copy C1 C2 Board Board copy"),
            (vec!["B", "C1"], "B B copy C1* C1 copy* C2 Board Board copy"),
            (vec!["B", "C2"], "B B copy C1 C2 C2 copy Board Board copy"),
        ] {
            let mut s = stack("B C1* C2*");
            run(&mut s, "layer.new.artboard", json!({"name": "Board", "rect": [0, 0, 8, 8], "takeBackground": false}));
            let before = shown(&s);
            for (i, name) in selected.iter().chain(&["Board"]).enumerate() {
                let l = id(&s, name);
                run(&mut s, "layer.select", json!({"layer": l, "mode": if i == 0 { "replace" } else { "add" }}));
            }
            run(&mut s, "layer.duplicate", json!({"inPlace": true}));
            assert_eq!(shown(&s), want, "{selected:?} with an artboard");
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(shown(&s), before, "{selected:?} with an artboard: undo");
        }
        // Into another document, as the dialog sends it. A drag (no `centerOutside`) still joins the clip group.
        for (active, duplicate, want) in [("B", true, "B T U* C1 C2"), ("C1", true, "B C1* T U* C2"), ("B", false, "B T* U* C1* C2*")] {
            let mut s = stack("B C1* C2*");
            select(&mut s, active);
            run(&mut s, "file.new", json!({"width": 16, "height": 16}));
            let mut layers = Vec::new();
            for name in ["T", "U"] {
                layers.push(s.execute("layer.new.layer", json!({"name": name})).unwrap()["layer"].clone());
            }
            run(&mut s, "layer.setProps", json!({"layer": layers[1], "clipped": true}));
            run(&mut s, "layer.copyToDocument", json!({"document": 0, "layers": layers, "centerOutside": duplicate}));
            assert_eq!(shown(&s), want, "{active} active, duplicate {duplicate}");
        }
    }

    /// Bring Forward / Send Backward (rows 7–12).
    #[test]
    fn arrange_joins_and_leaves_groups() {
        for (spec, layer, cmd, times, want) in [
            ("B C1* C2* U", "U", "sendBackward", 1, "B C1* U* C2*"),
            ("B C1* C2* U", "U", "sendBackward", 2, "B U* C1* C2*"),
            ("B C* U", "C", "bringForward", 1, "B U C"),
            ("B C1* C2*", "C1", "bringForward", 1, "B C2* C1*"),
            // Photoshop also moves C below X here (`C X B`); the release is the same.
            ("X B C*", "C", "sendBackward", 1, "X C B"),
            // The base moves up into its own group: it joins it, and the layers it left go.
            ("B C1* C2*", "B", "bringForward", 1, "C1 B* C2"),
            ("B C1* C2* U", "U", "sendToBack", 1, "U B C1* C2*"),
            ("B C1* C2* U", "C1", "bringToFront", 1, "B C2* U C1"),
        ] {
            let mut s = stack(spec);
            for _ in 0..times {
                let l = id(&s, layer);
                run(&mut s, &format!("layer.arrange.{cmd}"), json!({"layer": l}));
            }
            assert_eq!(shown(&s), want, "{spec}: {cmd} {layer} ×{times}");
        }
    }

    /// Layers panel drags (rows 13–16), several layers at once, and ⌥-drag copies.
    #[test]
    fn reorder_joins_and_leaves_groups() {
        for (spec, layers, target, pos, want) in [
            ("B C1* C2* U", vec!["U"], "C1", "above", "B C1* U* C2*"),
            ("U B C1* C2*", vec!["U"], "C1", "above", "B C1* U* C2*"),
            ("B C1* C2* U", vec!["C1"], "U", "above", "B C2* U C1"),
            ("X B C1* C2*", vec!["C2"], "B", "below", "X C2 B C1*"),
            ("B C1* C2* U V", vec!["U", "V"], "C1", "above", "B C1* U* V* C2*"),
            ("X B C1* C2* U", vec!["B", "C1"], "U", "above", "X C2 U B C1*"),
        ] {
            let mut s = stack(spec);
            let ids: Vec<Value> = layers.iter().map(|n| id(&s, n)).collect();
            let t = id(&s, target);
            run(&mut s, "layer.moveTo", json!({"layers": ids, "target": t, "position": pos}));
            assert_eq!(shown(&s), want, "{spec}: {layers:?} {pos} {target}");
        }
        let mut s = stack("B C1* C2* U");
        let (u, c1) = (id(&s, "U"), id(&s, "C1"));
        run(&mut s, "layer.moveTo", json!({"layer": u, "target": c1, "position": "above", "copy": true}));
        assert_eq!(shown(&s), "B C1* U copy* C2* U");
    }

    /// Deleting a base releases its group (row 17); deleting a clipped layer keeps the rest.
    #[test]
    fn delete_releases_the_group_of_a_deleted_base() {
        let mut s = stack("X B C1* C2*");
        select(&mut s, "B");
        run(&mut s, "layer.delete", json!({}));
        assert_eq!(shown(&s), "X C1 C2");
        let mut s = stack("X B C1* C2*");
        let c1 = id(&s, "C1");
        run(&mut s, "layer.delete", json!({"layer": c1}));
        assert_eq!(shown(&s), "X B C2*");
        // Several selected: the base and one of its layers.
        let mut s = stack("X B C1* C2*");
        select(&mut s, "B");
        let c1 = id(&s, "C1");
        run(&mut s, "layer.select", json!({"layer": c1, "mode": "toggle"}));
        run(&mut s, "layer.delete", json!({}));
        assert_eq!(shown(&s), "X C2");
        // Each change is one history step.
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(shown(&s), "X B C1* C2*");
    }

    /// Layers dragged along with a filter layer into a clip group go above it with the filter: they are
    /// judged there, not by the clipping they took on in the slot they were dropped in.
    #[test]
    fn a_filter_layer_lifted_past_a_group_leaves_no_clipping_behind() {
        let mut s = stack("X U* B V C*");
        select(&mut s, "U");
        run(&mut s, "layer.newFilterLayer.blur.blur", json!({}));
        let filter = s.active().unwrap().active_layer.unwrap();
        s.edit("Rename", |doc, _| {
            doc.layer_mut(filter).unwrap().name = "F".into();
            Ok(())
        })
        .unwrap();
        assert_eq!(shown(&s), "X U* F B V C*");
        let ids: Vec<Value> = ["F", "B", "C"].iter().map(|n| id(&s, n)).collect();
        let x = id(&s, "X");
        run(&mut s, "layer.moveTo", json!({"layers": ids, "target": x, "position": "above"}));
        assert_eq!(shown(&s), "X U* F B C V");
    }

    /// A clipped run left at the bottom of a group has nothing to clip to: it is released (the
    /// compositor already draws it unclipped), wherever the edit happened.
    #[test]
    fn orphaned_clipped_layers_are_released() {
        let mut s = stack("A B U");
        let (a, b, u) = (id(&s, "A"), id(&s, "B"), id(&s, "U"));
        run(&mut s, "layer.select", json!({"layer": a}));
        run(&mut s, "layer.select", json!({"layer": b, "mode": "toggle"}));
        run(&mut s, "layer.groupLayers", json!({"name": "G"}));
        s.edit("orphans", |doc, _| {
            for l in doc.layers.iter_mut().flat_map(|g| g.children_mut().into_iter().flatten()) {
                l.clipped = true;
            }
            Ok(())
        })
        .unwrap();
        run(&mut s, "layer.arrange.sendBackward", json!({"layer": u}));
        let doc = &s.active().unwrap().doc;
        let g = doc.walk().into_iter().find(|(_, _, l)| l.name == "G").unwrap().2;
        assert!(g.children().unwrap().iter().all(|l| !l.clipped));
    }
}
