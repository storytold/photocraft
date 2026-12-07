//! Layer property deltas: the state a layer carries besides its pixels.
//!
//! A live session cannot send a whole `Layer` for a visibility toggle or a rename, and it cannot
//! let one actor's undo overwrite another actor's change to the same field. The six fields here —
//! `visible`, `opacity`, `blend`, `name`, `locks` and the sibling order — travel as a value that
//! names the state before the operation and the state after it. `apply` writes the after state
//! only when the document still holds the before state, and `UndoLog` checks the state the step
//! left before it reverts (ADR-0010 §3).
//!
//! Order is addressed by the sibling list of a parent (the root, or a group), not by one layer's
//! index: moving two layers past each other changes both indices, and applying the two one by one
//! would make the second delta see an index the first just moved. A list is also what undo can
//! compare as a whole. A layer that changes parent is a structural operation (adding it to a
//! group is not a property edit of either group's existing list), so `diff` emits no order delta
//! when the two documents hold different layer sets.

use std::collections::{BTreeMap, HashMap};

use photocraft_color::BlendMode;
use photocraft_doc::{Document, Layer, LayerId, Locks};

use crate::delta::ApplyError;

/// The side of a step a value is compared with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PropertySide {
    Before,
    After,
}

/// Which property a delta changes. Used by both `ApplyError` and `UndoRefusal` to name the field
/// that conflicted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PropertyKind {
    Visible,
    Opacity,
    Blend,
    Name,
    Locks,
    Order,
    /// A mask was added, removed or replaced (a structural delta, named here for the refusal).
    Mask,
    /// A smart object's contents were replaced (a structural delta, named here for the refusal).
    Smart,
    /// A layer's content kind changed (a structural delta, named here for the refusal).
    Content,
}

impl PropertyKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Visible => "visible",
            Self::Opacity => "opacity",
            Self::Blend => "blend",
            Self::Name => "name",
            Self::Locks => "locks",
            Self::Order => "order",
            Self::Mask => "mask",
            Self::Smart => "smart object",
            Self::Content => "content",
        }
    }
}

/// Where a layer sits: its parent group (`None` at the root) and its index among the siblings,
/// bottom-to-top exactly as [`Document::walk`] numbers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LayerOrder {
    pub parent: Option<LayerId>,
    pub index: usize,
}

/// One changed layer property. `before` and `after` are the values the operation saw and left.
#[derive(Clone, Debug, PartialEq)]
pub enum PropertyDelta {
    Visible {
        layer: LayerId,
        before: bool,
        after: bool,
    },
    Opacity {
        layer: LayerId,
        before: f32,
        after: f32,
    },
    Blend {
        layer: LayerId,
        before: BlendMode,
        after: BlendMode,
    },
    Name {
        layer: LayerId,
        before: String,
        after: String,
    },
    Locks {
        layer: LayerId,
        before: Locks,
        after: Locks,
    },
    /// The sibling list of `parent` (`None` = the root) changed. `before` and `after` hold the
    /// same layer ids in different orders; a different set is a structural operation instead and
    /// is not emitted by [`diff`](crate::diff).
    Order {
        parent: Option<LayerId>,
        before: Vec<LayerId>,
        after: Vec<LayerId>,
    },
}

impl PropertyDelta {
    /// The layer the delta belongs to, or `None` for an order delta (which belongs to a parent).
    pub fn layer(&self) -> Option<LayerId> {
        match self {
            Self::Visible { layer, .. }
            | Self::Opacity { layer, .. }
            | Self::Blend { layer, .. }
            | Self::Name { layer, .. }
            | Self::Locks { layer, .. } => Some(*layer),
            Self::Order { .. } => None,
        }
    }

    pub fn kind(&self) -> PropertyKind {
        match self {
            Self::Visible { .. } => PropertyKind::Visible,
            Self::Opacity { .. } => PropertyKind::Opacity,
            Self::Blend { .. } => PropertyKind::Blend,
            Self::Name { .. } => PropertyKind::Name,
            Self::Locks { .. } => PropertyKind::Locks,
            Self::Order { .. } => PropertyKind::Order,
        }
    }

    /// The same change with the two sides exchanged: what an undo (or redo) sends.
    pub fn swapped(&self) -> Self {
        match self {
            Self::Visible { layer, before, after } => Self::Visible { layer: *layer, before: *after, after: *before },
            Self::Opacity { layer, before, after } => Self::Opacity { layer: *layer, before: *after, after: *before },
            Self::Blend { layer, before, after } => Self::Blend { layer: *layer, before: *after, after: *before },
            Self::Name { layer, before, after } => Self::Name { layer: *layer, before: after.clone(), after: before.clone() },
            Self::Locks { layer, before, after } => Self::Locks { layer: *layer, before: *after, after: *before },
            Self::Order { parent, before, after } => Self::Order { parent: *parent, before: after.clone(), after: before.clone() },
        }
    }

    /// Whether the document holds the value this side of the delta names. A missing layer (or a
    /// missing parent group) does not match.
    pub fn matches(&self, doc: &Document, side: PropertySide) -> bool {
        match self {
            Self::Visible { layer, before, after } => {
                doc.layer(*layer).is_some_and(|l| l.visible == if side == PropertySide::Before { *before } else { *after })
            }
            Self::Opacity { layer, before, after } => {
                let expected = if side == PropertySide::Before { *before } else { *after };
                doc.layer(*layer).is_some_and(|l| same_opacity(l.opacity, expected))
            }
            Self::Blend { layer, before, after } => {
                doc.layer(*layer).is_some_and(|l| l.blend == if side == PropertySide::Before { *before } else { *after })
            }
            Self::Name { layer, before, after } => {
                let expected = if side == PropertySide::Before { before } else { after };
                doc.layer(*layer).is_some_and(|l| l.name == *expected)
            }
            Self::Locks { layer, before, after } => {
                doc.layer(*layer).is_some_and(|l| l.locks == if side == PropertySide::Before { *before } else { *after })
            }
            Self::Order { parent, before, after } => {
                let expected = if side == PropertySide::Before { before } else { after };
                sibling_ids(doc, *parent).is_some_and(|ids| same_relative_order(&ids, expected))
            }
        }
    }

    /// The refusal that names this delta's property when its value is neither the before nor the
    /// after state.
    pub(crate) fn conflict(&self) -> ApplyError {
        match self {
            Self::Order { parent, .. } => ApplyError::Order { parent: *parent },
            _ => ApplyError::PropertyConflict { layer: self.layer().unwrap_or(LayerId(0)), property: self.kind() },
        }
    }
}

fn same_opacity(a: f32, b: f32) -> bool {
    // `==` would report two NaNs as different; a property that was never touched must not
    // conflict because of a payload bit pattern. Normal values compare by value.
    a == b || (a.is_nan() && b.is_nan())
}

/// Whether two lists place their shared ids in the same relative order. Ids that only one list has
/// are structural (a create or a delete in the same step), not part of the reorder, so they do not
/// make the comparison fail. This is what lets an order delta that accompanies a structural edit
/// survive undo, after the inverse structure has removed or restored those ids.
fn same_relative_order(current: &[LayerId], expected: &[LayerId]) -> bool {
    let current_shared: Vec<LayerId> = current.iter().copied().filter(|id| expected.contains(id)).collect();
    let expected_shared: Vec<LayerId> = expected.iter().copied().filter(|id| current.contains(id)).collect();
    current_shared == expected_shared
}

/// The ordered sibling ids of `parent` (`None` = the root).
fn sibling_ids(doc: &Document, parent: Option<LayerId>) -> Option<Vec<LayerId>> {
    match parent {
        None => Some(doc.layers.iter().map(|l| l.id).collect()),
        Some(id) => Some(doc.layer(id)?.children()?.iter().map(|l| l.id).collect()),
    }
}

/// Every parent's ordered sibling list, from the document's own stack.
fn sibling_map(doc: &Document) -> BTreeMap<Option<LayerId>, Vec<LayerId>> {
    fn rec(layers: &[Layer], parent: Option<LayerId>, out: &mut BTreeMap<Option<LayerId>, Vec<LayerId>>) {
        for layer in layers {
            out.entry(parent).or_default().push(layer.id);
            if let Some(children) = layer.children() {
                rec(children, Some(layer.id), out);
            }
        }
    }
    let mut out = BTreeMap::new();
    rec(doc.layers.as_slice(), None, &mut out);
    out
}

/// Where `id` sits now.
pub fn order_of(doc: &Document, id: LayerId) -> Option<LayerOrder> {
    let path = doc.path_of(id)?;
    let (&index, parents) = path.split_last()?;
    let parent = if parents.is_empty() { None } else { Some(doc.layer_at(parents)?.id) };
    Some(LayerOrder { parent, index })
}

/// The property changes between two documents. Layers that appeared or disappeared are structural
/// and are carried by `ChangeSet::structure`; their fields are not separate property deltas.
pub(crate) fn diff(before: &Document, after: &Document, out: &mut Vec<PropertyDelta>) {
    for (_, _, old) in before.walk() {
        let Some(new) = after.layer(old.id) else { continue };
        if old.visible != new.visible {
            out.push(PropertyDelta::Visible { layer: old.id, before: old.visible, after: new.visible });
        }
        if !same_opacity(old.opacity, new.opacity) {
            out.push(PropertyDelta::Opacity { layer: old.id, before: old.opacity, after: new.opacity });
        }
        if old.blend != new.blend {
            out.push(PropertyDelta::Blend { layer: old.id, before: old.blend, after: new.blend });
        }
        if old.name != new.name {
            out.push(PropertyDelta::Name { layer: old.id, before: old.name.clone(), after: new.name.clone() });
        }
        if old.locks != new.locks {
            out.push(PropertyDelta::Locks { layer: old.id, before: old.locks, after: new.locks });
        }
    }

    // One delta per parent whose ordered list changed. When the parent's layer set differs between
    // the documents, a layer was added, removed or moved between groups: that is structural, and
    // the order delta would fight the structural operation rather than describe it.
    let old_lists = sibling_map(before);
    let new_lists = sibling_map(after);
    let mut emitted = std::collections::BTreeSet::new();
    for (_, _, old) in before.walk() {
        let Some(new) = after.layer(old.id) else { continue };
        let Some(old_order) = order_of(before, old.id) else { continue };
        let Some(new_order) = order_of(after, new.id) else { continue };
        if old_order.parent != new_order.parent || old_order.index == new_order.index || !emitted.insert(old_order.parent) {
            continue;
        }
        let (Some(old_list), Some(new_list)) = (old_lists.get(&old_order.parent), new_lists.get(&new_order.parent)) else {
            continue;
        };
        let (mut a, mut b) = (old_list.clone(), new_list.clone());
        a.sort_unstable();
        b.sort_unstable();
        if a == b {
            out.push(PropertyDelta::Order { parent: old_order.parent, before: old_list.clone(), after: new_list.clone() });
        }
    }
}

/// Apply one property delta to a document. Idempotent: a document that already holds the after
/// state is left alone, so redelivering the same operation costs nothing. Any other value is a
/// conflict, and the staged copy in [`crate::delta::apply`] keeps the caller's document unchanged.
pub(crate) fn apply(doc: &mut Document, delta: &PropertyDelta) -> Result<(), ApplyError> {
    if delta.matches(doc, PropertySide::After) {
        return Ok(());
    }
    if !delta.matches(doc, PropertySide::Before) {
        return Err(delta.conflict());
    }
    match delta {
        PropertyDelta::Visible { layer, after, .. } => doc.layer_mut(*layer).ok_or(ApplyError::NoLayer(*layer))?.visible = *after,
        PropertyDelta::Opacity { layer, after, .. } => doc.layer_mut(*layer).ok_or(ApplyError::NoLayer(*layer))?.opacity = *after,
        PropertyDelta::Blend { layer, after, .. } => doc.layer_mut(*layer).ok_or(ApplyError::NoLayer(*layer))?.blend = *after,
        PropertyDelta::Name { layer, after, .. } => doc.layer_mut(*layer).ok_or(ApplyError::NoLayer(*layer))?.name = after.clone(),
        PropertyDelta::Locks { layer, after, .. } => doc.layer_mut(*layer).ok_or(ApplyError::NoLayer(*layer))?.locks = *after,
        PropertyDelta::Order { parent, before, after } => reorder(doc, *parent, before, after)?,
    }
    Ok(())
}

fn reorder(doc: &mut Document, parent: Option<LayerId>, before: &[LayerId], after: &[LayerId]) -> Result<(), ApplyError> {
    let current = sibling_ids(doc, parent).ok_or(ApplyError::Order { parent })?;
    if current.as_slice() == after {
        return Ok(());
    }
    // Compare the relative order of the ids the receiver still has: a create or delete carried by
    // the same step is structural, and its id is not part of this reorder (and may already be gone
    // when undo applies the swapped delta after the inverse structure).
    if !same_relative_order(&current, before) {
        return Err(ApplyError::Order { parent });
    }
    let (mut a, mut b) = (before.to_vec(), after.to_vec());
    a.sort_unstable();
    b.sort_unstable();
    if a != b {
        return Err(ApplyError::Order { parent });
    }
    // Place the ids `after` names that the receiver holds, then keep any remaining structural ids
    // where they are (they belong to the create/delete half of the step, not to this list).
    let mut desired: Vec<LayerId> = after.iter().copied().filter(|id| current.contains(id)).collect();
    for id in &current {
        if !desired.contains(id) {
            desired.push(*id);
        }
    }
    if desired.len() != current.len() {
        return Err(ApplyError::Order { parent });
    }
    let siblings = siblings_mut(doc, parent).ok_or(ApplyError::Order { parent })?;
    let mut by_id: HashMap<LayerId, Layer> = std::mem::take(siblings).into_iter().map(|layer| (layer.id, layer)).collect();
    if by_id.len() != desired.len() {
        return Err(ApplyError::Order { parent });
    }
    let mut ordered = Vec::with_capacity(desired.len());
    for id in &desired {
        ordered.push(by_id.remove(id).ok_or(ApplyError::Order { parent })?);
    }
    *siblings = ordered;
    Ok(())
}

fn siblings_mut(doc: &mut Document, parent: Option<LayerId>) -> Option<&mut Vec<Layer>> {
    match parent {
        None => Some(&mut *doc.layers),
        Some(id) => doc.layer_mut(id)?.children_mut(),
    }
}
