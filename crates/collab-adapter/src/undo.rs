//! Per-actor inverse history.
//!
//! `photocraft-ops` keeps whole-document snapshots so one person can step back through everything
//! they did. A live session needs the other order: the step that undoes actor A must not undo
//! actor B (TASK §6, ADR-0010). This log keeps a stack per actor and, for every tile a step
//! touched, the indices and packed before/after values of the changed pixels; undo builds the
//! inverse delta, checks that those pixels still hold the values the step left, and hands the delta
//! back to the session as a new operation. The v1 check
//! compares values, not provenance: another actor that changes a pixel and then restores the same
//! value is not detected (the per-pixel version that would catch it is a follow-up, like the
//! shared contract's operation provenance).

use std::collections::BTreeMap;

use photocraft_color::PixelFormat;
use photocraft_doc::Document;

use crate::delta::{
    ApplyError, ChangeSet, DiffError, SurfaceAddr, TileDelta, TileImage, TilePatch, apply, changed_indices, image_patch, images, tile_image,
};
use crate::ids::TileAddr;
use crate::props::{PropertyDelta, PropertyKind, PropertySide};
use crate::structure::StructuralStep;

/// One participant, as the server names it (`sub` from the JWT, ADR-0008 §7). The adapter does
/// not invent identity: the caller passes the actor the session was authenticated as.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Actor(pub u64);

/// One tile of one step: only the pixel values the step changed, packed in `indices` order, plus
/// the surface metadata needed to read them. Two full tiles per step would retain megabytes for a
/// sparse stroke; the changed pixels are what the conflict check and the inverse actually use.
#[derive(Clone, Debug)]
pub struct TileStep {
    pub addr: TileAddr,
    pub format: PixelFormat,
    pub default: Vec<u8>,
    /// Pixel indices this step changed inside the tile; undo touches only these.
    pub indices: Vec<u32>,
    /// Packed values at `indices` before the step, `indices.len() * bpp` bytes.
    pub before: Vec<u8>,
    /// Packed values at `indices` after the step, `indices.len() * bpp` bytes.
    pub after: Vec<u8>,
}

/// One undoable step: the operation it came from, every tile it touched, every structural change
/// it made and every field it changed.
#[derive(Clone, Debug, Default)]
pub struct UndoStep {
    /// The session operation number the step was recorded from, for the journal and for audit.
    pub op: u64,
    pub tiles: Vec<TileStep>,
    /// Layers created, deleted or moved, masks and smart objects. The wire delta plus the deleted
    /// subtree, which only this document had.
    pub structure: Vec<StructuralStep>,
    /// Field values with the same before/after pair the operation carried. Undo swaps them and
    /// checks each field against the state the step left.
    pub properties: Vec<PropertyDelta>,
}

#[derive(Clone, Debug, Default)]
pub struct ActorHistory {
    undo: Vec<UndoStep>,
    redo: Vec<UndoStep>,
}

impl ActorHistory {
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }
    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }
    /// The undo steps, oldest first (for diagnostics and tests).
    pub fn undo_steps(&self) -> &[UndoStep] {
        &self.undo
    }
    /// The redo steps, oldest first.
    pub fn redo_steps(&self) -> &[UndoStep] {
        &self.redo
    }
}

/// Why an undo or redo did not happen. A refusal never changes the document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UndoRefusal {
    /// This actor has nothing to undo or redo.
    Empty,
    /// The tile no longer holds the value the step left; ADR-0010 §3 asks for a partial refusal,
    /// not a silent overwrite. The check compares values, so an intervening change that restored
    /// the same value is not detected in v1.
    Conflict { addr: TileAddr },
    /// Another actor changed the layer field after the step. Undo refuses that field instead of
    /// overwriting the newer value.
    PropertyConflict { layer: photocraft_doc::LayerId, property: PropertyKind },
    /// Another actor reordered the same group's siblings after the step.
    OrderConflict { parent: Option<photocraft_doc::LayerId> },
    /// A tile's pixels could not be read (scratch disk failure), so the check cannot be made.
    Unreadable(String),
    /// The document no longer has the layer or surface the step touched.
    Apply(ApplyError),
}

impl std::fmt::Display for UndoRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UndoRefusal::Empty => write!(f, "nothing to undo"),
            UndoRefusal::Conflict { addr } => write!(f, "tile {}x{} of layer {} changed after the step", addr.coord.tx, addr.coord.ty, addr.layer.0),
            UndoRefusal::PropertyConflict { layer, property } => {
                write!(f, "layer {}: {} changed after the step", layer.0, property.name())
            }
            UndoRefusal::OrderConflict { parent } => match parent {
                Some(id) => write!(f, "the layer order of group {} changed after the step", id.0),
                None => write!(f, "the root layer order changed after the step"),
            },
            UndoRefusal::Unreadable(why) => write!(f, "tile pixels unreadable: {why}"),
            UndoRefusal::Apply(why) => write!(f, "cannot apply the inverse: {why}"),
        }
    }
}

impl std::error::Error for UndoRefusal {}

impl From<DiffError> for UndoRefusal {
    fn from(error: DiffError) -> Self {
        UndoRefusal::Unreadable(error.0)
    }
}

impl From<ApplyError> for UndoRefusal {
    fn from(error: ApplyError) -> Self {
        UndoRefusal::Apply(error)
    }
}

/// A per-actor undo and redo log.
#[derive(Clone, Debug)]
pub struct UndoLog {
    actors: BTreeMap<Actor, ActorHistory>,
    /// Steps kept per actor (ADR-0010 §4 names 200 as the default).
    pub max_steps: usize,
}

impl Default for UndoLog {
    fn default() -> Self {
        Self::new(200)
    }
}

impl UndoLog {
    pub fn new(max_steps: usize) -> Self {
        Self { actors: BTreeMap::new(), max_steps: max_steps.max(1) }
    }

    pub fn history(&self, actor: Actor) -> Option<&ActorHistory> {
        self.actors.get(&actor)
    }

    /// Record the step an operation left: the tiles in `change`, read from the documents before
    /// and after it, and its structural deltas (a deleted subtree is read from `before`). A change
    /// with no undoable content still clears the actor's redo stack; only a fully empty change is
    /// a no-op. Recording also clears redo, as a new edit does in any editor.
    pub fn record(&mut self, actor: Actor, op: u64, before: &Document, change: &ChangeSet, after: &Document) -> Result<(), DiffError> {
        let mut addrs: Vec<TileAddr> = change.tiles.iter().map(TileDelta::addr).collect();
        addrs.sort_unstable();
        addrs.dedup();
        let tiles: Vec<TileStep> = if addrs.is_empty() {
            Vec::new()
        } else {
            let old = images(before, &addrs)?;
            let new = images(after, &addrs)?;
            old.into_iter()
                .zip(new)
                .map(|((addr, before_image), (after_addr, after_image))| {
                    debug_assert_eq!(addr, after_addr);
                    // Keep the changed pixels, not two full tiles: a sparse stroke across twenty
                    // tiles must not retain ten mebibytes of untouched pixels per step.
                    let indices = changed_indices(&before_image, &after_image);
                    let before = image_patch(&before_image, &indices).pixels;
                    let after = image_patch(&after_image, &indices).pixels;
                    TileStep { addr, format: after_image.format, default: after_image.default, indices, before, after }
                })
                .collect()
        };
        let structure: Vec<StructuralStep> = change.structure.iter().cloned().map(|delta| StructuralStep::record(delta, before)).collect::<Result<_, _>>()?;
        if tiles.is_empty() && structure.is_empty() && change.properties.is_empty() {
            // A surface-default-only change has no inverse yet, but it is still a new edit: it
            // invalidates redo, as any edit does. Only an actually empty change is a no-op.
            if !change.is_empty() {
                self.actors.entry(actor).or_default().redo.clear();
            }
            return Ok(());
        }
        let history = self.actors.entry(actor).or_default();
        history.undo.push(UndoStep { op, tiles, structure, properties: change.properties.clone() });
        history.redo.clear();
        let over = history.undo.len().saturating_sub(self.max_steps);
        if over > 0 {
            history.undo.drain(..over);
        }
        Ok(())
    }

    /// Build and apply the inverse of the actor's last step and return it, so the caller can put
    /// it on the wire as a new operation (ADR-0010 §2). The step moves to the actor's redo stack
    /// only when the document accepted it.
    pub fn undo(&mut self, actor: Actor, doc: &mut Document) -> Result<ChangeSet, UndoRefusal> {
        let step = {
            let history = self.actors.get(&actor).ok_or(UndoRefusal::Empty)?;
            history.undo.last().cloned().ok_or(UndoRefusal::Empty)?
        };
        verify(doc, &step, Side::After)?;
        let set = inverse(&step, Side::Before)?;
        apply(doc, &set)?;
        let history = self.actors.entry(actor).or_default();
        history.undo.pop();
        history.redo.push(step);
        Ok(set)
    }

    /// Build the inverse of the actor's last step for a live session: the relay applies it, so the
    /// document here is not touched. The step moves to the redo stack at once and
    /// [`Self::restore_undo`] puts it back if the submission is refused.
    ///
    /// A caller that is not a relay uses [`Self::undo`], which applies and records in one step.
    pub fn prepare_undo(&mut self, actor: Actor, doc: &Document) -> Result<ChangeSet, UndoRefusal> {
        let step = {
            let history = self.actors.get(&actor).ok_or(UndoRefusal::Empty)?;
            history.undo.last().cloned().ok_or(UndoRefusal::Empty)?
        };
        verify(doc, &step, Side::After)?;
        let set = inverse(&step, Side::Before)?;
        let history = self.actors.entry(actor).or_default();
        history.undo.pop();
        history.redo.push(step);
        Ok(set)
    }

    /// Put back the step [`Self::prepare_undo`] moved, after the relay refused the submission.
    /// Returns whether a step was restored.
    pub fn restore_undo(&mut self, actor: Actor) -> bool {
        let Some(history) = self.actors.get_mut(&actor) else { return false };
        let Some(step) = history.redo.pop() else { return false };
        history.undo.push(step);
        true
    }

    /// Build the delta of the actor's last undone step for a live session, moving it back to the
    /// undo stack; [`Self::restore_redo`] reverses that when the relay refuses the submission.
    pub fn prepare_redo(&mut self, actor: Actor, doc: &Document) -> Result<ChangeSet, UndoRefusal> {
        let step = {
            let history = self.actors.get(&actor).ok_or(UndoRefusal::Empty)?;
            history.redo.last().cloned().ok_or(UndoRefusal::Empty)?
        };
        verify(doc, &step, Side::Before)?;
        let set = inverse(&step, Side::After)?;
        let history = self.actors.entry(actor).or_default();
        history.redo.pop();
        history.undo.push(step);
        Ok(set)
    }

    /// Put back the step [`Self::prepare_redo`] moved, after the relay refused the submission.
    pub fn restore_redo(&mut self, actor: Actor) -> bool {
        let Some(history) = self.actors.get_mut(&actor) else { return false };
        let Some(step) = history.undo.pop() else { return false };
        history.redo.push(step);
        true
    }

    /// The mirror of [`Self::undo`]: put the actor's last undone step back.
    pub fn redo(&mut self, actor: Actor, doc: &mut Document) -> Result<ChangeSet, UndoRefusal> {
        let step = {
            let history = self.actors.get(&actor).ok_or(UndoRefusal::Empty)?;
            history.redo.last().cloned().ok_or(UndoRefusal::Empty)?
        };
        verify(doc, &step, Side::Before)?;
        let set = inverse(&step, Side::After)?;
        apply(doc, &set)?;
        let history = self.actors.entry(actor).or_default();
        history.redo.pop();
        history.undo.push(step);
        Ok(set)
    }

    /// Drop one actor's history (a participant left, or the session ended).
    pub fn forget(&mut self, actor: Actor) -> Option<ActorHistory> {
        self.actors.remove(&actor)
    }
}

#[derive(Clone, Copy)]
enum Side {
    Before,
    After,
}

/// Every pixel the step changed must still hold the value its side names, or another actor left a
/// different value there since (ADR-0010 §3). Pixels the step did not touch do not matter: another
/// actor may paint the rest of the same tile and this step still undoes. Value equality cannot see
/// an edit that changed a pixel and restored the same value; the per-pixel provenance that would
/// is a documented v1 limitation.
fn verify(doc: &Document, step: &UndoStep, side: Side) -> Result<(), UndoRefusal> {
    let property_side = match side {
        Side::Before => PropertySide::Before,
        Side::After => PropertySide::After,
    };
    // Fields are checked before any tile is read or written: a property conflict must not leave
    // half the step reverted.
    for property in &step.properties {
        if property.matches(doc, property_side) {
            continue;
        }
        return Err(match property {
            PropertyDelta::Order { parent, .. } => UndoRefusal::OrderConflict { parent: *parent },
            _ => UndoRefusal::PropertyConflict {
                layer: property.layer().unwrap_or(photocraft_doc::LayerId(0)),
                property: property.kind(),
            },
        });
    }
    // Structure is checked in the same pass and before any tile: a create whose layer another actor
    // changed, a deleted layer that no longer matches, or a mask/smart object replaced elsewhere
    // refuses the whole step.
    for structural in &step.structure {
        if structural.matches(doc, property_side)? {
            continue;
        }
        return Err(UndoRefusal::Apply(structural.delta.conflict()));
    }
    for tile in &step.tiles {
        if tile.indices.is_empty() {
            continue;
        }
        let current = tile_image_surface(doc, tile.addr)?;
        // Check the surface metadata in the same pass, before any tile is written: otherwise a
        // later `ApplyError::Default` would leave earlier tiles reverted and the step consumed.
        let surface = SurfaceAddr { layer: tile.addr.layer, part: tile.addr.part };
        if current.format != tile.format {
            return Err(UndoRefusal::Apply(ApplyError::Format { addr: surface }));
        }
        if current.default != tile.default {
            return Err(UndoRefusal::Apply(ApplyError::Default { addr: surface }));
        }
        let bpp = tile.format.bytes_per_pixel();
        let expected = match side {
            Side::Before => &tile.before,
            Side::After => &tile.after,
        };
        for (position, &index) in tile.indices.iter().enumerate() {
            let at = index as usize * bpp;
            let packed = position * bpp;
            let same = at + bpp <= current.bytes.len()
                && packed + bpp <= expected.len()
                && current.bytes[at..at + bpp] == expected[packed..packed + bpp];
            if !same {
                return Err(UndoRefusal::Conflict { addr: tile.addr });
            }
        }
    }
    Ok(())
}

fn tile_image_surface(doc: &Document, addr: TileAddr) -> Result<TileImage, UndoRefusal> {
    let surface = match addr.part {
        crate::ids::Part::Pixels => doc.layer(addr.layer).and_then(|l| match &l.content {
            photocraft_doc::LayerContent::Raster(s) => Some(s),
            _ => None,
        }),
        crate::ids::Part::Mask => doc.layer(addr.layer).and_then(|l| l.mask.as_ref()).map(|m| &m.surface),
    };
    let surface = surface.ok_or(UndoRefusal::Apply(ApplyError::NoPart(crate::delta::SurfaceAddr { layer: addr.layer, part: addr.part })))?;
    Ok(tile_image(surface, addr.coord)?)
}

/// A delta restoring every tile of the step to one side, touching only the pixels the step
/// changed: another actor's pixels in the same tile stay. Structure is emitted in the recorded
/// order; `delta::apply` applies the batch in dependency order, so a move whose source or
/// destination anchor is another inverse move in the same step is not refused for arriving at the
/// wrong moment, and a restored deleted sibling is created before a move needs it as an anchor.
fn inverse(step: &UndoStep, side: Side) -> Result<ChangeSet, UndoRefusal> {
    let mut structure = Vec::with_capacity(step.structure.len());
    for structural in &step.structure {
        // Undo delivers the inverse; redo delivers the original delta again (before -> after),
        // not the inverse of the inverse: a redone delete must remove the restored subtree, not
        // re-create it.
        structure.push(match side {
            Side::Before => structural.inverse().ok_or_else(|| UndoRefusal::Unreadable("a recorded delete has no subtree to restore".into()))?,
            Side::After => structural.delta.clone(),
        });
    }
    Ok(ChangeSet {
        tiles: step
            .tiles
            .iter()
            .filter(|tile| !tile.indices.is_empty())
            .map(|tile| {
                let values = match side {
                    Side::Before => &tile.before,
                    Side::After => &tile.after,
                };
                TileDelta::Patch {
                    addr: tile.addr,
                    patch: TilePatch {
                        format: tile.format,
                        default: tile.default.clone(),
                        indices: tile.indices.clone(),
                        pixels: values.clone(),
                    },
                }
            })
            .collect(),
        structure,
        // Undo applies the swapped pair (after -> before); redo applies the original pair
        // (before -> after). Swapping for both directions would make redo a no-op: the document
        // already holds the "after" value, so `props::apply` would succeed without changing it.
        properties: step
            .properties
            .iter()
            .map(|property| match side {
                Side::Before => property.swapped(),
                Side::After => property.clone(),
            })
            .collect(),
        ..Default::default()
    })
}
