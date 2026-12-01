//! Smart Objects and Smart Filters: Layer › Smart Objects, Layer › Smart Filter and
//! Filter › Convert for Smart Filters.
//!
//! A smart object keeps its **source** (embedded file bytes, or a linked path) plus a
//! `transform` and a stack of smart filters; its `cache` is the rendered appearance the
//! compositors draw. The engine owns re-rendering (compose stays a pure function of the
//! document):
//!
//! ```text
//! source bytes ──decode + composite (cached by content hash)──► source image (source pixels)
//!              ──transform (exact shift, or bicubic warp)──────► placed (document pixels)
//!              ──each visible smart filter, blended (blend/opacity)──► filtered
//!              ──filter mask mix (unfiltered ↔ filtered)───────► cache
//! ```
//!
//! The placed stage and the result after each filter are cached too (`stack_cache`), so a
//! re-render starts from the deepest stage it shares with an earlier one.
//!
//! Converting a layer embeds it as an in-memory `.pcraft` bundle of a nested document (exactly
//! lossless, layered, any depth/model). PSD placed layers keep their source in the preserved
//! global `lnk2` block (found by uuid), and keep Photoshop's rendering until something changes,
//! so an unedited PSD still round-trips byte for byte. PSD export (`photocraft_io::smart_map`)
//! writes every smart object back as one: its source embedded in `lnk2` (a `.pcraft` source as a
//! PSB), its smart filters in `filterFX` and its filter mask in `FEid`.

use std::sync::{Arc, Mutex};

use photocraft_algo::resample::translate_surface;
use photocraft_algo::transform::Homography;
use photocraft_color::{BlendMode, ColorMode, PixelFormat, SampleType};
use photocraft_doc::{DocId, Document, Layer, LayerContent, LayerId, LayerMask, Metadata, SmartContentsId, SmartFilter, SmartObject, SmartSource};
use photocraft_geom::{Affine, Rect, Size};
use photocraft_raster::Surface;
use serde_json::{Value, json};
use stack_cache::{Stage, StageKey};

use crate::commands::{CommandSpec, layer_param, parse_blend};
use crate::jobs::JobCtx;
use crate::{EngineError, Result, Session};

pub use crate::state::SmartLink;

/// PSD placed-layer keys that describe the smart object's source; stale once we change it.
const PLACED_KEYS: [&[u8; 4]; 3] = [b"SoLd", b"PlLd", b"SoLE"];

/// Command id of a Photoshop smart filter PhotoCraft does not implement (kept verbatim from PSD).
pub use photocraft_io::smart_map::UNSUPPORTED_FILTER;

fn other(msg: impl Into<String>) -> EngineError {
    EngineError::Other(msg.into())
}

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

// ---------- source encoding / decoding ----------

/// Encodes a document as embedded smart-object contents: an in-memory `.pcraft` bundle.
pub fn encode_source(doc: &Document) -> Result<Vec<u8>> {
    photocraft_format::save_to_bytes(doc, &Default::default()).map_err(|e| other(format!("can't encode smart object contents: {e}")))
}

/// Decodes smart-object contents (a `.pcraft` bundle, PSD/PSB, or any flat image format).
pub fn decode_source(file_name: &str, bytes: &[u8]) -> Result<Document> {
    decode_source_classified(file_name, bytes, photocraft_io::svg::is_svg(bytes))
}

/// Reuse the central format decision made by this render operation.
fn decode_source_classified(file_name: &str, bytes: &[u8], svg: bool) -> Result<Document> {
    if svg {
        // This API has no warning channel. Stack/source caches and contents edits must not
        // turn a partial SVG import into silently complete smart-object contents.
        return photocraft_io::svg::import_svg_bounded_images_strict(file_name, bytes, 24_000_000)
            .map(|imported| imported.document)
            .map_err(|e| other(format!("can't read SVG smart object contents: {e}")));
    }
    crate::file_cmds::import(file_name, bytes).map_err(|e| other(format!("can't read smart object contents \"{file_name}\": {e}")))
}

fn base_name(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_string()
}

// ---------- enablement ----------

fn active_smart(s: &Session) -> std::result::Result<&SmartObject, String> {
    let d = s.active().ok_or("no document open")?;
    let id = d.active_layer.ok_or("no active layer")?;
    match &d.doc.layer(id).ok_or("no active layer")?.content {
        LayerContent::Smart(sm) => Ok(sm),
        other => Err(format!("the active layer is {} {} layer, not a smart object", other.article(), other.kind_name())),
    }
}
fn has_smart(s: &Session) -> std::result::Result<(), String> {
    active_smart(s).map(|_| ())
}
/// Layer ▸ Smart Objects ▸ Reset Transform: one smart object on its own, not fully locked. Measured
/// in the reference application (#18287): greyed with Lock All on the object and with two or more
/// layers selected, whatever their kinds. Lock Position or Lock Image Pixels alone, and a smart
/// object inside a locked group, were not measured: they keep the transform's own refusal.
fn can_reset_transform(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    if d.selected_layers().len() > 1 {
        return Err("several layers are selected; Reset Transform works on one smart object".into());
    }
    active_smart(s)?;
    if d.active_layer.and_then(|id| d.doc.layer(id)).is_some_and(|l| l.locks.all) {
        return Err("the smart object is locked (Lock All)".into());
    }
    Ok(())
}
fn has_linked(s: &Session) -> std::result::Result<(), String> {
    match active_smart(s)?.source {
        SmartSource::Linked { .. } => Ok(()),
        _ => Err("the smart object is embedded".into()),
    }
}
fn is_smart(l: &Layer) -> bool {
    matches!(l.content, LayerContent::Smart(_))
}
fn is_linked(l: &Layer) -> bool {
    matches!(&l.content, LayerContent::Smart(sm) if matches!(sm.source, SmartSource::Linked { .. }))
}
/// The selected layers, bottom to top, for the Smart Objects items that follow the whole layer
/// selection (#18459). `None` when a selected group holds a smart object at any depth: that
/// selection was not measured, so the active layer alone decides there, as before.
fn selected_layers(s: &Session) -> std::result::Result<Option<Vec<&Layer>>, String> {
    let d = s.active().ok_or("no document open")?;
    let selected = d.selected_layers();
    let layers: Vec<&Layer> = selected.iter().filter_map(|id| d.doc.layer(*id)).collect();
    if layers.iter().any(|l| l.is_group()) {
        let all = d.doc.walk();
        let groups: Vec<&[usize]> = all.iter().filter(|(_, _, l)| l.is_group() && selected.contains(&l.id)).map(|(p, _, _)| p.as_slice()).collect();
        if all.iter().any(|(p, _, l)| is_smart(l) && groups.iter().any(|g| p.len() > g.len() && p.starts_with(g))) {
            return Ok(None);
        }
    }
    Ok(Some(layers))
}
/// A smart object linked to a file outside the document. A PSD placed layer is `Linked` to the
/// uuid of its file; when that file is embedded in the PSD (a `liFD` item) the object is an
/// embedded one, as the inspect report says.
fn is_linked_outside(meta: &Metadata, l: &Layer) -> bool {
    matches!(&l.content, LayerContent::Smart(sm)
        if matches!(&sm.source, SmartSource::Linked { path } if photocraft_io::linked::embedded_file_name(meta, path).is_none()))
}
/// New Smart Object via Copy: exactly one embedded smart object selected (a PSD placed layer whose
/// file is embedded in the PSD counts as embedded).
fn one_embedded_smart(s: &Session) -> std::result::Result<(), String> {
    let Some(layers) = selected_layers(s)? else { return has_smart(s) };
    let meta = &s.active().ok_or("no document open")?.doc.metadata;
    match layers.as_slice() {
        [l] if is_linked_outside(meta, l) => Err("the smart object is linked; New Smart Object via Copy works on an embedded smart object".into()),
        [_] => has_smart(s),
        _ => Err("several layers are selected; New Smart Object via Copy works on one smart object".into()),
    }
}
/// Several layers selected that mix smart objects with other layers (#18459, observed in the
/// reference with a smart object and a pixel layer, in either order): Convert to Smart Object,
/// Update All Modified Content, Embed All Linked, Convert to Linked… and Convert to Layers stay
/// enabled, whichever layer is active; Edit Contents and Embed Linked follow the top-most selected
/// layer (`top_selected_is`); every other Smart Objects item is greyed.
pub(crate) fn mixed_selection(s: &Session) -> bool {
    matches!(selected_layers(s), Ok(Some(l)) if l.len() > 1 && l.iter().any(|l| is_smart(l)) && l.iter().any(|l| !is_smart(l)))
}
/// Refuses the Smart Objects items that a mixed selection greys (see `mixed_selection`).
pub(crate) fn unmixed(s: &Session) -> std::result::Result<(), String> {
    if mixed_selection(s) { Err("the selection mixes smart objects with other layers".into()) } else { Ok(()) }
}
/// Convert to Layers: some selected layer is a smart object, whichever is active.
fn any_selected_smart(s: &Session) -> std::result::Result<(), String> {
    let Some(layers) = selected_layers(s)? else { return has_smart(s) };
    if layers.iter().any(|l| is_smart(l)) { Ok(()) } else { has_smart(s) }
}
/// Rasterize: one or more smart objects selected and nothing else.
fn only_smart_selected(s: &Session) -> std::result::Result<(), String> {
    let Some(layers) = selected_layers(s)? else { return has_smart(s) };
    match (layers.iter().any(|l| is_smart(l)), layers.iter().all(|l| is_smart(l))) {
        (true, true) => Ok(()),
        (true, false) => Err("the selection mixes smart objects with other layers; Rasterize works on smart objects only".into()),
        _ => has_smart(s),
    }
}
/// Edit Contents and Embed Linked with several layers selected (#18459, observed in the reference):
/// enabled when the TOP-MOST selected layer in the Layers stack is a smart object (`what` = "a
/// smart object") or a linked one, whatever else is selected and whichever layer was clicked last.
/// One layer selected, or a selected group holding a smart object (not measured), keeps the
/// active-layer check `alone`.
fn top_selected_is(
    s: &Session,
    fits: fn(&Layer) -> bool,
    what: &str,
    alone: fn(&Session) -> std::result::Result<(), String>,
) -> std::result::Result<(), String> {
    match selected_layers(s)?.as_deref() {
        Some([.., top]) if fits(top) => Ok(()),
        Some([_, .., top]) => match &top.content {
            LayerContent::Smart(_) => Err(format!("the top-most selected layer is an embedded smart object, not {what}")),
            other => Err(format!("the top-most selected layer is {} {} layer, not {what}", other.article(), other.kind_name())),
        },
        _ => alone(s),
    }
}
fn top_selected_smart(s: &Session) -> std::result::Result<(), String> {
    top_selected_is(s, is_smart, "a smart object", has_smart)
}
fn top_selected_linked(s: &Session) -> std::result::Result<(), String> {
    top_selected_is(s, is_linked, "a linked smart object", has_linked)
}
/// Embed Linked without `layer` and with several layers selected: every selected linked smart
/// object, top-most first, other layer kinds skipped (#18459). `None` runs it on one layer.
fn selected_linked(s: &Session, p: &Value) -> Option<Vec<LayerId>> {
    if p.get("layer").is_some_and(|v| !v.is_null()) {
        return None;
    }
    let layers = selected_layers(s).ok()??;
    let ids: Vec<LayerId> = layers.iter().rev().filter(|l| is_linked(l)).map(|l| l.id).collect();
    (layers.len() > 1 && !ids.is_empty()).then_some(ids)
}
fn embed_source(meta: &Metadata, src: &SmartSource) -> Result<SmartSource> {
    let (file_name, bytes) = source_bytes(meta, src).ok_or_else(|| other("the linked file can't be read"))?;
    Ok(SmartSource::Embedded { file_name, bytes })
}
/// The layer a command that is enabled by the selection runs on when `layer` is not given: the
/// active layer when it is one (`fits`), else the top-most selected layer that is.
fn selected_target(s: &Session, p: &Value, fits: fn(&Layer) -> bool) -> Value {
    if p.get("layer").is_some_and(|v| !v.is_null()) {
        return p.clone();
    }
    let Some(d) = s.active() else { return p.clone() };
    if d.active_layer.and_then(|id| d.doc.layer(id)).is_some_and(fits) {
        return p.clone();
    }
    let Ok(Some(layers)) = selected_layers(s) else { return p.clone() };
    let Some(target) = layers.iter().rev().find(|l| fits(l)) else { return p.clone() };
    let mut p = p.as_object().cloned().unwrap_or_default();
    p.insert("layer".into(), json!(target.id.0));
    Value::Object(p)
}
fn linked_layers(doc: &Document) -> Vec<LayerId> {
    doc.walk()
        .into_iter()
        .filter(|(_, _, l)| matches!(&l.content, LayerContent::Smart(sm) if matches!(sm.source, SmartSource::Linked { .. })))
        .map(|(_, _, l)| l.id)
        .collect()
}
fn has_any_linked(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    if linked_layers(&d.doc).is_empty() { Err("the document has no linked smart object".into()) } else { Ok(()) }
}
/// Embed All Linked: reads every linked file first, so a missing one refuses the whole step.
fn embed_all_linked(s: &mut Session, _p: &Value) -> Result<Value> {
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let ids = linked_layers(doc);
    if ids.is_empty() {
        // Enabled only for a mixed selection (`mixed_selection`): nothing to embed, no step.
        return Ok(json!({"embedded": []}));
    }
    let mut sources = Vec::with_capacity(ids.len());
    for id in &ids {
        let src = &smart(doc, *id)?.source;
        let (file_name, bytes) = source_bytes(&doc.metadata, src).ok_or_else(|| {
            let path = match src {
                SmartSource::Linked { path } => path.as_str(),
                SmartSource::Embedded { .. } => "",
            };
            other(format!("the linked file can't be read: {path}"))
        })?;
        sources.push(SmartSource::Embedded { file_name, bytes });
    }
    let parent = doc.id;
    let contents: Vec<SmartContentsId> = ids.iter().map(|id| smart(doc, *id).map(|sm| sm.contents_id)).collect::<Result<_>>()?;
    s.edit("Embed All Linked", |doc, _| {
        for (id, src) in ids.iter().zip(sources) {
            smart_mut(doc, *id)?.source = src;
            refresh_or_fail(doc, *id)?;
        }
        Ok(())
    })?;
    s.smart_links.retain(|l| l.parent != parent || !contents.contains(&l.contents_id));
    Ok(json!({"embedded": ids.iter().map(|l| l.0).collect::<Vec<_>>()}))
}
fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}
fn has_smart_filters(s: &Session) -> std::result::Result<(), String> {
    if active_smart(s)?.smart_filters.is_empty() { Err("the smart object has no smart filters".into()) } else { Ok(()) }
}
/// Delete Filter Mask with `ifPresent` needs only a smart object.
pub(crate) fn smart_layer_active(s: &Session) -> std::result::Result<(), String> {
    active_smart(s).map(|_| ())
}
fn has_filter_mask(s: &Session) -> std::result::Result<(), String> {
    active_smart(s)?.filter_mask.as_ref().map(|_| ()).ok_or_else(|| "the smart object has no filter mask".into())
}
fn convertible(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    let id = d.active_layer.ok_or("no active layer")?;
    d.doc.layer(id).map(|_| ()).ok_or_else(|| "no active layer".into())
}
fn not_smart(s: &Session) -> std::result::Result<(), String> {
    convertible(s)?;
    if active_smart(s).is_ok() { Err("the layer is already a smart object".into()) } else { Ok(()) }
}

/// Convert to Smart Object: refused only when the single targeted layer is already a smart
/// object. A multi-layer selection can still be combined (nesting any smart object in it).
fn convertible_to_smart(s: &Session) -> std::result::Result<(), String> {
    convertible(s)?;
    if crate::layer_multi_cmds::selected(s).len() <= 1 { not_smart(s) } else { Ok(()) }
}

macro_rules! spec {
    ($id:literal, $label:literal, $menu:expr, $params:literal, $en:expr, $run:expr) => {
        CommandSpec { id: $id, label: $label, menu: $menu, shortcut: None, params: $params, enabled: $en, run: $run, journal: true }
    };
}

mod contents;
mod filters;
mod placing;
mod rendering;
mod source;

pub(crate) use contents::on_close;
pub use contents::{commit_child, contents_of, replace_contents_bytes, replace_contents_from_bytes};
use contents::{edit_contents, export_contents, is_smart_child, path_param, replace_contents, set_source, set_sources, update_all};
use filters::smart_mut;
pub(crate) use filters::{add_smart_filter, add_smart_filter_in, filter_mask_paintable, filter_mask_surface, refresh_after_filter_mask_edit};
use filters::{blending_options, delete_filter, edit_filters, move_filter, set_filter_params, set_filter_visible, smart, transfer_filters};
pub use placing::detach_psd;
pub(crate) use placing::{affine_homography, set_placement, shift_smart, transform_placement};
use placing::{convert, reset_transform, shift_layer, via_copy};
pub use placing::{layer_to_smart, layers_to_smart, placement};
pub use rendering::WarningRenderSources;
use rendering::refresh_or_fail;
pub use rendering::render_with_warnings_using;
#[cfg(test)]
use rendering::{NativeDigests, blend_surfaces, place, render_in};
pub use rendering::{SourceCacheStatistics, source_cache_statistics};
pub use rendering::{apply_smart_filters, purge_stack_cache, refresh, refresh_layer, render, render_below_filter, stack_cache_bytes, stack_image};
pub(crate) use rendering::{render_with_warnings, source_box};
#[cfg(test)]
use source::svg_source_image_in;
pub use source::vector_scale;
pub use source::{SourceImage, purge_source_cache, source_bytes, source_cache_bytes, source_decode_count, source_image, svg_source_image};
use source::{authorize_source, authorized_source_bytes};
pub(crate) use source::{restore_unrendered, take_caches};

const SO: &[&str] = &["Layer", "Smart Objects"];
const SF: &[&str] = &["Layer", "Smart Filter"];

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "layer.smartObjects.convertToSmartObject",
            "Convert to Smart Object",
            SO,
            r##"{"layer":id?} (default: combine selected layers)"##,
            convertible_to_smart,
            convert
        ),
        spec!(
            "filter.convertForSmartFilters",
            "Convert for Smart Filters",
            &["Filter"],
            r##"{"layer":id?} (default: combine selected layers)"##,
            not_smart,
            convert
        ),
        spec!("layer.smartObjects.newSmartObjectViaCopy", "New Smart Object via Copy", SO, r##"{"layer":id?}"##, one_embedded_smart, via_copy),
        spec!("layer.smartObjects.rasterize", "Rasterize", SO, r##"{"layer":id?}"##, only_smart_selected, |s, p| s
            .execute("layer.rasterize.smartObject", p.clone())),
        spec!(
            "layer.smartObjects.editContents",
            "Edit Contents",
            SO,
            r##"{"layer":id?} → opens the contents as a new document; saving (layer.smartObjects.saveContents) or closing it updates the smart object"##,
            top_selected_smart,
            edit_contents
        ),
        spec!(
            "layer.smartObjects.resetTransform",
            "Reset Transform",
            SO,
            r##"{"layer":id?} (the placement returns to 100 % of the current contents' own size with rotation, skew, Distort, Perspective and the Warp cleared, centred on the average of the placement's four corners; the smart filters stay; refused with nothing changed when the object can't be re-rendered (a visible filter PhotoCraft doesn't have, or contents that can't be read); one undo step)"##,
            can_reset_transform,
            reset_transform
        ),
        spec!("layer.smartObjects.saveContents", "Save Contents", &[], "{} (in an Edit Contents document)", is_smart_child, |s, _| {
            let i = s.active_index().ok_or(EngineError::NoDocument)?;
            Ok(json!({"updated": commit_child(s, i)?}))
        }),
        spec!(
            "layer.smartObjects.replaceContents",
            "Replace Contents…",
            SO,
            r##"{"layer":id?,"path":str}"##,
            |s| unmixed(s).and_then(|_| has_smart(s)),
            replace_contents
        ),
        spec!(
            "layer.smartObjects.exportContents",
            "Export Contents…",
            SO,
            r##"{"layer":id?,"path":str (another extension than the contents' own exports them in that format)}"##,
            |s| unmixed(s).and_then(|_| has_smart(s)),
            export_contents
        ),
        spec!(
            "layer.smartObjects.relinkToFile",
            "Relink to File…",
            SO,
            r##"{"layer":id?,"path":str}"##,
            |s| unmixed(s).and_then(|_| has_smart(s)),
            |s, p| {
                let path = path_param("layer.smartObjects.relinkToFile", p)?.to_string();
                set_source(s, p, "Relink to File", false, |_, _| Ok(SmartSource::Linked { path }))
            }
        ),
        spec!(
            "layer.smartObjects.updateModifiedContent",
            "Update Modified Content",
            SO,
            r##"{"layer":id?}"##,
            |s| unmixed(s).and_then(|_| has_linked(s)),
            |s, p| {
                let id = layer_param(s, p)?;
                s.edit("Update Modified Content", |doc, _| refresh_or_fail(doc, id))?;
                Ok(json!({"layer": id.0}))
            }
        ),
        spec!(
            "layer.smartObjects.updateChanged",
            "Update Changed Linked Content",
            &[],
            "{} — re-render the active document's linked smart objects whose files changed on disk since they were last seen (size or modification time); the desktop app does this by itself every two seconds, as Photoshop does while a document is open. Files seen for the first time are only remembered. One Update Modified Content undo step per file → {updated: [layer ids]}",
            |s| s.active().map(|_| ()).ok_or_else(|| "no document open".into()),
            crate::link_watch::update_changed
        ),
        spec!(
            "layer.smartObjects.updateAllModifiedContent",
            "Update All Modified Content",
            SO,
            "{}",
            |s| s.active().map(|_| ()).ok_or_else(|| "no document open".into()),
            |s, _| update_all(s)
        ),
        spec!(
            "layer.smartObjects.convertToLayers",
            "Convert to Layers",
            SO,
            r##"{"layer":id?} (default: the active layer when it is a smart object, else the top-most selected one; contents unpacked at the placement: one layer, or a group named after the smart object; smart filters are discarded)"##,
            any_selected_smart,
            |s, p| unpack::convert_to_layers(s, &selected_target(s, p, is_smart))
        ),
        spec!(
            "layer.smartObjects.convertToEmbedded",
            "Embed Linked",
            SO,
            r##"{"layer":id?} (default: with several layers selected, every selected linked smart object in one step, other layers skipped; else the active layer)"##,
            top_selected_linked,
            |s, p| match selected_linked(s, p) {
                Some(ids) => set_sources(s, &ids, "Convert to Embedded", true, embed_source),
                None => set_source(s, &selected_target(s, p, is_linked), "Convert to Embedded", true, embed_source),
            }
        ),
        spec!(
            "layer.smartObjects.embedAllLinked",
            "Embed All Linked",
            SO,
            "{} (every linked smart object of the active document becomes embedded in one history step; a linked file that can't be read refuses the whole step and the error names it; enabled for a selection that mixes smart objects with other layers, where a document without linked smart objects is left as it is) -> {embedded: [layer ids]}",
            |s| if mixed_selection(s) { has_doc(s) } else { has_any_linked(s) },
            embed_all_linked
        ),
        spec!(
            "layer.smartObjects.convertToLinked",
            "Convert to Linked…",
            SO,
            r##"{"layer":id?,"path":str} (writes the contents there; default: the active layer when it is a smart object, else the top-most selected one)"##,
            |s| if mixed_selection(s) { Ok(()) } else { has_smart(s) },
            |s, p| {
                let path = path_param("layer.smartObjects.convertToLinked", p)?.to_string();
                let p = &selected_target(s, p, is_smart);
                set_source(s, p, "Convert to Linked", false, |meta, src| {
                    let (_, bytes) = source_bytes(meta, src).ok_or_else(|| other("the smart object's contents are unavailable"))?;
                    crate::file_cmds::write_file(&path, &bytes)?;
                    Ok(SmartSource::Linked { path })
                })
            }
        ),
        // Smart filters
        spec!(
            "layer.smartFilter.disableSmartFilters",
            "Disable Smart Filters",
            SF,
            r##"{"layer":id?,"enabled":bool? (default: toggle)}"##,
            has_smart_filters,
            |s, p| {
                edit_filters(s, p, "Disable Smart Filters", |sm| {
                    sm.filters_enabled = p.get("enabled").and_then(Value::as_bool).unwrap_or(!sm.filters_enabled);
                    Ok(())
                })
            }
        ),
        spec!(
            "layer.smartFilter.deleteFilterMask",
            "Delete Filter Mask",
            SF,
            r##"{"layer":id?,"ifPresent":bool=false (true: a smart object without a filter mask is left as it is, as a Photoshop action's step needs where Photoshop added the mask by default)}"##,
            has_filter_mask,
            |s, p| {
                if p.get("ifPresent").and_then(Value::as_bool) == Some(true) {
                    let id = layer_param(s, p)?;
                    if smart(&s.active().ok_or(EngineError::NoDocument)?.doc, id)?.filter_mask.is_none() {
                        return Ok(Value::Null);
                    }
                }
                edit_filters(s, p, "Delete Filter Mask", |sm| {
                    sm.filter_mask = None;
                    Ok(())
                })
            }
        ),
        spec!(
            "layer.smartFilter.disableFilterMask",
            "Disable Filter Mask",
            SF,
            r##"{"layer":id?,"enabled":bool? (default: toggle)}"##,
            has_filter_mask,
            |s, p| {
                edit_filters(s, p, "Disable Filter Mask", |sm| {
                    if let Some(m) = &mut sm.filter_mask {
                        m.enabled = p.get("enabled").and_then(Value::as_bool).unwrap_or(!m.enabled);
                    }
                    Ok(())
                })
            }
        ),
        spec!(
            "layer.smartFilter.blendingOptions",
            "Blending Options…",
            SF,
            r##"{"layer":id?,"index":u32? (0 = bottom; default top),"blend":str?,"opacity":0..1?}"##,
            has_smart_filters,
            blending_options
        ),
        spec!("layer.smartFilter.clearSmartFilters", "Clear Smart Filters", SF, r##"{"layer":id?}"##, has_smart_filters, |s, p| {
            edit_filters(s, p, "Clear Smart Filters", |sm| {
                sm.smart_filters.clear();
                sm.filter_mask = None;
                Ok(())
            })
        }),
        spec!(
            "layer.smartFilter.setVisible",
            "Show/Hide Smart Filter",
            &[],
            r##"{"layer":id?,"index":u32?,"visible":bool? (default: toggle)}"##,
            has_smart_filters,
            set_filter_visible
        ),
        spec!(
            "layer.smartFilter.setParams",
            "Edit Smart Filter",
            &[],
            r##"{"layer":id?,"index":u32?,"params":{…} (merged),"replace":bool=false (params replace the stored ones instead)}"##,
            has_smart_filters,
            set_filter_params
        ),
        spec!("layer.smartFilter.delete", "Delete Smart Filter", &[], r##"{"layer":id?,"index":u32?}"##, has_smart_filters, delete_filter),
        spec!("layer.smartFilter.move", "Move Smart Filter", &[], r##"{"layer":id?,"index":u32?,"to":u32}"##, has_smart_filters, move_filter),
        spec!(
            "layer.smartFilter.transfer",
            "Move or Copy Smart Filters",
            &[],
            r##"{"from":id,"to":id,"filter":u32? (default: all, with the filter mask),"copy":bool=false}"##,
            has_doc,
            transfer_filters
        ),
    ]
}

mod stack_cache;
mod unpack;

#[cfg(test)]
mod menu_enabled_selection_tests;
#[cfg(test)]
mod reset_transform_enabled_tests;
#[cfg(test)]
mod tests;
