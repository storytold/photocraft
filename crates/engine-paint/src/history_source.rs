//! The History Brush's, the Art History Brush's and Fill › History's source document, checked
//! against the document they paint on.

use std::sync::Arc;

use photocraft_color::ColorMode;
use photocraft_doc::{ColorTable, Document, Layer, LayerContent, LayerId};
use photocraft_raster::Surface;
use serde_json::Value;

use crate::{DocState, EngineError, Result, history_source_cmds};

/// The document the History Brush and Fill › History paint from: the `state` (History panel row)
/// or `snapshot` passed, else the source set in the History panel. A source of another canvas
/// size is refused rather than painting shifted pixels (after Crop, Canvas Size or Image Size):
/// Photoshop refuses too, "the current canvas size does not match that of the history state"
/// (its message as users report it; Adobe's help doesn't document the case).
pub fn paint_source(st: &DocState, p: &Value, cmd: &str) -> Result<Arc<Document>> {
    checked_source(st, p, cmd)?.map_err(|why| {
        EngineError::Other(match why {
            SourceRefusal::NoSource => "the History Brush source was deleted: set a new source in the History panel".into(),
            SourceRefusal::CanvasSize { source } => format!(
                "the current canvas size ({}×{}) does not match that of the History Brush source ({}×{}): set a source of this size in the History panel",
                st.doc.size.width, st.doc.size.height, source.width, source.height
            ),
        })
    })
}

/// Why [`checked_source`] found no source to paint from, so each tool can word it (#12638).
#[derive(Debug)]
pub enum SourceRefusal {
    /// No `state` or `snapshot` passed, and the History panel's source was deleted.
    NoSource,
    /// The source has another canvas size than the document.
    CanvasSize { source: photocraft_geom::Size },
}

/// [`paint_source`] with the refusal left to the caller: bad params and a `state` or `snapshot`
/// that is gone are errors, the two refusals the tools word themselves are the inner `Err`.
pub fn checked_source(st: &DocState, p: &Value, cmd: &str) -> Result<std::result::Result<Arc<Document>, SourceRefusal>> {
    let doc = match history_source_cmds::parse(st, p, cmd)? {
        Some(src) => history_source_cmds::source_of(st, src).ok_or_else(|| EngineError::Other("that history state or snapshot is gone".into()))?,
        None => match history_source_cmds::source(st).and_then(|src| history_source_cmds::source_of(st, src)) {
            Some(doc) => doc,
            None => return Ok(Err(SourceRefusal::NoSource)),
        },
    };
    if doc.size != st.doc.size {
        return Ok(Err(SourceRefusal::CanvasSize { source: doc.size }));
    }
    Ok(Ok(doc))
}

/// Only a canvas-size refusal, for the Eraser's temporary availability rule. A missing source,
/// invalid source reference, colour-mode difference or missing target keeps its own handling.
pub fn canvas_size_mismatch(st: &DocState) -> bool {
    matches!(checked_source(st, &Value::Null, "paint.historyBrush"), Ok(Err(SourceRefusal::CanvasSize { .. })))
}

/// The Eraser's other availability rule (#17692): layer `id` did not exist in a source of this canvas size and colour
/// mode that holds two or more layers, so Erase to History has nothing to restore it from. A source holding a single
/// layer restores into any layer (#12620), and a source in another colour mode keeps its own refusal.
pub fn eraser_source_lacks_layer(st: &DocState, id: LayerId) -> bool {
    matches!(checked_source(st, &Value::Null, "paint.historyBrush"), Ok(Ok(source)) if source.mode == st.doc.mode && source.layers.len() >= 2 && source.layer(id).is_none())
}

/// What a history source lacks of the mask the Eraser targets ([`eraser_source_lacks_mask`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MissingMask {
    /// The layer or group itself is not in the source.
    Layer,
    /// The mask is not in the source.
    Mask,
}

/// The Eraser's availability rule on a layer's or group's mask (#28521), or with `filter` on a smart object's filter
/// mask (#28514): what a source of this canvas size and colour mode lacks of layer `id`'s mask. A smart object that is
/// not in the source reads as a missing filter mask, as measured. `None` when the source has the mask, and for a
/// source whose filter mask was never painted ([`filter_mask_deleted`]): that keeps the command's own handling.
pub fn eraser_source_lacks_mask(st: &DocState, id: LayerId, filter: bool) -> Option<MissingMask> {
    let source = checked_source(st, &Value::Null, "paint.historyBrush").ok()?.ok()?;
    if source.mode != st.doc.mode {
        return None;
    }
    let layer = source.layer(id);
    if !filter {
        return match layer {
            None => Some(MissingMask::Layer),
            Some(layer) => layer.mask.is_none().then_some(MissingMask::Mask),
        };
    }
    let missing = match layer.map(|layer| &layer.content) {
        Some(LayerContent::Smart(smart)) if smart.filter_mask.is_some() => false,
        Some(LayerContent::Smart(smart)) if !smart.smart_filters.is_empty() => filter_mask_deleted(st, &source, id),
        _ => true,
    };
    missing.then_some(MissingMask::Mask)
}

/// The same rule on an alpha channel or the Quick Mask, whichever `target` (a command's `target` parameter) names
/// (#28521): whether a source of this canvas size and colour mode has none. An alpha channel is matched by its
/// position, as the restore reads it. Spot channels were not measured and keep the command's own handling.
pub fn eraser_source_lacks_channel(st: &DocState, target: &Value) -> bool {
    use crate::channel_cmds::{Target, target_of};
    let Ok(Ok(source)) = checked_source(st, &Value::Null, "paint.historyBrush") else { return false };
    if source.mode != st.doc.mode {
        return false;
    }
    match target_of(&serde_json::json!({ "target": target })) {
        Target::Alpha(i) => st.doc.channels.get(i).is_some_and(|channel| channel.spot.is_none()) && source.channels.get(i).is_none(),
        Target::QuickMask => source.quick_mask.is_none(),
        Target::Pixels | Target::Mask | Target::FilterMask => false,
    }
}

/// Whether the filter mask that smart object `id` lacks in `source` was deleted. A filter mask is stored only once it
/// is painted, so a deleted one and one never painted look the same in `source` itself: the states before it tell them
/// apart. Unknown (`false`) once those states are gone.
fn filter_mask_deleted(st: &DocState, source: &Arc<Document>, id: LayerId) -> bool {
    let rows = st.history.row_ids().count();
    let Some(row) = (0..rows).find(|row| st.history.row_doc(*row, &st.doc).is_some_and(|doc| Arc::ptr_eq(&doc, source))) else { return false };
    for doc in (0..row).rev().filter_map(|row| st.history.row_doc(row, &st.doc)) {
        match doc.layer(id).map(|layer| &layer.content) {
            Some(LayerContent::Smart(smart)) if smart.filter_mask.is_some() => return true,
            Some(LayerContent::Smart(smart)) if !smart.smart_filters.is_empty() => {}
            _ => return false,
        }
    }
    false
}

/// Whether Fill › History has a source to paint from: the History panel's source, set, of this canvas size and of
/// the document's colour mode and bit depth. The Fill dialog greys History in Contents when not (#17464); asking the
/// checks `edit.fill` runs ([`checked_source`], [`same_mode_and_depth`]) keeps the dropdown and the command from
/// disagreeing.
pub fn fill_source_usable(st: &DocState) -> bool {
    matches!(checked_source(st, &Value::Null, "edit.fill"), Ok(Ok(source)) if same_mode_and_depth(st, &source))
}

/// Fill › History's rule beyond the canvas size: the source must have the document's colour mode
/// and bit depth, whatever happened in between (8 to 16 to 8 bit fills again). Document modes are
/// compared, so an Indexed document refuses its RGB source. Unlike [`refuse_other_format`], every
/// pair was measured for Fill.
pub fn same_mode_and_depth(st: &DocState, source: &Document) -> bool {
    source.mode == st.doc.mode && source.depth == st.doc.depth
}

/// Shown by the Eraser when its history source is in another document colour mode.
pub const ERASER_MODE_MISMATCH: &str = "Choose a history source in the current color mode to use Erase to History.";

/// The History Brush's refusals after Image › Mode, with Photoshop's alert texts (#12842): only
/// the History Brush's pairs were measured (RGB to Grayscale, a depth change, and any other mode
/// in an Indexed Color or Bitmap document, #17841), so any other change, or both at once,
/// converts the source as before. Document modes are compared: the pixel format reads Indexed and
/// Multichannel as RGB. The caller runs this before it looks the target up in the source, so the
/// colour mode text wins over the missing layer an Indexed conversion leaves.
pub fn refuse_other_format(st: &DocState, source: &Document) -> Result<()> {
    let (mode_differs, depth_differs) = (source.mode != st.doc.mode, source.depth != st.doc.depth);
    let rgb_to_gray = source.mode == ColorMode::Rgb && st.doc.mode == ColorMode::Grayscale && !depth_differs;
    let into_indexed_or_bitmap = mode_differs && matches!(st.doc.mode, ColorMode::Indexed | ColorMode::Bitmap);
    if rgb_to_gray || into_indexed_or_bitmap {
        return Err(EngineError::Other("Could not use the history brush because the current color mode does not match that of the history state.".into()));
    }
    if depth_differs && !mode_differs {
        return Err(EngineError::Other("Could not use the history brush because the current bit depth does not match that of the history state.".into()));
    }
    Ok(())
}

/// The History Brush's source layer of an Indexed document, repainted with the current colour table
/// after Image › Mode converted the document to Indexed Color again (#17840). Each source pixel
/// keeps its palette index and takes that index's colour in `to`: the recorded index where it holds,
/// else the nearest entry of the source's own table. An index past the end of `to` reads as black,
/// and the flag says one was written. Pixels that were transparent stay as they are. The second
/// surface holds each mapped pixel's index ([`ColorIndices`](photocraft_doc::ColorIndices)'s gray
/// 8-bit form), so what is painted can keep it (#22247). `None` if
/// either document has no colour table, or the layer's pixels are not RGB(A) (a damaged file can
/// say so). With `within`, only the tiles that touch it are mapped: a stroke reads only its own
/// region, so the work follows the brush, not the layer.
pub fn indexed_with_current_table(
    source: &Document,
    layer: &Layer,
    to: &ColorTable,
    within: Option<photocraft_geom::Rect>,
) -> Option<(Surface, bool, Surface)> {
    let from = source.color_table.as_ref()?;
    let surface = layer.surface()?;
    let fmt = surface.format();
    let n = fmt.channels();
    if n < 3 {
        return None;
    }
    let alpha = fmt.alpha.then_some(n - 1);
    let known = source.color_indices.as_ref().filter(|c| c.holds(layer.id, surface));
    let mut cache = std::collections::HashMap::<[u8; 3], usize>::new();
    let mut past_end = false;
    let mut out = surface.clone();
    let mut map = Surface::new(photocraft_color::PixelFormat::GRAY8);
    for tc in source.bounds().tiles() {
        let r = tc.rect().intersect(&source.bounds());
        if r.is_empty() || !surface.has_tiles_in(r) || within.is_some_and(|w| w.intersect(&r).is_empty()) {
            continue;
        }
        let mut data = surface.read_region(r);
        let indices = known.map(|c| c.indices.to_interleaved(r));
        let mut mapped = vec![0u8; data.len() / n];
        for (i, q) in data.chunks_exact_mut(n).enumerate() {
            if alpha.is_some_and(|a| q[a] < 0.5) {
                continue;
            }
            let key = [0, 1, 2].map(|c| (q[c].clamp(0.0, 1.0) * 255.0).round() as u8);
            let index = match indices.as_ref().and_then(|v| v.get(i)) {
                Some(&k) => usize::from(k),
                None => *cache.entry(key).or_insert_with(|| from.nearest(key.map(|v| f32::from(v) / 255.0))),
            };
            past_end |= index >= to.colors.len();
            if let Some(m) = mapped.get_mut(i) {
                *m = u8::try_from(index).unwrap_or(u8::MAX);
            }
            q[..3].copy_from_slice(&to.rgb(index));
        }
        out.write_region(r, &data);
        map.write_interleaved(r, &mapped);
    }
    Some((out, past_end, map))
}

#[cfg(test)]
#[path = "history_brush_format_mismatch_tests.rs"]
mod history_brush_format_mismatch_tests;

#[cfg(test)]
#[path = "fill_history_mode_depth_tests.rs"]
mod fill_history_mode_depth_tests;

#[cfg(test)]
#[path = "history_brush_indexed_bitmap_mode_alert_tests.rs"]
mod history_brush_indexed_bitmap_mode_alert_tests;

#[cfg(test)]
#[path = "eraser_history_mode_mismatch_tests.rs"]
mod eraser_history_mode_mismatch_tests;
