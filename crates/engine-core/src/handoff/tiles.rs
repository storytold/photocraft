//! Exact native tile-alias handoff across the checkpoint's document table.
//!
//! Native files deduplicate tiles by content within each loaded document. Session history
//! instead uses Arc<Tile> identity for cheap damage and COW accounting. Content-only interning
//! would merge source-distinct equal tiles and would not preserve those observations either.
//! These dense source identity tags recreate exactly the original sharing groups: a repeated
//! tag shares only after format, length, and complete byte equality are established; distinct
//! tags remain distinct even when the native loader initially shared their identical bytes.
//!
//! Only raster/group documents without video/timeline state are supported. All their native
//! surface slots are visited in Document::for_each_surface order. A failed capture/restore
//! poisons that helper; callers discard it and the isolated partially restored document.
//! Source capture never edits a document. No tile content hash is used as equality evidence.

use std::collections::HashMap;
use std::sync::Arc;

use photocraft_color::PixelFormat;
use photocraft_doc::{Document, Layer, LayerContent};
use photocraft_geom::TILE_SIZE;
use photocraft_raster::{Surface, Tile};

use crate::{EngineError, Result};

const MAX_REFERENCES: usize = 262_144;
const MAX_GROUPS: usize = 262_144;
const MAX_STRUCTURE: usize = 262_144;
const MAX_DEPTH: usize = 32;
const MAX_BYTES: u64 = 256 * 1024 * 1024;

fn bad(message: impl std::fmt::Display) -> EngineError {
    EngineError::Other(format!("handoff tile aliases: {message}"))
}

fn add_structure(total: &mut usize, count: usize) -> Result<()> {
    *total = total.checked_add(count).ok_or_else(|| bad("structure count overflow"))?;
    if *total > MAX_STRUCTURE {
        return Err(bad("too many layer/surface slots"));
    }
    Ok(())
}

fn validate_layers(layers: &[Layer], depth: usize, count: &mut usize) -> Result<()> {
    if depth > MAX_DEPTH {
        return Err(bad("group nesting exceeds supported bound"));
    }
    add_structure(count, layers.len())?;
    for layer in layers {
        if layer.video.is_some() {
            return Err(bad("video layer surfaces are unsupported"));
        }
        match &layer.content {
            LayerContent::Raster(_) => {}
            LayerContent::Group(group) => validate_layers(&group.children, depth + 1, count)?,
            _ => return Err(bad("only raster/group layer surfaces are supported")),
        }
    }
    Ok(())
}

fn validate_document(document: &Document, structure: &mut usize) -> Result<()> {
    if document.timeline.is_some() {
        return Err(bad("timeline surfaces are unsupported"));
    }
    validate_layers(&document.layers, 0, structure)
}

fn tile_length(format: PixelFormat, tile: &Tile) -> Result<()> {
    let expected = (TILE_SIZE as usize)
        .checked_mul(TILE_SIZE as usize)
        .and_then(|pixels| pixels.checked_mul(format.bytes_per_pixel()))
        .ok_or_else(|| bad("tile length overflow"))?;
    if tile.len() != expected {
        return Err(bad("tile byte length does not match its surface format"));
    }
    Ok(())
}

struct Canonical {
    format: PixelFormat,
    tile: Arc<Tile>,
}

/// Kept for the entire checkpoint export. Strong references prevent address reuse while
/// source pointer identities are assigned opaque dense indices; addresses never leave A.
#[derive(Default)]
pub(super) struct ExportTiles {
    pointers: HashMap<usize, usize>,
    canonical: Vec<Canonical>,
    references: usize,
    structure: usize,
    bytes: u64,
    failed: bool,
}

impl ExportTiles {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn capture(&mut self, document: &Document) -> Result<Vec<u64>> {
        if self.failed {
            return Err(bad("export helper was invalidated by an earlier failure"));
        }
        let result = self.capture_inner(document);
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    fn capture_inner(&mut self, document: &Document) -> Result<Vec<u64>> {
        validate_document(document, &mut self.structure)?;
        let mut aliases = Vec::new();
        let mut result = Ok(());
        document.for_each_surface(|surface| {
            if result.is_ok() {
                result = self.capture_surface(surface, &mut aliases);
            }
        });
        result?;
        Ok(aliases)
    }

    fn capture_surface(&mut self, surface: &Surface, aliases: &mut Vec<u64>) -> Result<()> {
        add_structure(&mut self.structure, 1)?;
        self.references = self.references.checked_add(surface.tile_count()).ok_or_else(|| bad("tile reference count overflow"))?;
        if self.references > MAX_REFERENCES {
            return Err(bad("too many tile references"));
        }
        aliases.try_reserve(surface.tile_count()).map_err(|_| bad("cannot reserve tile alias metadata"))?;
        let format = surface.format();
        for (_, tile) in surface.tiles() {
            tile_length(format, tile)?;
            drop(tile.try_bytes().map_err(bad)?);
            let pointer = Arc::as_ptr(tile) as usize;
            let alias = if let Some(&alias) = self.pointers.get(&pointer) {
                if self.canonical.get(alias).is_none_or(|entry| entry.format != format) {
                    return Err(bad("one source tile is shared across incompatible surface formats"));
                }
                alias
            } else {
                if self.canonical.len() >= MAX_GROUPS {
                    return Err(bad("too many tile sharing groups"));
                }
                self.bytes = self.bytes.checked_add(tile.len() as u64).ok_or_else(|| bad("source tile byte count overflow"))?;
                if self.bytes > MAX_BYTES {
                    return Err(bad("source tile aliases exceed byte budget"));
                }
                let alias = self.canonical.len();
                self.canonical.push(Canonical { format, tile: tile.clone() });
                self.pointers.insert(pointer, alias);
                alias
            };
            aliases.push(alias as u64);
        }
        Ok(())
    }
}

/// Kept for the entire checkpoint import so the same source tag shares across documents,
/// history states, and snapshots. It owns Arcs only; equality checks do not copy tile buffers.
#[derive(Default)]
pub(super) struct ImportTiles {
    canonical: Vec<Canonical>,
    pointers: HashMap<usize, usize>,
    references: usize,
    structure: usize,
    compared: u64,
    copied: u64,
    bytes: u64,
    failed: bool,
}

impl ImportTiles {
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// Additional pixel buffers required to undo native content deduplication. The caller
    /// adds this to its native decoded-byte accounting before admitting the full checkpoint.
    pub(super) fn copied_bytes(&self) -> u64 {
        self.copied
    }

    pub(super) fn restore(&mut self, document: &mut Document, aliases: &[u64]) -> Result<()> {
        if self.failed {
            return Err(bad("import helper was invalidated by an earlier failure"));
        }
        let result = self.restore_inner(document, aliases);
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    fn restore_inner(&mut self, document: &mut Document, aliases: &[u64]) -> Result<()> {
        self.references = self.references.checked_add(aliases.len()).ok_or_else(|| bad("tile reference count overflow"))?;
        if self.references > MAX_REFERENCES {
            return Err(bad("too many tile references"));
        }
        validate_document(document, &mut self.structure)?;
        let mut consumed = 0usize;
        visit_mut(document, &mut |surface| {
            add_structure(&mut self.structure, 1)?;
            let end = consumed.checked_add(surface.tile_count()).ok_or_else(|| bad("tile reference count overflow"))?;
            let tags = aliases.get(consumed..end).ok_or_else(|| bad("missing surface tile alias references"))?;
            self.restore_surface(surface, tags)?;
            consumed = end;
            Ok(())
        })?;
        if consumed != aliases.len() {
            return Err(bad("unused surface tile alias references"));
        }
        Ok(())
    }

    fn restore_surface(&mut self, surface: &mut Surface, aliases: &[u64]) -> Result<()> {
        let format = surface.format();
        let mut tiles = Vec::new();
        tiles.try_reserve_exact(surface.tile_count()).map_err(|_| bad("cannot reserve surface tile references"))?;
        tiles.extend(surface.tiles().map(|(coordinate, tile)| (*coordinate, tile.clone())));
        let mut changed = false;
        for ((_, tile), &tag) in tiles.iter_mut().zip(aliases) {
            tile_length(format, tile)?;
            let alias = usize::try_from(tag).map_err(|_| bad("tile alias exceeds address space"))?;
            if alias > self.canonical.len() || alias >= MAX_GROUPS {
                return Err(bad("tile sharing groups are not dense or exceed bounds"));
            }
            let replacement = if let Some(canonical) = self.canonical.get(alias) {
                if canonical.format != format || canonical.tile.len() != tile.len() {
                    return Err(bad("same alias has incompatible format or byte length"));
                }
                if Arc::ptr_eq(&canonical.tile, tile) {
                    drop(tile.try_bytes().map_err(bad)?);
                } else {
                    self.compared = self.compared.checked_add(tile.len() as u64).ok_or_else(|| bad("comparison byte count overflow"))?;
                    if self.compared > MAX_BYTES {
                        return Err(bad("tile equality checks exceed byte budget"));
                    }
                    let left = canonical.tile.try_bytes().map_err(bad)?;
                    let right = tile.try_bytes().map_err(bad)?;
                    if *left != *right {
                        return Err(bad("same tile alias refers to unequal pixel bytes"));
                    }
                }
                canonical.tile.clone()
            } else {
                self.bytes = self.bytes.checked_add(tile.len() as u64).ok_or_else(|| bad("canonical tile byte count overflow"))?;
                if self.bytes > MAX_BYTES {
                    return Err(bad("canonical tile aliases exceed byte budget"));
                }
                let pointer = Arc::as_ptr(tile) as usize;
                // Native loading may have merged equal bytes belonging to different source
                // identities. Split only that case; preserve the original distinction.
                let canonical = if self.pointers.contains_key(&pointer) {
                    let copied = self.copied.checked_add(tile.len() as u64).ok_or_else(|| bad("copied byte count overflow"))?;
                    if copied > MAX_BYTES {
                        return Err(bad("unsharing native tiles exceeds byte budget"));
                    }
                    let replacement = Arc::new(tile.try_clone().map_err(bad)?);
                    self.copied = copied;
                    replacement
                } else {
                    drop(tile.try_bytes().map_err(bad)?);
                    tile.clone()
                };
                self.pointers.insert(Arc::as_ptr(&canonical) as usize, alias);
                self.canonical.push(Canonical { format, tile: canonical.clone() });
                canonical
            };
            changed |= !Arc::ptr_eq(tile, &replacement);
            *tile = replacement;
        }
        if changed {
            surface.put_tiles(tiles);
        }
        Ok(())
    }
}

/// Mutable counterpart of the native visitor, restricted by validate_document. Parent/group
/// fields precede children, then document channels/quick mask, indices, patterns, selection.
fn visit_mut(document: &mut Document, visit: &mut impl FnMut(&mut Surface) -> Result<()>) -> Result<()> {
    fn visit_layers(layers: &mut [Layer], visit: &mut impl FnMut(&mut Surface) -> Result<()>) -> Result<()> {
        for layer in layers {
            if let Some(surface) = layer.surface_mut() {
                visit(surface)?;
            }
            if let Some(mask) = &mut layer.mask {
                visit(&mut mask.surface)?;
            }
            if let Some(cache) = &mut layer.fill_cache {
                visit(&mut cache.surface)?;
            }
            if let Some(children) = layer.children_mut() {
                visit_layers(children, visit)?;
            }
        }
        Ok(())
    }
    visit_layers(&mut document.layers, visit)?;
    for channel in document.channels.iter_mut().chain(&mut document.quick_mask) {
        visit(&mut channel.surface)?;
    }
    if let Some(indices) = &mut document.color_indices {
        visit(&mut indices.pixels)?;
        visit(&mut indices.indices)?;
    }
    for pattern in &mut document.patterns {
        visit(&mut pattern.surface)?;
    }
    if let Some(selection) = &mut document.selection {
        visit(selection)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_doc::{ColorMode, LayerId, SampleType, Size};
    use photocraft_geom::Rect;

    fn source() -> Document {
        // Original synthetic raster content, no external asset or fixture file.
        let mut document = Document::new("Native tile alias fixture", Size::new(32, 24), ColorMode::Rgb, SampleType::U8);
        let mut first = Layer::raster("shared first", PixelFormat::RGBA8);
        first.surface_mut().unwrap().fill_rect(Rect::new(3, 4, 15, 17), &[0.8, 0.2, 0.4, 1.0]);
        let mut second = first.clone();
        second.id = LayerId::fresh();
        second.name = "shared second".into();
        let mut distinct = Layer::raster("distinct equal", PixelFormat::RGBA8);
        distinct.surface_mut().unwrap().fill_rect(Rect::new(3, 4, 15, 17), &[0.8, 0.2, 0.4, 1.0]);
        document.layers.extend([first, second, distinct]);
        document
    }

    fn native(document: &Document) -> Document {
        let bytes = photocraft_format::save_to_bytes(document, &Default::default()).unwrap();
        photocraft_format::load_from_bytes_with(&bytes, &photocraft_format::LoadOptions { preserve_ids: true, ..Default::default() }).unwrap()
    }

    fn tile(document: &Document, layer: usize) -> &Arc<Tile> {
        document.layers[layer].surface().unwrap().tiles().next().unwrap().1
    }

    #[test]
    fn native_roundtrip_recovers_shared_and_source_distinct_equal_tiles() {
        let source = source();
        assert!(Arc::ptr_eq(tile(&source, 0), tile(&source, 1)));
        assert!(!Arc::ptr_eq(tile(&source, 0), tile(&source, 2)));
        let mut export = ExportTiles::new();
        let first_tags = export.capture(&source).unwrap();
        let second_tags = export.capture(&source.clone()).unwrap();
        let mut first = native(&source);
        let mut second = native(&source);
        // Demonstrate the native loader's content dedup that the alias sidecar must undo.
        assert!(Arc::ptr_eq(tile(&first, 0), tile(&first, 2)));
        let mut import = ImportTiles::new();
        import.restore(&mut first, &first_tags).unwrap();
        import.restore(&mut second, &second_tags).unwrap();
        assert!(Arc::ptr_eq(tile(&first, 0), tile(&first, 1)));
        assert!(!Arc::ptr_eq(tile(&first, 0), tile(&first, 2)));
        assert!(Arc::ptr_eq(tile(&first, 0), tile(&second, 0)));
        assert!(Arc::ptr_eq(tile(&first, 2), tile(&second, 2)));
        assert!(import.copied_bytes() > 0);
        assert_eq!(first, source);
        let original_distinction = source.layers[0].surface().unwrap().changed_rect(source.layers[2].surface().unwrap());
        let restored_distinction = first.layers[0].surface().unwrap().changed_rect(first.layers[2].surface().unwrap());
        assert_eq!(restored_distinction, original_distinction);
    }

    #[test]
    fn equal_alias_with_different_bytes_is_refused() {
        let source = source();
        let tags = ExportTiles::new().capture(&source).unwrap();
        let mut candidate = native(&source);
        candidate.layers[1].surface_mut().unwrap().write_pixel(5, 6, &[0.1, 0.9, 0.2, 1.0]);
        assert!(ImportTiles::new().restore(&mut candidate, &tags).is_err());
    }

    #[test]
    fn nested_masks_channels_patterns_and_selection_keep_their_alias_groups() {
        let mut source = source();
        let mut mask = photocraft_doc::LayerMask::hide_all();
        mask.surface.fill_rect(Rect::new(1, 2, 17, 18), &[0.7]);
        source.layers[0].mask = Some(mask.clone());
        let mut child = source.layers[0].clone();
        child.id = LayerId::fresh();
        child.name = "group child with shared pixels and mask".into();
        source.layers.push(Layer::group("group", vec![child]));
        source.channels.push(photocraft_doc::AlphaChannel::new("shared alpha", mask.surface.clone()));
        source.quick_mask = Some(photocraft_doc::AlphaChannel::new("shared quick mask", mask.surface.clone()));
        source.selection = Some(mask.surface);
        source.patterns.push(photocraft_doc::Pattern {
            id: "original-synthetic-alias-pattern".into(),
            name: "shared pattern pixels".into(),
            width: 32,
            height: 24,
            source_mode: Some(ColorMode::Rgb),
            surface: source.layers[0].surface().unwrap().clone(),
        });
        let source_tags = ExportTiles::new().capture(&source).unwrap();
        let mut restored = native(&source);
        ImportTiles::new().restore(&mut restored, &source_tags).unwrap();
        assert_eq!(restored, source);
        assert_eq!(ExportTiles::new().capture(&restored).unwrap(), source_tags, "all native surface slots must retain their exact sharing relationships");
    }

    #[test]
    fn alias_order_length_and_hostile_metadata_bounds_are_refused() {
        let source = source();
        let tags = ExportTiles::new().capture(&source).unwrap();
        let mut candidate = native(&source);
        let mut out_of_order = tags.clone();
        out_of_order[0] += 1;
        assert!(ImportTiles::new().restore(&mut candidate, &out_of_order).is_err());
        assert!(ImportTiles::new().restore(&mut candidate, &tags[..tags.len() - 1]).is_err());
        let mut extra = tags;
        extra.push(0);
        assert!(ImportTiles::new().restore(&mut candidate, &extra).is_err());
        assert!(ImportTiles::new().restore(&mut candidate, &vec![0; MAX_REFERENCES + 1]).is_err());
    }
}
