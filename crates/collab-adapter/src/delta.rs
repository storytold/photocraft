//! Tile deltas: what changed between two documents, and how to put it back.

use std::collections::BTreeMap;

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, LayerContent, LayerId};
use photocraft_geom::TileCoord;
use photocraft_raster::{AllocationError, Surface};

use crate::ids::{Part, TileAddr};
use crate::props::{PropertyDelta, PropertyKind};
use crate::structure::StructuralDelta;

/// A layer surface, without a tile coordinate yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct SurfaceAddr {
    pub layer: LayerId,
    pub part: Part,
}

/// A whole tile as the document held it, with the format and default pixel needed to read it
/// outside that document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TileImage {
    pub format: PixelFormat,
    /// The surface's default pixel for untouched tiles, `format.bytes_per_pixel()` bytes.
    pub default: Vec<u8>,
    /// `TILE_SIZE² × format.bytes_per_pixel()` bytes, row-major.
    pub bytes: Vec<u8>,
}

/// The pixels of one tile that changed, in document order: `indices[i]` is a pixel index inside
/// the tile and `pixels[i * bpp .. (i + 1) * bpp]` its value after the change.
///
/// Sparse on purpose: TASK §5 asks that two brushes in one tile lose no pixels, and a server can
/// only merge them if the delta says which pixels the author touched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TilePatch {
    pub format: PixelFormat,
    /// The surface's default pixel (the value an absent tile reads as), `bpp` bytes.
    pub default: Vec<u8>,
    pub indices: Vec<u32>,
    pub pixels: Vec<u8>,
}

impl TilePatch {
    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }
}

/// One changed tile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TileDelta {
    /// Only the listed pixels changed; everything else in the tile stays as the replica has it.
    Patch { addr: TileAddr, patch: TilePatch },
    /// The whole tile is replaced: a new tile, or a tile whose surface default changed.
    Replace { addr: TileAddr, image: TileImage },
}

impl TileDelta {
    pub fn addr(&self) -> TileAddr {
        match self {
            TileDelta::Patch { addr, .. } | TileDelta::Replace { addr, .. } => *addr,
        }
    }
}

/// What one operation changed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChangeSet {
    /// Incremental pixel and mask edits, tile by tile.
    pub tiles: Vec<TileDelta>,
    /// Surfaces whose format or default pixel changed: a structural operation replaces them whole;
    /// tile deltas cannot express it. A surface that appeared with a new layer is carried by the
    /// layer itself, not here.
    pub resets: Vec<SurfaceAddr>,
    /// Layers that appear, disappear or move; masks and smart objects that are added, removed or
    /// replaced. The full layer (pixels included) travels with a creation, so a new layer needs no
    /// tile deltas of its own.
    pub structure: Vec<StructuralDelta>,
    /// Layer fields and sibling order. A rename, a visibility toggle or an opacity change is
    /// kilobytes of JSON, not a tile, and its undo is checked field by field (ADR-0010 §3).
    pub properties: Vec<PropertyDelta>,
}

impl ChangeSet {
    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty() && self.resets.is_empty() && self.structure.is_empty() && self.properties.is_empty()
    }
}

/// A tile delta could not be produced: a tile's pixels were unreadable (scratch disk failure).
#[derive(Debug)]
pub struct DiffError(pub String);

impl std::fmt::Display for DiffError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "cannot read tile pixels: {}", self.0)
    }
}

impl std::error::Error for DiffError {}

/// The delta does not fit the document it is applied to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApplyError {
    /// The layer is gone (deleted, or moved to a document this replica does not have).
    NoLayer(LayerId),
    /// The layer has no such part (a raster layer has pixels, a layer without a mask has none).
    NoPart(SurfaceAddr),
    /// The surface's pixel format differs: a structural operation must replace it first.
    Format { addr: SurfaceAddr },
    /// The surface's default pixel differs for the same reason.
    Default { addr: SurfaceAddr },
    /// A layer field holds neither the value the operation saw nor the one it left: another actor
    /// changed that field first.
    PropertyConflict { layer: LayerId, property: PropertyKind },
    /// The sibling order of a group is no longer the list the operation saw, or the operation's
    /// own list no longer names the same layers.
    Order { parent: Option<LayerId> },
    /// A layer id the operation creates is already present with a different layer, or a move no
    /// longer starts where the operation saw it.
    Structure { layer: LayerId },
    /// The parent named by a structural operation exists but is not a group.
    NoGroup { layer: LayerId },
    /// The tile's scratch copy could not be reloaded. Writing now would discard the unnamed
    /// pixels, so the delta is refused instead of landing in the temporary zero buffer.
    Storage { addr: TileAddr, error: String },
    /// A tile image or patch is the wrong size for the surface.
    Shape { addr: TileAddr },
    /// The surface's format or default pixel changed. A sparse patch cannot express that, so the
    /// set is refused instead of returning success while the replica still shows the old surface.
    Reset { addr: SurfaceAddr },
    /// A patch index lies outside the tile.
    Pixel { addr: TileAddr },
    /// The staged copy could not allocate the tile it needs. The document is unchanged.
    Allocation { addr: TileAddr, error: String },
}

impl std::fmt::Display for ApplyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApplyError::NoLayer(id) => write!(f, "no layer {}", id.0),
            ApplyError::NoPart(addr) => write!(f, "layer {} has no {:?}", addr.layer.0, addr.part),
            ApplyError::Format { addr } => write!(f, "layer {} {:?}: pixel format differs", addr.layer.0, addr.part),
            ApplyError::Default { addr } => write!(f, "layer {} {:?}: default pixel differs", addr.layer.0, addr.part),
            ApplyError::PropertyConflict { layer, property } => {
                write!(f, "layer {}: {} changed after the operation", layer.0, property.name())
            }
            ApplyError::Order { parent } => match parent {
                Some(id) => write!(f, "the layer order of group {} changed after the operation", id.0),
                None => write!(f, "the root layer order changed after the operation"),
            },
            ApplyError::Structure { layer } => write!(f, "layer {} is not in the state the structural operation describes", layer.0),
            ApplyError::NoGroup { layer } => write!(f, "layer {} is not a group", layer.0),
            ApplyError::Storage { addr, error } => {
                write!(f, "tile {}x{} of layer {}: scratch copy unreadable ({error})", addr.coord.tx, addr.coord.ty, addr.layer.0)
            }
            ApplyError::Shape { addr } => write!(f, "tile {}x{} of layer {}: wrong byte length", addr.coord.tx, addr.coord.ty, addr.layer.0),
            ApplyError::Reset { addr } => {
                write!(f, "layer {} {:?}: a surface reset needs a structural replacement and cannot be patched", addr.layer.0, addr.part)
            }
            ApplyError::Pixel { addr } => write!(f, "tile {}x{} of layer {}: pixel index outside the tile", addr.coord.tx, addr.coord.ty, addr.layer.0),
            ApplyError::Allocation { addr, error } => {
                write!(f, "tile {}x{} of layer {}: cannot allocate the staged tile ({error})", addr.coord.tx, addr.coord.ty, addr.layer.0)
            }
        }
    }
}

impl std::error::Error for ApplyError {}

/// Every pixel and mask surface of the document, by layer id.
fn surfaces(doc: &Document) -> BTreeMap<SurfaceAddr, &Surface> {
    let mut out = BTreeMap::new();
    for (_, _, layer) in doc.walk() {
        if let LayerContent::Raster(surface) = &layer.content {
            out.insert(SurfaceAddr { layer: layer.id, part: Part::Pixels }, surface);
        }
        if let Some(mask) = &layer.mask {
            out.insert(SurfaceAddr { layer: layer.id, part: Part::Mask }, &mask.surface);
        }
    }
    out
}

/// FNV-1a over the bytes. A fingerprint is a conflict check, not a security hash: it answers "is
/// this tile still the one the step left" (ADR-0010 §3), and a collision only costs a refused
/// undo, never a silent overwrite of different pixels in the same document version.
pub fn fingerprint(bytes: &[u8]) -> u64 {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    bytes.iter().fold(OFFSET, |h, &b| (h ^ u64::from(b)).wrapping_mul(PRIME))
}

/// The fingerprint of a tile image: its format identity (mode, sample, alpha), its default pixel
/// and its bytes. Two formats can share a byte width (`Bitmap` and `Grayscale` are both one byte
/// per pixel), so the width alone does not name the format.
pub fn image_fingerprint(image: &TileImage) -> u64 {
    let mut h = fingerprint(&(image.format.bytes_per_pixel() as u64).to_le_bytes());
    h ^= fingerprint(&format_tag(image.format)).rotate_left(11);
    h ^= fingerprint(&image.default).rotate_left(17);
    h ^ fingerprint(&image.bytes)
}

/// Stable identity of a pixel format, encoded without relying on `Debug` or enum ordering.
fn format_tag(format: PixelFormat) -> [u8; 3] {
    let mode = match format.mode {
        ColorMode::Bitmap => 0,
        ColorMode::Grayscale => 1,
        ColorMode::Indexed => 2,
        ColorMode::Rgb => 3,
        ColorMode::Cmyk => 4,
        ColorMode::Lab => 5,
        ColorMode::Multichannel => 6,
        ColorMode::Duotone => 7,
    };
    let sample = match format.sample {
        SampleType::U8 => 0,
        SampleType::U16 => 1,
        SampleType::F32 => 2,
    };
    [mode, sample, format.alpha as u8]
}

fn tile_len(bpp: usize) -> usize {
    // `photocraft_geom::TILE_SIZE` is the side of every tile; the pixel count follows from it.
    (photocraft_geom::TILE_SIZE as usize) * (photocraft_geom::TILE_SIZE as usize) * bpp
}

fn default_repeated(default: &[u8], len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(len);
    while out.len() < len {
        out.extend_from_slice(default);
    }
    out
}

/// The tile as it reads now; an absent tile is the default pixel repeated, so it fingerprints
/// like an all-default tile.
pub fn tile_image(surface: &Surface, coord: TileCoord) -> Result<TileImage, DiffError> {
    match read_image(surface, coord)? {
        Some(image) => Ok(image),
        None => Ok(TileImage {
            format: surface.format(),
            default: surface.default_bytes().to_vec(),
            bytes: default_repeated(surface.default_bytes(), tile_len(surface.format().bytes_per_pixel())),
        }),
    }
}

/// The fingerprint of a tile as the surface holds it now (see [`image_fingerprint`]).
pub fn tile_fingerprint(surface: &Surface, coord: TileCoord) -> Result<u64, DiffError> {
    Ok(image_fingerprint(&tile_image(surface, coord)?))
}

/// The pixel indices whose bytes differ between two images of one tile. Both read the same tile
/// format and default by construction.
pub(crate) fn changed_indices(a: &TileImage, b: &TileImage) -> Vec<u32> {
    let bpp = a.format.bytes_per_pixel();
    let pixels = a.bytes.len().min(b.bytes.len()) / bpp;
    (0..pixels).filter(|&i| a.bytes[i * bpp..(i + 1) * bpp] != b.bytes[i * bpp..(i + 1) * bpp]).map(|i| i as u32).collect()
}

/// A patch taking the pixel values at `indices` from `image`.
pub(crate) fn image_patch(image: &TileImage, indices: &[u32]) -> TilePatch {
    let bpp = image.format.bytes_per_pixel();
    let mut pixels = Vec::with_capacity(indices.len() * bpp);
    for &index in indices {
        let at = index as usize * bpp;
        pixels.extend_from_slice(&image.bytes[at..at + bpp]);
    }
    TilePatch { format: image.format, default: image.default.clone(), indices: indices.to_vec(), pixels }
}

/// A whole tile image read from a surface, or `None` when the tile is absent (all default).
fn read_image(surface: &Surface, coord: TileCoord) -> Result<Option<TileImage>, DiffError> {
    let Some(tile) = surface.tile(coord) else { return Ok(None) };
    let bytes = tile.try_bytes().map_err(DiffError)?;
    Ok(Some(TileImage { format: surface.format(), default: surface.default_bytes().to_vec(), bytes: bytes.to_vec() }))
}

/// The delta between two documents: incremental tiles of surfaces that exist in both and are not
/// structurally replaced, structure (layers created, deleted or moved; masks added, removed or
/// replaced; smart-object contents), resets for surfaces that changed format or default, and the
/// layer fields and sibling order that changed.
pub fn diff(before: &Document, after: &Document) -> Result<ChangeSet, DiffError> {
    let old = surfaces(before);
    let new = surfaces(after);
    let mut set = ChangeSet::default();
    let before_ids: std::collections::BTreeSet<LayerId> = before.walk().into_iter().map(|(_, _, l)| l.id).collect();
    let after_ids: std::collections::BTreeSet<LayerId> = after.walk().into_iter().map(|(_, _, l)| l.id).collect();
    let added: std::collections::BTreeSet<LayerId> = after_ids.difference(&before_ids).copied().collect();
    let removed: std::collections::BTreeSet<LayerId> = before_ids.difference(&after_ids).copied().collect();

    set.structure = crate::structure::diff(before, after)?;
    // The structural plan is applied to a scratch copy before the field diff: a create or a move
    // changes the sibling list, and the order delta that accompanies it has to name the list the
    // structure actually produced, not the one from before the structural steps.
    let mut staged = before.clone();
    crate::structure::apply_set(&mut staged, &set.structure).map_err(|error| DiffError(format!("the structural plan does not apply: {error}")))?;
    // A mask that appeared or disappeared is carried by its structural delta; its old surface must
    // not also be reset. A layer whose content kind changed is carried whole.
    let mut mask_structural = std::collections::BTreeSet::new();
    let mut content_structural = std::collections::BTreeSet::new();
    for delta in &set.structure {
        match delta {
            StructuralDelta::Mask { layer, .. } => {
                mask_structural.insert(*layer);
            }
            StructuralDelta::Content { layer, .. } => {
                content_structural.insert(*layer);
            }
            _ => {}
        }
    }

    let mut addrs: Vec<SurfaceAddr> = old.keys().chain(new.keys()).copied().collect();
    addrs.sort_unstable();
    addrs.dedup();
    for addr in addrs {
        if added.contains(&addr.layer) || removed.contains(&addr.layer) {
            continue;
        }
        if addr.part == Part::Mask && mask_structural.contains(&addr.layer) {
            continue;
        }
        if addr.part == Part::Pixels && content_structural.contains(&addr.layer) {
            continue;
        }
        match (old.get(&addr), new.get(&addr)) {
            (Some(a), Some(b)) => {
                if a.format() != b.format() || a.default_bytes() != b.default_bytes() {
                    set.resets.push(addr);
                    continue;
                }
                diff_surface(a, b, addr, &mut set)?;
            }
            // A part that appeared or disappeared on a layer that stays is structural (a mask) and
            // was handled above; a raster surface without a mask cannot vanish on its own.
            _ => set.resets.push(addr),
        }
    }
    crate::props::diff(&staged, after, &mut set.properties);
    Ok(set)
}

fn diff_surface(a: &Surface, b: &Surface, addr: SurfaceAddr, set: &mut ChangeSet) -> Result<(), DiffError> {
    let (mut xs, mut ys) = (a.tiles().peekable(), b.tiles().peekable());
    loop {
        let coord: TileCoord = match (xs.peek(), ys.peek()) {
            (None, None) => return Ok(()),
            (Some((ca, _)), Some((cb, _))) => (**ca).min(**cb),
            (Some((ca, _)), None) => **ca,
            (None, Some((cb, _))) => **cb,
        };
        // Two replicas sharing the tile pointer have the same pixels: no read, no delta.
        let unchanged = match (xs.peek(), ys.peek()) {
            (Some((ca, ta)), Some((cb, tb))) => **ca == coord && **cb == coord && std::sync::Arc::ptr_eq(ta, tb),
            _ => false,
        };
        if !unchanged && let Some(patch) = tile_patch(a, b, coord)? {
            set.tiles.push(TileDelta::Patch { addr: TileAddr { layer: addr.layer, part: addr.part, coord }, patch });
        }
        if xs.peek().is_some_and(|(c, _)| **c == coord) {
            xs.next();
        }
        if ys.peek().is_some_and(|(c, _)| **c == coord) {
            ys.next();
        }
    }
}

/// The pixels that differ between the two surfaces at `coord`; the absent side reads as default.
fn tile_patch(a: &Surface, b: &Surface, coord: TileCoord) -> Result<Option<TilePatch>, DiffError> {
    debug_assert_eq!(a.format(), b.format());
    let bpp = b.format().bytes_per_pixel();
    let default = b.default_bytes();
    let before = match a.tile(coord) {
        Some(t) => Some(t.try_bytes().map_err(DiffError)?),
        None => None,
    };
    let after = match b.tile(coord) {
        Some(t) => Some(t.try_bytes().map_err(DiffError)?),
        None => None,
    };
    let len = tile_len(bpp);
    let before_len = before.as_ref().map_or(len, |x| x.len());
    let after_len = after.as_ref().map_or(len, |x| x.len());
    let pixels = before_len.min(after_len) / bpp;
    let mut indices = Vec::new();
    let mut values = Vec::new();
    for i in 0..pixels {
        let old = before.as_ref().map_or(default, |x| &x[i * bpp..(i + 1) * bpp]);
        let new = after.as_ref().map_or(default, |x| &x[i * bpp..(i + 1) * bpp]);
        if old != new {
            indices.push(i as u32);
            values.extend_from_slice(new);
        }
    }
    if indices.is_empty() {
        return Ok(None);
    }
    Ok(Some(TilePatch { format: b.format(), default: default.to_vec(), indices, pixels: values }))
}

/// Apply a delta to a document: every patch touches only its own pixels, every replace its own
/// tile, and every property its own field, so an unrelated layer or tile is untouched. A property
/// delta whose field holds neither its before nor its after value is refused
/// ([`ApplyError::PropertyConflict`]) rather than overwriting another actor's change.
///
/// The delta lands as a whole or not at all: writes go to a staged copy, and `doc` is replaced
/// only after every tile succeeded. The raster API asks for exactly this on transactional
/// updates, and it also keeps `undo`/`redo` from consuming a step whose tile failed to reload
/// after an earlier tile was already written. COW tiles make the copy cheap.
pub fn apply(doc: &mut Document, set: &ChangeSet) -> Result<(), ApplyError> {
    let mut staged = doc.clone();
    apply_in_place(&mut staged, set)?;
    *doc = staged;
    Ok(())
}

fn apply_in_place(doc: &mut Document, set: &ChangeSet) -> Result<(), ApplyError> {
    // A surface reset replaces a whole surface; a tile delta cannot express it. Refuse before any
    // part of the set lands, rather than returning success while the replica keeps the old default.
    if let Some(&addr) = set.resets.first() {
        return Err(ApplyError::Reset { addr });
    }
    // Structure first: a creation makes the layer later fields and tiles name exist, and a deletion
    // removes it before anything else could write into a part that is gone. The batch is applied in
    // dependency order, so a create above a layer that is still moving in waits for that move, and
    // a group deletion waits for the children that move out of it.
    crate::structure::apply_set(doc, &set.structure)?;
    // Layer fields next: they are small, and a conflict in one refuses the set before any tile is
    // touched (the staged copy would discard the tiles anyway, but the first write is the one that
    // can be expensive).
    for delta in &set.properties {
        crate::props::apply(doc, delta)?;
    }
    // Preflight every delta before the first write: a bad index, a missing layer or a tile whose
    // scratch copy cannot be reloaded must refuse the set while the document is still untouched.
    for delta in &set.tiles {
        match delta {
            TileDelta::Patch { addr, patch } => preflight_patch(doc, *addr, patch)?,
            TileDelta::Replace { addr, image } => preflight_image(doc, *addr, image)?,
        }
    }
    for delta in &set.tiles {
        match delta {
            TileDelta::Patch { addr, patch } => write_patch(doc, *addr, patch)?,
            TileDelta::Replace { addr, image } => write_image(doc, *addr, image)?,
        }
    }
    Ok(())
}

fn part(doc: &Document, addr: SurfaceAddr) -> Result<&Surface, ApplyError> {
    let layer = doc.layer(addr.layer).ok_or(ApplyError::NoLayer(addr.layer))?;
    match addr.part {
        Part::Pixels => match &layer.content {
            LayerContent::Raster(surface) => Ok(surface),
            _ => Err(ApplyError::NoPart(addr)),
        },
        Part::Mask => layer.mask.as_ref().map(|m| &m.surface).ok_or(ApplyError::NoPart(addr)),
    }
}

fn part_mut(doc: &mut Document, addr: SurfaceAddr) -> Result<&mut Surface, ApplyError> {
    let layer = doc.layer_mut(addr.layer).ok_or(ApplyError::NoLayer(addr.layer))?;
    match addr.part {
        Part::Pixels => layer.surface_mut().ok_or(ApplyError::NoPart(addr)),
        Part::Mask => layer.mask.as_mut().map(|m| &mut m.surface).ok_or(ApplyError::NoPart(addr)),
    }
}

fn check_surface(surface: &Surface, addr: SurfaceAddr, format: PixelFormat, default: &[u8]) -> Result<(), ApplyError> {
    if surface.format() != format {
        return Err(ApplyError::Format { addr });
    }
    if surface.default_bytes() != default {
        return Err(ApplyError::Default { addr });
    }
    Ok(())
}

/// Force the scratch reload now, not during a write: `bytes_mut` would otherwise fall back to a
/// temporary zero buffer when the reload fails, and the write would disappear without an error.
fn check_tile_readable(surface: &Surface, addr: TileAddr) -> Result<(), ApplyError> {
    if let Some(tile) = surface.tile(addr.coord) {
        tile.try_bytes().map_err(|error| ApplyError::Storage { addr, error })?;
    }
    Ok(())
}

fn preflight_patch(doc: &Document, addr: TileAddr, patch: &TilePatch) -> Result<(), ApplyError> {
    let bpp = patch.format.bytes_per_pixel();
    let surface_addr = SurfaceAddr { layer: addr.layer, part: addr.part };
    let surface = part(doc, surface_addr)?;
    check_surface(surface, surface_addr, patch.format, &patch.default)?;
    let expected = patch.indices.len().checked_mul(bpp).ok_or(ApplyError::Shape { addr })?;
    if patch.pixels.len() != expected {
        return Err(ApplyError::Shape { addr });
    }
    // Validate every index before the multiply: on a 32-bit target `index * bpp` can wrap.
    let pixels = tile_len(bpp) / bpp;
    if patch.indices.iter().any(|&index| index as usize >= pixels) {
        return Err(ApplyError::Pixel { addr });
    }
    check_tile_readable(surface, addr)
}

fn preflight_image(doc: &Document, addr: TileAddr, image: &TileImage) -> Result<(), ApplyError> {
    let surface_addr = SurfaceAddr { layer: addr.layer, part: addr.part };
    let surface = part(doc, surface_addr)?;
    check_surface(surface, surface_addr, image.format, &image.default)?;
    if image.bytes.len() != tile_len(image.format.bytes_per_pixel()) {
        return Err(ApplyError::Shape { addr });
    }
    check_tile_readable(surface, addr)
}

fn allocation_error(addr: TileAddr, error: AllocationError) -> ApplyError {
    match error {
        AllocationError::ScratchRead(error) => ApplyError::Storage { addr, error },
        other => ApplyError::Allocation { addr, error: other.to_string() },
    }
}

fn write_patch(doc: &mut Document, addr: TileAddr, patch: &TilePatch) -> Result<(), ApplyError> {
    let bpp = patch.format.bytes_per_pixel();
    let surface = part_mut(doc, SurfaceAddr { layer: addr.layer, part: addr.part })?;
    // `try_tile_mut` loads the tile before un-sharing or allocating it, so a failed scratch read
    // is an error rather than a write into the placeholder buffer.
    let tile = surface.try_tile_mut(addr.coord).map_err(|error| allocation_error(addr, error))?;
    let mut bytes = tile.bytes_mut();
    if bytes.len() != tile_len(bpp) {
        return Err(ApplyError::Shape { addr });
    }
    for (i, &index) in patch.indices.iter().enumerate() {
        let at = index as usize * bpp;
        bytes[at..at + bpp].copy_from_slice(&patch.pixels[i * bpp..(i + 1) * bpp]);
    }
    Ok(())
}

fn write_image(doc: &mut Document, addr: TileAddr, image: &TileImage) -> Result<(), ApplyError> {
    let bpp = image.format.bytes_per_pixel();
    let surface = part_mut(doc, SurfaceAddr { layer: addr.layer, part: addr.part })?;
    let tile = surface.try_tile_mut(addr.coord).map_err(|error| allocation_error(addr, error))?;
    let mut bytes = tile.bytes_mut();
    if bytes.len() != tile_len(bpp) {
        return Err(ApplyError::Shape { addr });
    }
    bytes.copy_from_slice(&image.bytes);
    Ok(())
}

/// Read every tile an operation touched, keyed by address; the undo log keeps both sides.
pub(crate) fn images(doc: &Document, addrs: &[TileAddr]) -> Result<Vec<(TileAddr, TileImage)>, DiffError> {
    let mut out = Vec::with_capacity(addrs.len());
    for &addr in addrs {
        let surface = match addr.part {
            Part::Pixels => doc.layer(addr.layer).and_then(|l| match &l.content {
                LayerContent::Raster(s) => Some(s),
                _ => None,
            }),
            Part::Mask => doc.layer(addr.layer).and_then(|l| l.mask.as_ref()).map(|m| &m.surface),
        };
        let surface = surface.ok_or_else(|| DiffError(format!("layer {} lost its {:?}", addr.layer.0, addr.part)))?;
        out.push((addr, tile_image(surface, addr.coord)?));
    }
    Ok(out)
}
