//! Structural deltas: layers that appear, disappear or move, masks that are added or removed, and
//! smart-object contents that are replaced.
//!
//! Tile deltas answer "which pixels changed"; they cannot answer "there is a new layer". A live
//! session needs the second half for New Layer, Duplicate, Delete, Add Layer Mask, New Smart Object
//! and Edit Contents. This module carries those operations as values with a destination anchor and
//! the state on both sides, so applying one twice is free and applying one to a document another
//! actor has since reordered is refused rather than landing in the wrong place (ADR-0010 §3).
//!
//! Placement is anchored by id, not by index: `Create` and `Move` say "above this sibling" (or the
//! bottom of a parent), the same rule `Document::insert_above` uses. An index would be wrong the
//! moment another actor inserts or removes a sibling above it; an anchor either still exists or the
//! operation is refused with [`ApplyError::Order`].
//!
//! New layers must carry an id from [`crate::ids::LayerIdIssuer`], not one minted by
//! `LayerId::fresh` on the client: two replicas' process counters would collide. The adapter
//! records the id the operation carries; it does not renumber a delivered delta.

use std::collections::BTreeSet;

use photocraft_doc::{Document, Layer, LayerContent, LayerId, LayerMask, SmartObject};
use photocraft_raster::Surface;

use crate::delta::{ApplyError, DiffError};
use crate::ids::{Part, TileAddr};
use crate::props::{order_of, PropertyKind, PropertySide};

/// One structural change. Every variant names the state before the operation so the server can
/// refuse it when another actor got there first, and the state after it so a redelivery is a
/// no-op.
#[derive(Clone, Debug, PartialEq)]
pub enum StructuralDelta {
    /// A layer (with its subtree, pixels and mask) appears above `above` in `parent`, or at the
    /// bottom of `parent` when `above` is `None`.
    Create {
        layer: Box<Layer>,
        parent: Option<LayerId>,
        above: Option<LayerId>,
    },
    /// The layer and its subtree are gone.
    Delete { layer: LayerId, parent: Option<LayerId> },
    /// The layer changes parent. `from_above` and `to_above` anchor it in each stack.
    Move {
        layer: LayerId,
        from_parent: Option<LayerId>,
        from_above: Option<LayerId>,
        to_parent: Option<LayerId>,
        to_above: Option<LayerId>,
    },
    /// A mask is added, removed or replaced. The surface travels whole: a mask is a structural
    /// part, not a layer field, and the increment that adds it has no prior tile state to patch.
    Mask {
        layer: LayerId,
        before: Option<LayerMask>,
        after: Option<LayerMask>,
    },
    /// A smart object's source, transform, filters or rendered cache changed.
    Smart {
        layer: LayerId,
        before: Box<SmartObject>,
        after: Box<SmartObject>,
    },
    /// The layer's content kind changed (for example Raster → Smart Object), so the old surface
    /// and the new one are not the same part.
    Content {
        layer: LayerId,
        before: Box<LayerContent>,
        after: Box<LayerContent>,
    },
}

impl StructuralDelta {
    /// The layer the delta belongs to.
    pub fn layer(&self) -> LayerId {
        match self {
            Self::Create { layer, .. } => layer.id,
            Self::Delete { layer, .. }
            | Self::Move { layer, .. }
            | Self::Mask { layer, .. }
            | Self::Smart { layer, .. }
            | Self::Content { layer, .. } => *layer,
        }
    }

    /// The refusal that names this delta when the document holds neither side of it.
    pub(crate) fn conflict(&self) -> ApplyError {
        match self {
            Self::Create { layer, .. } => ApplyError::Structure { layer: layer.id },
            Self::Move { layer, .. } => ApplyError::Structure { layer: *layer },
            Self::Delete { layer, .. } => ApplyError::NoLayer(*layer),
            Self::Mask { layer, .. } => ApplyError::PropertyConflict { layer: *layer, property: PropertyKind::Mask },
            Self::Smart { layer, .. } => ApplyError::PropertyConflict { layer: *layer, property: PropertyKind::Smart },
            Self::Content { layer, .. } => ApplyError::PropertyConflict { layer: *layer, property: PropertyKind::Content },
        }
    }
}

fn sibling_ids(doc: &Document, parent: Option<LayerId>) -> Option<Vec<LayerId>> {
    match parent {
        None => Some(doc.layers.iter().map(|l| l.id).collect()),
        Some(id) => Some(doc.layer(id)?.children()?.iter().map(|l| l.id).collect()),
    }
}

fn parent_of(doc: &Document, id: LayerId) -> Option<Option<LayerId>> {
    order_of(doc, id).map(|order| order.parent)
}

/// The sibling directly below `id`, or `None` when `id` is the bottom of its parent.
fn below(doc: &Document, id: LayerId) -> Option<Option<LayerId>> {
    let order = order_of(doc, id)?;
    let list = sibling_ids(doc, order.parent)?;
    Some(order.index.checked_sub(1).map(|i| list[i]))
}

/// A mask delta is for presence and mask settings only: painting the mask surface is an ordinary
/// tile patch, and replacing the whole mask because a brush touched it would cost a surface.
fn mask_metadata_changed(before: Option<&LayerMask>, after: Option<&LayerMask>) -> bool {
    match (before, after) {
        (None, None) => false,
        (Some(_), None) | (None, Some(_)) => true,
        (Some(a), Some(b)) => a.enabled != b.enabled || a.linked != b.linked || !same_f32(a.density, b.density) || !same_f32(a.feather, b.feather),
    }
}

fn same_f32(a: f32, b: f32) -> bool {
    a == b || (a.is_nan() && b.is_nan())
}

fn has_added_ancestor(doc: &Document, id: LayerId, added: &BTreeSet<LayerId>) -> bool {
    let mut parent = parent_of(doc, id).flatten();
    while let Some(current) = parent {
        if added.contains(&current) {
            return true;
        }
        parent = parent_of(doc, current).flatten();
    }
    false
}

/// Drop every descendant that already exists on the other side: it is placed by its own `Move`,
/// not cloned into the new parent. New descendants stay, recursively, because they travel with the
/// create.
fn keep_only_added(layer: &mut Layer, added: &BTreeSet<LayerId>) {
    if let Some(children) = layer.children_mut() {
        children.retain(|child| added.contains(&child.id));
        for child in children.iter_mut() {
            keep_only_added(child, added);
        }
    }
}

/// Collect the ids of a created subtree, refusing an id repeated inside the payload. A duplicate
/// would insert two layers that claim one identity.
fn collect_subtree_ids(layer: &Layer, seen: &mut BTreeSet<LayerId>) -> Result<(), ApplyError> {
    if !seen.insert(layer.id) {
        return Err(ApplyError::Structure { layer: layer.id });
    }
    if let Some(children) = layer.children() {
        for child in children {
            collect_subtree_ids(child, seen)?;
        }
    }
    Ok(())
}

/// The structural changes between two documents.
///
/// Only the topmost added and removed layers are emitted: a new group carries its children, and a
/// removed group's children disappear with it. A layer that exists on both sides but changed
/// parent is a `Move`; a mask that appeared, disappeared or changed its settings is one `Mask`
/// (painting the mask surface stays a tile patch); a smart object that changed is one `Smart`; any
/// other kind change is `Content`.
pub(crate) fn diff(before: &Document, after: &Document) -> Result<Vec<StructuralDelta>, DiffError> {
    let before_ids: BTreeSet<LayerId> = before.walk().into_iter().map(|(_, _, l)| l.id).collect();
    let after_ids: BTreeSet<LayerId> = after.walk().into_iter().map(|(_, _, l)| l.id).collect();
    let added: BTreeSet<LayerId> = after_ids.difference(&before_ids).copied().collect();
    let removed: BTreeSet<LayerId> = before_ids.difference(&after_ids).copied().collect();

    let mut out = Vec::new();
    for (_, _, layer) in after.walk() {
        if !added.contains(&layer.id) || has_added_ancestor(after, layer.id, &added) {
            continue;
        }
        // A new group can enclose a layer that already existed: that child is not part of this
        // create, it moves in through its own `Move`. Cloning it here would leave a second copy
        // that the later move cannot remove.
        let mut payload: Layer = (*layer).clone();
        keep_only_added(&mut payload, &added);
        out.push(StructuralDelta::Create {
            layer: Box::new(payload),
            parent: parent_of(after, layer.id).flatten(),
            above: below(after, layer.id).flatten(),
        });
    }
    for (_, _, layer) in before.walk() {
        if !removed.contains(&layer.id) || has_added_ancestor(before, layer.id, &removed) {
            continue;
        }
        out.push(StructuralDelta::Delete { layer: layer.id, parent: parent_of(before, layer.id).flatten() });
    }

    for (_, _, old) in before.walk() {
        let Some(new) = after.layer(old.id) else { continue };
        let from_parent = parent_of(before, old.id).flatten();
        let to_parent = parent_of(after, new.id).flatten();
        if from_parent != to_parent {
            out.push(StructuralDelta::Move {
                layer: old.id,
                from_parent,
                from_above: below(before, old.id).flatten(),
                to_parent,
                to_above: below(after, new.id).flatten(),
            });
        }
        if mask_metadata_changed(old.mask.as_ref(), new.mask.as_ref()) {
            out.push(StructuralDelta::Mask { layer: old.id, before: old.mask.clone(), after: new.mask.clone() });
        }
        match (&old.content, &new.content) {
            (LayerContent::Smart(a), LayerContent::Smart(b)) if a != b => {
                out.push(StructuralDelta::Smart { layer: old.id, before: Box::new(a.clone()), after: Box::new(b.clone()) });
            }
            (a, b) if std::mem::discriminant(a) != std::mem::discriminant(b) => {
                out.push(StructuralDelta::Content { layer: old.id, before: Box::new(a.clone()), after: Box::new(b.clone()) });
            }
            _ => {}
        }
    }
    Ok(out)
}

/// Apply a batch of structural deltas in dependency order. A create or move whose destination
/// parent or anchor is produced by a later delta is retried after that delta lands, and deletions
/// run last so a layer moved out of a group survives its removal. Every `apply_*` validates before
/// it mutates, so a deferred delta leaves the document untouched and a retry is safe.
pub(crate) fn apply_set(doc: &mut Document, deltas: &[StructuralDelta]) -> Result<(), ApplyError> {
    let mut deferred: Vec<&StructuralDelta> = Vec::new();
    let mut deletes: Vec<&StructuralDelta> = Vec::new();
    for delta in deltas {
        match delta {
            StructuralDelta::Delete { .. } => deletes.push(delta),
            _ => deferred.push(delta),
        }
    }
    while !deferred.is_empty() {
        let mut progress = false;
        let mut blocked: Option<ApplyError> = None;
        let mut still = Vec::with_capacity(deferred.len());
        for delta in deferred {
            match apply(doc, delta) {
                Ok(()) => progress = true,
                Err(error) => {
                    blocked.get_or_insert(error);
                    still.push(delta);
                }
            }
        }
        if !progress {
            return Err(blocked.unwrap_or(ApplyError::Order { parent: None }));
        }
        deferred = still;
    }
    for delta in deletes {
        apply(doc, delta)?;
    }
    Ok(())
}

/// Apply one structural delta. Idempotent on the side the document already holds; otherwise a
/// placement or value another actor changed first is refused. The caller stages the document, so a
/// refusal never leaves a half-applied stack.
pub(crate) fn apply(doc: &mut Document, delta: &StructuralDelta) -> Result<(), ApplyError> {
    match delta {
        StructuralDelta::Create { layer, parent, above } => apply_create(doc, layer, *parent, *above),
        StructuralDelta::Delete { layer, parent } => apply_delete(doc, *layer, *parent),
        StructuralDelta::Move { layer, from_parent, from_above, to_parent, to_above } => {
            apply_move(doc, *layer, *from_parent, *from_above, *to_parent, *to_above)
        }
        StructuralDelta::Mask { layer, before, after } => apply_mask(doc, *layer, before, after),
        StructuralDelta::Smart { layer, before, after } => apply_smart(doc, *layer, before, after),
        StructuralDelta::Content { layer, before, after } => apply_content(doc, *layer, before, after),
    }
}

/// Force every tile of a surface to load now. A `Tile` whose scratch copy cannot be reloaded
/// compares equal to a zero placeholder, so a structural comparison must turn that into a refusal
/// rather than a match or a confirmed difference.
fn force_surface(surface: &Surface, layer: LayerId, part: Part) -> Result<(), ApplyError> {
    for (coord, tile) in surface.tiles() {
        tile.try_bytes().map_err(|error| ApplyError::Storage { addr: TileAddr { layer, part, coord: *coord }, error })?;
    }
    Ok(())
}

fn force_mask(mask: &Option<LayerMask>, layer: LayerId) -> Result<(), ApplyError> {
    if let Some(mask) = mask {
        force_surface(&mask.surface, layer, Part::Mask)?;
    }
    Ok(())
}

fn force_smart(smart: &SmartObject, layer: LayerId) -> Result<(), ApplyError> {
    if let Some(cache) = &smart.cache {
        force_surface(cache, layer, Part::Pixels)?;
    }
    if let Some(mask) = &smart.filter_mask {
        force_surface(&mask.surface, layer, Part::Mask)?;
    }
    Ok(())
}

fn force_content(content: &LayerContent, layer: LayerId) -> Result<(), ApplyError> {
    match content {
        LayerContent::Raster(surface) => force_surface(surface, layer, Part::Pixels),
        LayerContent::Smart(smart) => force_smart(smart, layer),
        _ => Ok(()),
    }
}

/// Read every pixel-bearing part of a layer (and its subtree) before comparing it.
fn force_layer(layer: &Layer) -> Result<(), ApplyError> {
    force_mask(&layer.mask, layer.id)?;
    if let Some(cache) = &layer.fill_cache {
        force_surface(&cache.surface, layer.id, Part::Pixels)?;
    }
    force_content(&layer.content, layer.id)?;
    if let Some(children) = layer.children() {
        for child in children {
            force_layer(child)?;
        }
    }
    Ok(())
}

/// Whether the document already holds `payload` (id, fields and declared descendants). Descendants
/// that the document has in addition to the payload are the existing layers that keep moving in,
/// so they are ignored here; the move deltas check those.
fn subtree_matches(doc: &Document, payload: &Layer) -> bool {
    let Some(current) = doc.layer(payload.id) else {
        return false;
    };
    let mut current_own: Layer = (*current).clone();
    let mut payload_own: Layer = (*payload).clone();
    if let Some(children) = current_own.children_mut() {
        children.clear();
    }
    if let Some(children) = payload_own.children_mut() {
        children.clear();
    }
    if current_own != payload_own {
        return false;
    }
    if let Some(children) = payload.children() {
        for child in children {
            if parent_of(doc, child.id) != Some(Some(payload.id)) || !subtree_matches(doc, child) {
                return false;
            }
        }
    }
    true
}

fn apply_create(doc: &mut Document, layer: &Layer, parent: Option<LayerId>, above: Option<LayerId>) -> Result<(), ApplyError> {
    let id = layer.id;
    if let Some(existing) = doc.layer(id) {
        force_layer(existing)?;
        force_layer(layer)?;
        if subtree_matches(doc, layer) && parent_of(doc, id) == Some(parent) && below(doc, id) == Some(above) {
            return Ok(());
        }
        return Err(ApplyError::Structure { layer: id });
    }
    if let Some(parent) = parent
        && doc.layer(parent).is_none()
    {
        return Err(ApplyError::NoLayer(parent));
    }
    // Every incoming id must be new: a descendant that already belongs to another layer would
    // create two layers with one identity. Exact redelivery of a present root was handled above.
    let mut incoming = BTreeSet::new();
    collect_subtree_ids(layer, &mut incoming)?;
    for other in &incoming {
        if doc.layer(*other).is_some() {
            return Err(ApplyError::Structure { layer: *other });
        }
    }
    let siblings = match parent {
        None => &mut *doc.layers,
        Some(parent) => doc.layer_mut(parent).and_then(|l| l.children_mut()).ok_or(ApplyError::NoGroup { layer: parent })?,
    };
    let at = match above {
        Some(anchor) => siblings.iter().position(|l| l.id == anchor).ok_or(ApplyError::Order { parent })? + 1,
        None => 0,
    };
    siblings.insert(at, layer.clone());
    Ok(())
}

fn apply_delete(doc: &mut Document, layer: LayerId, parent: Option<LayerId>) -> Result<(), ApplyError> {
    // An absent layer is an idempotent success: a redelivered delete is free. A present layer that
    // no longer sits under the parent the delta saw was moved by another actor first; removing it
    // here would take the moved layer (and any newer pixels) with it.
    match doc.layer(layer) {
        None => Ok(()),
        Some(_) if parent_of(doc, layer) != Some(parent) => Err(ApplyError::Structure { layer }),
        Some(_) => {
            let _ = doc.remove(layer);
            Ok(())
        }
    }
}

fn apply_move(
    doc: &mut Document,
    layer: LayerId,
    from_parent: Option<LayerId>,
    _from_above: Option<LayerId>,
    to_parent: Option<LayerId>,
    to_above: Option<LayerId>,
) -> Result<(), ApplyError> {
    let current_parent = parent_of(doc, layer).ok_or(ApplyError::NoLayer(layer))?;
    let current_below = below(doc, layer).ok_or(ApplyError::NoLayer(layer))?;
    if current_parent == to_parent && current_below == to_above {
        return Ok(());
    }
    // The source anchor can be stale when a batch of adjacent moves is applied in one order: moving
    // a sibling below this layer changes what `below` reports without moving this layer. The
    // parent is what the delta actually claims, so that is what is checked; `from_above` stays on
    // the wire for audit and for the exact idempotence check above.
    if current_parent != from_parent {
        return Err(ApplyError::Structure { layer });
    }
    if let Some(parent) = to_parent {
        match doc.layer(parent) {
            None => return Err(ApplyError::NoLayer(parent)),
            Some(l) if l.children().is_none() => return Err(ApplyError::NoGroup { layer: parent }),
            Some(_) => {}
        }
    }
    // Validate the destination anchor before removing: a deferred delta must not mutate the
    // document, so a retry starts from the same state.
    let destination = sibling_ids(doc, to_parent).ok_or(ApplyError::Order { parent: to_parent })?;
    let mut at = match to_above {
        Some(anchor) => destination.iter().position(|id| *id == anchor).ok_or(ApplyError::Order { parent: to_parent })? + 1,
        None => 0,
    };
    if current_parent == to_parent
        && let Some(position) = destination.iter().position(|id| *id == layer)
        && position < at
    {
        at -= 1;
    }
    let moved = doc.remove(layer).ok_or(ApplyError::NoLayer(layer))?;
    let siblings = match to_parent {
        None => &mut *doc.layers,
        Some(parent) => doc.layer_mut(parent).and_then(|l| l.children_mut()).ok_or(ApplyError::NoGroup { layer: parent })?,
    };
    siblings.insert(at, moved);
    Ok(())
}

fn apply_mask(doc: &mut Document, layer: LayerId, before: &Option<LayerMask>, after: &Option<LayerMask>) -> Result<(), ApplyError> {
    let current = doc.layer(layer).ok_or(ApplyError::NoLayer(layer))?.mask.clone();
    force_mask(&current, layer)?;
    force_mask(before, layer)?;
    force_mask(after, layer)?;
    if current == *after {
        return Ok(());
    }
    if current != *before {
        return Err(ApplyError::PropertyConflict { layer, property: PropertyKind::Mask });
    }
    doc.layer_mut(layer).ok_or(ApplyError::NoLayer(layer))?.mask = after.clone();
    Ok(())
}

fn apply_smart(doc: &mut Document, layer: LayerId, before: &SmartObject, after: &SmartObject) -> Result<(), ApplyError> {
    let current = doc.layer(layer).ok_or(ApplyError::NoLayer(layer))?;
    let LayerContent::Smart(current) = &current.content else {
        return Err(ApplyError::PropertyConflict { layer, property: PropertyKind::Smart });
    };
    force_smart(current, layer)?;
    force_smart(before, layer)?;
    force_smart(after, layer)?;
    if current == after {
        return Ok(());
    }
    if current != before {
        return Err(ApplyError::PropertyConflict { layer, property: PropertyKind::Smart });
    }
    doc.layer_mut(layer).ok_or(ApplyError::NoLayer(layer))?.content = LayerContent::Smart(after.clone());
    Ok(())
}

fn apply_content(doc: &mut Document, layer: LayerId, before: &LayerContent, after: &LayerContent) -> Result<(), ApplyError> {
    let current = &doc.layer(layer).ok_or(ApplyError::NoLayer(layer))?.content;
    force_content(current, layer)?;
    force_content(before, layer)?;
    force_content(after, layer)?;
    if current == after {
        return Ok(());
    }
    if current != before {
        return Err(ApplyError::PropertyConflict { layer, property: PropertyKind::Content });
    }
    doc.layer_mut(layer).ok_or(ApplyError::NoLayer(layer))?.content = after.clone();
    Ok(())
}

/// A structural delta as recorded in an undo step: the wire delta plus what only the author's
/// document can supply. A `Delete` travels as an id (the pixels need not go on the wire), but undo
/// has to put the exact subtree back, so the step keeps it and the anchor it sat above.
#[derive(Clone, Debug)]
pub struct StructuralStep {
    pub delta: StructuralDelta,
    pub removed: Option<Layer>,
    pub below: Option<LayerId>,
}

impl StructuralStep {
    /// Record `delta` against the document before the operation.
    pub(crate) fn record(delta: StructuralDelta, before: &Document) -> Result<Self, DiffError> {
        match &delta {
            StructuralDelta::Delete { layer, .. } => {
                let removed = before.layer(*layer).cloned().ok_or_else(|| DiffError(format!("deleted layer {} is not in the before document", layer.0)))?;
                let below = below(before, *layer).flatten();
                Ok(Self { delta, removed: Some(removed), below })
            }
            _ => Ok(Self { delta, removed: None, below: None }),
        }
    }

    /// Whether the document holds `side` of the step. Pixel-bearing deltas compare only after every
    /// tile has loaded, so a scratch read failure is a refusal rather than a false match.
    pub(crate) fn matches(&self, doc: &Document, side: PropertySide) -> Result<bool, ApplyError> {
        let matched = match (&self.delta, side) {
            (StructuralDelta::Create { layer, parent, above }, PropertySide::After) => match doc.layer(layer.id) {
                Some(current) => {
                    force_layer(current)?;
                    force_layer(layer)?;
                    subtree_matches(doc, layer) && parent_of(doc, current.id) == Some(*parent) && below(doc, current.id) == Some(*above)
                }
                None => false,
            },
            (StructuralDelta::Create { layer, .. }, PropertySide::Before) => doc.layer(layer.id).is_none(),
            (StructuralDelta::Delete { layer, parent }, PropertySide::Before) => match (self.removed.as_ref(), doc.layer(*layer)) {
                (Some(removed), Some(current)) => {
                    force_layer(current)?;
                    force_layer(removed)?;
                    current == removed && parent_of(doc, *layer) == Some(*parent)
                }
                _ => false,
            },
            (StructuralDelta::Delete { layer, .. }, PropertySide::After) => doc.layer(*layer).is_none(),
            (StructuralDelta::Move { layer, from_parent, from_above, .. }, PropertySide::Before) => {
                parent_of(doc, *layer) == Some(*from_parent) && below(doc, *layer) == Some(*from_above)
            }
            (StructuralDelta::Move { layer, to_parent, to_above, .. }, PropertySide::After) => {
                parent_of(doc, *layer) == Some(*to_parent) && below(doc, *layer) == Some(*to_above)
            }
            (StructuralDelta::Mask { layer, before, after }, side) => {
                let expected = if side == PropertySide::Before { before } else { after };
                match doc.layer(*layer) {
                    Some(current) => {
                        force_mask(&current.mask, *layer)?;
                        force_mask(expected, *layer)?;
                        current.mask == *expected
                    }
                    None => false,
                }
            }
            (StructuralDelta::Smart { layer, before, after }, side) => {
                let expected = if side == PropertySide::Before { before } else { after };
                match doc.layer(*layer) {
                    Some(current) => {
                        if let LayerContent::Smart(current) = &current.content {
                            force_smart(current, *layer)?;
                            force_smart(&**expected, *layer)?;
                            current == &**expected
                        } else {
                            false
                        }
                    }
                    None => false,
                }
            }
            (StructuralDelta::Content { layer, before, after }, side) => {
                let expected = if side == PropertySide::Before { before } else { after };
                match doc.layer(*layer) {
                    Some(current) => {
                        force_content(&current.content, *layer)?;
                        force_content(&**expected, *layer)?;
                        &current.content == &**expected
                    }
                    None => false,
                }
            }
        };
        Ok(matched)
    }

    /// The delta that undoes this step. `None` only if a `Delete` was recorded without its subtree,
    /// which [`Self::record`] refuses; the caller turns that into a refusal rather than guessing a
    /// layer to restore.
    pub(crate) fn inverse(&self) -> Option<StructuralDelta> {
        Some(match &self.delta {
            StructuralDelta::Create { layer, parent, .. } => StructuralDelta::Delete { layer: layer.id, parent: *parent },
            StructuralDelta::Delete { layer, parent } => StructuralDelta::Create {
                layer: Box::new(self.removed.clone()?),
                parent: *parent,
                above: self.below,
            },
            StructuralDelta::Move { layer, from_parent, from_above, to_parent, to_above } => StructuralDelta::Move {
                layer: *layer,
                from_parent: *to_parent,
                from_above: *to_above,
                to_parent: *from_parent,
                to_above: *from_above,
            },
            StructuralDelta::Mask { layer, before, after } => {
                StructuralDelta::Mask { layer: *layer, before: after.clone(), after: before.clone() }
            }
            StructuralDelta::Smart { layer, before, after } => {
                StructuralDelta::Smart { layer: *layer, before: after.clone(), after: before.clone() }
            }
            StructuralDelta::Content { layer, before, after } => {
                StructuralDelta::Content { layer: *layer, before: after.clone(), after: before.clone() }
            }
        })
    }
}
