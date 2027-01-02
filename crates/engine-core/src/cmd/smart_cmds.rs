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

pub use crate::state::{SmartLink, SmartOrigin};

/// PSD placed-layer keys that describe the smart object's source; stale once we change it.
const PLACED_KEYS: [&[u8; 4]; 3] = [b"SoLd", b"PlLd", b"SoLE"];

/// Convert to Smart Object's refusal while a smart object it would nest has its contents open for editing.
pub const SMART_CONTENTS_OPEN: &str =
    "a smart object's contents are open for editing; close the contents document (save it first to keep its edits) before converting it";

/// Command id of a Photoshop smart filter PhotoCraft does not implement (kept verbatim from PSD).
pub use photocraft_io::smart_map::UNSUPPORTED_FILTER;

fn other(msg: impl Into<String>) -> EngineError {
    EngineError::Other(msg.into())
}

/// Update Modified Content on a smart object linked to a library graphic in an opened PSD (#18654):
/// PhotoCraft has no library service, so the layer keeps the pixels stored in the file.
const LIBRARY_UPDATE_UNSUPPORTED: &str =
    "the smart object is linked to a library graphic; updating it from the library is not supported, so it keeps the contents stored in the document";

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
    decode_source_with_warnings(file_name, bytes).map(|(document, _)| document)
}

/// [`decode_source`] with what an SVG lost on the way in (shapes opened as pixels, say), for the
/// commands that hand its layers to the user in place of the file.
fn decode_source_with_warnings(file_name: &str, bytes: &[u8]) -> Result<(Document, Vec<String>)> {
    if let Some(imported) =
        photocraft_io::try_import_smart_object_svg(file_name, bytes, 24_000_000).map_err(|error| crate::error::io_open_error(file_name, error))?
    {
        return Ok((imported.document, imported.warnings));
    }
    // Non-SVG sources must keep the common engine admission path, including its
    // allocation checkpoint, typed memory refusals and preview-only rejection.
    crate::file_cmds::import_placed(file_name, bytes).map(|document| (document, Vec::new())).map_err(|e| vector_refusal(file_name, bytes).unwrap_or(e))
}

/// How the error for smart-object contents that can't be read starts: it goes on with the quoted file name, `: ` and why.
const UNREADABLE_CONTENTS: &str = "can't read smart object contents";

/// How the error for an SVG that can't be rendered starts: it goes on with why, and does not name the file.
const UNREADABLE_SVG: &str = "can't render the SVG smart object: ";

/// Reuse the central format decision made by this render operation.
fn decode_source_classified(file_name: &str, bytes: &[u8], svg: bool) -> Result<Document> {
    if svg {
        // This API has no warning channel. Stack/source caches and contents edits must not
        // turn a partial SVG import into silently complete smart-object contents.
        return photocraft_io::svg::import_svg_bounded_images_strict(file_name, bytes, 24_000_000)
            .map(|imported| imported.document)
            .map_err(|e| unreadable_contents(file_name, &e.to_string()));
    }
    crate::file_cmds::import_placed(file_name, bytes).map_err(|e| match vector_refusal(file_name, bytes) {
        Some(refusal) => refusal,
        None => {
            // The importer's errors lead with the file's name (`io_open_error`): name it once.
            let reason = e.to_string();
            let reason = reason.strip_prefix(file_name).and_then(|rest| rest.strip_prefix(": ")).unwrap_or(&reason);
            // The typed memory refusals name it again inside their sentence: keep their reason, not the name.
            unreadable_contents(file_name, &reason.replace(&format!("“{file_name}”"), "the file"))
        }
    })
}

/// Why the contents in the file at `path` can't be read, when that is what `error` says.
pub fn unreadable_contents_reason<'a>(path: &str, error: &'a str) -> Option<&'a str> {
    error.split_once(&format!("{UNREADABLE_CONTENTS} \"{}\": ", base_name(path))).map(|(_, reason)| reason)
}

/// Whether [`unreadable_contents_reason`] says that the file is artwork PhotoCraft has no importer for.
pub fn is_vector_artwork_reason(reason: &str) -> bool {
    reason.starts_with(VECTOR_ARTWORK)
}

/// How the refusal of AI, PDF and EPS artwork begins ([`vector_refusal`]).
const VECTOR_ARTWORK: &str = "PhotoCraft doesn't open AI, PDF or EPS artwork";

/// The error for contents that can't be read. `reason` must not start with the file's name: callers that know it does strip it first.
fn unreadable_contents(file_name: &str, reason: &str) -> EngineError {
    other(format!("{UNREADABLE_CONTENTS} \"{file_name}\": {reason}"))
}

/// The refusal for AI, PDF and EPS artwork that can't be read as smart-object contents. These have no
/// PhotoCraft importer: PSD import keeps those bytes only for external editing, and the object's pixels
/// for display. When such a file can't be read, say so and name the way out, instead of the codec's
/// `unrecognized image format`, which told a user nothing about their edited `.ai` file (#11529). A file
/// that reads anyway (a raster mislabeled `.ai`) still reads, as any other extension does. `None` when
/// the file isn't named or sniffed as such artwork.
fn vector_refusal(file_name: &str, bytes: &[u8]) -> Option<EngineError> {
    let vector = photocraft_io::vector_preview::is_native_source(bytes)
        || matches!(file_name.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str(), "ai" | "pdf" | "eps");
    vector.then(|| {
        other(format!(
            "{UNREADABLE_CONTENTS} \"{file_name}\": {VECTOR_ARTWORK}; update the vector with layer.smartObjects.updateVectorSource, or replace the contents with an SVG, PNG, PSD or .pcraft file"
        ))
    })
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
/// New Smart Object via Copy, Edit Contents, Convert to Layers and Rasterize: greyed with
/// Lock All on a smart object the item would run on, and refused by the same check before
/// anything changes. Measured in the reference application (#18460). The partial locks
/// (pixels, position, artboard) were not measured and keep today's behaviour. A Lock All group
/// locks the smart objects inside it the same way (`Document::effective_locks`).
fn none_locked(s: &Session, ids: &[LayerId]) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    if ids.iter().any(|id| d.doc.layer(*id).is_some() && d.doc.effective_locks(*id).all) {
        return Err("the smart object is locked (Lock All)".into());
    }
    Ok(())
}
/// The run side of [`none_locked`] (#18460).
pub(crate) fn lock_all(s: &Session, ids: &[LayerId]) -> Result<()> {
    none_locked(s, ids).map_err(other)
}
/// Edit Smart Filter's [`lock_all`] refusal, for the layer the call names or the active one: asked
/// before a floating selection drops, so a refused edit leaves it floating (#31333).
pub(crate) fn filter_edit_refusal(s: &Session, p: &Value) -> Result<()> {
    lock_all(s, &[layer_param(s, p)?])
}
/// The enabled side of [`none_locked`], for the layers `targets` resolves without params; a
/// target that does not resolve leaves the refusal to the selection check before it.
fn targets_unlocked(s: &Session, targets: impl Fn(&Session, &Value) -> Result<Vec<LayerId>>) -> std::result::Result<(), String> {
    match targets(s, &json!({})) {
        Ok(ids) => none_locked(s, &ids),
        Err(_) => Ok(()),
    }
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
/// The Properties panel's Smart Object › Interpolation menu: a smart object that is not locked, itself or through
/// a group, and has no visible smart filter PhotoCraft doesn't have, so the menu greys where the command would refuse
/// (Lock All, or a re-render that would drop that filter). Linked contents that can't be read are left to the command's
/// own refusal: checking them here would read the linked file on every repaint.
fn can_set_interpolation(s: &Session) -> std::result::Result<(), String> {
    let sm = active_smart(s)?;
    let d = s.active().ok_or("no document open")?;
    if d.active_layer.is_some_and(|id| d.doc.effective_locks(id).all) {
        return Err("the smart object is locked (Lock All)".into());
    }
    if let Some(filter) = rendering::unapplied_filters(sm).first() {
        return Err(format!("the {filter} smart filter is not supported, so the smart object can't be re-rendered"));
    }
    Ok(())
}
/// A file embedded in an opened PSD is embedded, though PSD import keeps its uuid as a `Linked` path.
fn has_linked(s: &Session) -> std::result::Result<(), String> {
    let source = &active_smart(s)?.source;
    let meta = &s.active().ok_or("no document open")?.doc.metadata;
    if photocraft_io::linked::is_embedded(meta, source) { Err("the smart object is embedded".into()) } else { Ok(()) }
}
fn is_smart(l: &Layer) -> bool {
    matches!(l.content, LayerContent::Smart(_))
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
/// Whether `l` is an embedded smart object (including a PSD placed layer whose file is embedded in
/// the PSD).
fn is_embedded_smart(meta: &Metadata, l: &Layer) -> bool {
    is_smart(l) && !is_linked_outside(meta, l)
}
/// Why `layer.smartObjects.convertToLinked` refused the current target (#26924).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConvertToLinkedRefusal {
    /// A single non-group layer (linked smart object, pixel layer, Background, etc.) is not an embedded smart object.
    NotEmbedded,
    /// A group or multi-layer selection contains no embedded smart objects.
    NoneEmbedded,
}
impl ConvertToLinkedRefusal {
    pub const fn message(self) -> &'static str {
        match self {
            Self::NotEmbedded => "Cannot convert to linked: the selected layer is not an embedded smart object.",
            Self::NoneEmbedded => "Cannot convert to linked: none of the selected layers are embedded smart objects.",
        }
    }
}
/// Resolves the embedded smart object `layer.smartObjects.convertToLinked` acts on from the active
/// document's selection (#26924): the active layer if it is an embedded smart object, else the
/// top-most selected embedded smart object. Returns `None` when no document is open.
pub fn convert_to_linked_selection(s: &Session) -> Option<std::result::Result<LayerId, ConvertToLinkedRefusal>> {
    let d = s.active()?;
    if let Some(id) = d.active_layer
        && d.doc.layer(id).is_some_and(|l| is_embedded_smart(&d.doc.metadata, l))
    {
        return Some(Ok(id));
    }
    if let Ok(Some(layers)) = selected_layers(s)
        && let Some(target) = layers.iter().rev().find(|l| is_embedded_smart(&d.doc.metadata, l))
    {
        return Some(Ok(target.id));
    }
    let active_is_group = d.active_layer.and_then(|id| d.doc.layer(id)).is_some_and(Layer::is_group);
    let refusal = if d.selected_layers().len() != 1 || active_is_group { ConvertToLinkedRefusal::NoneEmbedded } else { ConvertToLinkedRefusal::NotEmbedded };
    Some(Err(refusal))
}
/// Convert to Linked… is enabled in a document with a smart object for the cases measured in the
/// reference application (#26924): an embedded smart object among the selection, and a single
/// selected linked smart object, pixel layer (Background included) or group without a smart object,
/// which the command refuses with a reason. A type or other layer, a group holding a smart object and
/// several layers none of them an embedded smart object were not measured and keep today's rule: the
/// active layer must be a smart object.
fn can_convert_to_linked(s: &Session) -> std::result::Result<(), String> {
    has_any_smart(s)?;
    if mixed_selection(s) || matches!(convert_to_linked_selection(s), Some(Ok(_))) {
        return Ok(());
    }
    if let Some([l]) = selected_layers(s)?.as_deref()
        && (is_smart(l) || l.is_group() || matches!(l.content, LayerContent::Raster(_)))
    {
        return Ok(());
    }
    has_smart(s)
}
/// Resolves the embedded smart object `layer.smartObjects.convertToLinked` acts on for `p`: the
/// layer a non-null `layer` param names (refused with a reason when it is not an embedded smart
/// object), else the one the selection gives (`convert_to_linked_selection`). The outer `Err` is an
/// unknown layer or no open document.
pub fn convert_to_linked_resolve(s: &Session, p: &Value) -> Result<std::result::Result<LayerId, ConvertToLinkedRefusal>> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    if p.get("layer").is_some_and(|v| !v.is_null()) {
        let id = layer_param(s, p)?;
        let layer = d.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
        if is_embedded_smart(&d.doc.metadata, layer) {
            return Ok(Ok(id));
        }
        let refusal = if layer.is_group() { ConvertToLinkedRefusal::NoneEmbedded } else { ConvertToLinkedRefusal::NotEmbedded };
        return Ok(Err(refusal));
    }
    convert_to_linked_selection(s).ok_or(EngineError::NoDocument)
}
fn convert_to_linked_target(s: &Session, p: &Value) -> Result<LayerId> {
    convert_to_linked_resolve(s, p)?.map_err(|r| other(r.message()))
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
/// Export Contents runs on smart object `id`: its file is kept in the document (#27007). A graphic linked to a library
/// was not measured and stays enabled.
fn exportable(s: &Session, id: LayerId) -> std::result::Result<(), String> {
    let doc = &s.active().ok_or("no document open")?.doc;
    let l = doc.layer(id).ok_or("no active layer")?;
    match &l.content {
        LayerContent::Smart(sm) if is_linked_outside(&doc.metadata, l) && !photocraft_io::linked::is_library_linked(&doc.metadata, &sm.source) => {
            Err("the smart object is linked; Export Contents works on an embedded smart object".into())
        }
        LayerContent::Smart(_) => Ok(()),
        other => Err(format!("the layer is {} {} layer, not a smart object", other.article(), other.kind_name())),
    }
}
/// Export Contents without `layer`: exactly one smart object selected, an embedded one (#27007).
fn one_exportable_smart(s: &Session) -> std::result::Result<(), String> {
    unmixed(s)?;
    has_smart(s)?;
    let Some(layers) = selected_layers(s)? else { return Ok(()) };
    if layers.len() > 1 {
        return Err("several smart objects are selected; Export Contents works on one smart object".into());
    }
    exportable(s, s.active().and_then(|d| d.active_layer).ok_or("no active layer")?)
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
    fits: impl Fn(&Layer) -> bool,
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
/// A PSD placed layer whose file is embedded in the PSD counts as embedded, as `has_linked` says.
fn top_selected_linked(s: &Session) -> std::result::Result<(), String> {
    let meta = &s.active().ok_or("no document open")?.doc.metadata;
    top_selected_is(s, |l| is_linked_outside(meta, l), "a linked smart object", has_linked)
}
/// The layer New Smart Object via Copy copies.
fn via_copy_target(s: &Session, p: &Value) -> Result<Vec<LayerId>> {
    Ok(vec![layer_param(s, p)?])
}
/// The smart objects Rasterize turns into pixels: the targets that are smart objects.
pub(crate) fn rasterize_targets(s: &Session, p: &Value) -> Result<Vec<LayerId>> {
    let ids = crate::layer_multi_cmds::targets(s, p)?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    Ok(ids.into_iter().filter(|id| d.doc.layer(*id).is_some_and(is_smart)).collect())
}
fn one_embedded_smart_unlocked(s: &Session) -> std::result::Result<(), String> {
    one_embedded_smart(s)?;
    targets_unlocked(s, via_copy_target)
}
fn only_smart_selected_unlocked(s: &Session) -> std::result::Result<(), String> {
    only_smart_selected(s)?;
    targets_unlocked(s, rasterize_targets)
}
fn top_selected_smart_unlocked(s: &Session) -> std::result::Result<(), String> {
    top_selected_smart(s)?;
    targets_unlocked(s, |s, p| Ok(vec![contents::edit_target(s, p)?]))
}
/// Replace Contents and Relink to File: the smart object (and every instance sharing its contents)
/// is not fully locked. Measured in the reference application (#26177).
fn replaceable_smart(s: &Session) -> std::result::Result<(), String> {
    unmixed(s).and_then(|_| has_smart(s))?;
    targets_unlocked(s, contents::replace_targets)
}
/// Replace Contents without a `layer` acts on the active smart object and its instances, so
/// several selected layers leave the target ambiguous. A group holding smart objects (no count) passes.
fn one_selected_for_replace(s: &Session) -> std::result::Result<(), String> {
    if selected_layers(s)?.is_some_and(|layers| layers.len() > 1) {
        return Err("select one smart object to replace its contents".into());
    }
    Ok(())
}
fn one_relinkable_smart(s: &Session) -> std::result::Result<(), String> {
    replaceable_smart(s)?;
    if selected_layers(s)?.is_some_and(|layers| layers.len() > 1) {
        return Err("select one smart object to relink to a file".into());
    }
    Ok(())
}
fn any_selected_smart_unlocked(s: &Session) -> std::result::Result<(), String> {
    any_selected_smart(s)?;
    targets_unlocked(s, |s, p| unpack::convert_targets(s, &selected_target(s, p, is_smart)))
}
/// Embed Linked without `layer` and with several layers selected: every selected linked smart
/// object, top-most first, other layer kinds skipped (#18459). `None` runs it on one layer.
fn selected_linked(s: &Session, p: &Value) -> Option<Vec<LayerId>> {
    if p.get("layer").is_some_and(|v| !v.is_null()) {
        return None;
    }
    let meta = &s.active()?.doc.metadata;
    let layers = selected_layers(s).ok()??;
    let ids: Vec<LayerId> = layers.iter().rev().filter(|l| is_linked_outside(meta, l)).map(|l| l.id).collect();
    (layers.len() > 1 && !ids.is_empty()).then_some(ids)
}
/// Embedded targets for the menu's folder picker, top-most first. The picker requires several
/// selected layers, at least one embedded Smart Object and no selected group holding Smart Objects.
pub fn convert_to_linked_folder_targets(s: &Session) -> Option<Vec<LayerId>> {
    if s.active()?.selected_layers().len() <= 1 {
        return None;
    }
    selected_embedded(s, &Value::Null).ok()
}
/// Convert to Linked into a folder: `layer` when explicitly given (must be an embedded smart
/// object), otherwise the directly selected embedded smart objects, top-most first. A selected
/// group holding Smart Objects refuses conversion of the selection (#26919).
pub(crate) fn selected_embedded(s: &Session, p: &Value) -> Result<Vec<LayerId>> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let meta = &d.doc.metadata;
    if p.get("layer").is_some_and(|v| !v.is_null()) {
        let id = layer_param(s, p)?;
        let layer = d.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
        return if is_embedded_smart(meta, layer) { Ok(vec![id]) } else { Err(other("the layer is not an embedded smart object")) };
    }
    let layers = selected_layers(s).map_err(other)?.ok_or_else(|| other("a selected group holds Smart Objects"))?;
    let ids: Vec<LayerId> = layers.iter().rev().filter(|l| is_embedded_smart(meta, l)).map(|l| l.id).collect();
    if ids.is_empty() {
        return Err(other("no embedded smart object selected"));
    }
    Ok(ids)
}
/// What Convert to Linked into `folder` refuses before it writes anything: the targets
/// ([`selected_embedded`]), the folder, each target's file name and its embedded contents.
pub(crate) fn convert_to_linked_folder_refusal(s: &Session, p: &Value, folder: &str) -> Result<()> {
    let ids = selected_embedded(s, p)?;
    contents::check_folder_conversion(s, &ids, folder)
}
/// Embed Linked's one layer when `layer` is not given (see `selected_target`): a smart object
/// linked to a file outside the document.
fn selected_linked_target(s: &Session, p: &Value) -> Value {
    let Some(d) = s.active() else { return p.clone() };
    selected_target(s, p, |l| is_linked_outside(&d.doc.metadata, l))
}
/// The layer a command that is enabled by the selection runs on when `layer` is not given: the
/// active layer when it is one (`fits`), else the top-most selected layer that is.
fn selected_target(s: &Session, p: &Value, fits: impl Fn(&Layer) -> bool) -> Value {
    if p.get("layer").is_some_and(|v| !v.is_null()) {
        return p.clone();
    }
    let Some(d) = s.active() else { return p.clone() };
    if d.active_layer.and_then(|id| d.doc.layer(id)).is_some_and(&fits) {
        return p.clone();
    }
    let Ok(Some(layers)) = selected_layers(s) else { return p.clone() };
    let Some(target) = layers.iter().rev().find(|l| fits(l)) else { return p.clone() };
    let mut p = p.as_object().cloned().unwrap_or_default();
    p.insert("layer".into(), json!(target.id.0));
    Value::Object(p)
}
fn linked_layers(doc: &Document) -> Vec<LayerId> {
    let embedded = photocraft_io::linked::embedded_uuids(&doc.metadata);
    doc.walk()
        .into_iter()
        .filter(|(_, _, l)| matches!(&l.content, LayerContent::Smart(sm) if matches!(&sm.source, SmartSource::Linked { path } if !embedded.contains(path))))
        .map(|(_, _, l)| l.id)
        .collect()
}
/// Document-wide smart-object commands (Update All Modified Content, Embed All Linked): enabled
/// whenever the document contains at least one smart object, embedded or linked (#18462).
fn has_any_smart(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    if d.doc.walk().into_iter().any(|(_, _, l)| matches!(l.content, LayerContent::Smart(_))) { Ok(()) } else { Err("the document has no smart object".into()) }
}
/// Embed All Linked: reads every linked file first, so a missing one refuses the whole step.
/// With only embedded smart objects in the document, records one history step and changes nothing.
fn embed_all_linked(s: &mut Session, _p: &Value) -> Result<Value> {
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let ids = linked_layers(doc);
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
    let warnings = s.edit("Embed All Linked Smart Objects", |doc, _| {
        let mut warnings = std::collections::BTreeSet::new();
        for (id, src) in ids.iter().zip(sources) {
            warnings.extend(contents::unreadable_warp_note(doc, *id)?);
            let sm = smart_mut(doc, *id)?;
            sm.source = src;
            sm.source_size = None;
            warnings.extend(rendering::unapplied_filters(smart(doc, *id)?).iter().map(|name| rendering::unapplied_filter_warning(name)));
            refresh_or_fail(doc, *id)?;
        }
        Ok(warnings)
    })?;
    s.smart_links.retain(|l| l.parent != parent || !contents.contains(&l.contents_id));
    let warnings: Vec<_> = warnings.into_iter().collect();
    Ok(json!({"embedded": ids.iter().map(|l| l.0).collect::<Vec<_>>(), "warnings": warnings}))
}
fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}
pub(crate) fn has_smart_filters(s: &Session) -> std::result::Result<(), String> {
    if active_smart(s)?.smart_filters.is_empty() { Err("the smart object has no smart filters".into()) } else { Ok(()) }
}
/// Edit Smart Filter: not on a locked smart object, refused before a floating selection drops (#31333).
fn has_editable_smart_filters(s: &Session) -> std::result::Result<(), String> {
    has_smart_filters(s)?;
    none_locked(s, s.active().and_then(|d| d.active_layer).as_slice())
}
/// Edit Smart Filter naming its layer is judged on that smart object, not on the active layer, as the run does
/// (it makes the named layer active first): its filters and its Lock All decide. `None` for other commands and
/// calls that name no layer (the active layer's check stands); a `layer` that cannot be resolved is refused with the
/// lookup's error.
pub(crate) fn explicit_filter_edit_enabled(s: &Session, id: &str, p: &Value) -> Option<std::result::Result<(), String>> {
    if id != "layer.smartFilter.setParams" {
        return None;
    }
    // A `layer` that names nothing is refused with its reason, as the run does; only a call without one falls back to
    // the active layer's check.
    let layer = match crate::commands::explicit_layer(s, p) {
        Ok(Some(layer)) => layer,
        Ok(None) => return None,
        Err(e) => return Some(Err(e.to_string())),
    };
    let d = s.active()?;
    Some(match d.doc.layer(layer).map(|l| &l.content) {
        None => Err(format!("no layer with id {}", layer.0)),
        Some(LayerContent::Smart(sm)) if sm.smart_filters.is_empty() => Err("the smart object has no smart filters".into()),
        Some(LayerContent::Smart(_)) => none_locked(s, &[layer]),
        Some(other) => Err(format!("the named layer is {} {} layer, not a smart object", other.article(), other.kind_name())),
    })
}
fn filter_target<'a>(s: &'a Session, p: &Value) -> Result<&'a SmartObject> {
    let id = layer_param(s, p)?;
    smart(&s.active().ok_or(EngineError::NoDocument)?.doc, id)
}

fn has_filter_mask(s: &Session) -> std::result::Result<(), String> {
    active_smart(s)?.filter_mask.as_ref().map(|_| ()).ok_or_else(|| "the smart object has no filter mask".into())
}
/// Layer › Smart Filter works on one smart object: its entries, and calls that name no layer, are refused with several
/// layers selected (#30609). A call that names its layer goes by [`named_smart_filter_check`] instead.
fn one_layer_selected(s: &Session) -> std::result::Result<(), String> {
    if s.active().is_some_and(|d| d.selected_layers().len() > 1) { Err("several layers are selected: select one smart object".into()) } else { Ok(()) }
}
// The selection is judged first: with several layers selected that is the reason, whichever of them is active.
fn menu_has_smart_filters(s: &Session) -> std::result::Result<(), String> {
    one_layer_selected(s)?;
    has_smart_filters(s)
}
fn menu_has_filter_mask(s: &Session) -> std::result::Result<(), String> {
    one_layer_selected(s)?;
    has_filter_mask(s)
}
/// What a Layer › Smart Filter command that names its layer asks of it, whatever else is selected; `None` for the
/// other commands. It judges the layer `p` names, not the active one, so an enablement query (`is_enabled_with`) and a
/// call that makes that layer active first (`execute`) agree.
pub(crate) fn named_smart_filter_check(s: &Session, id: &str, p: &Value) -> Option<std::result::Result<(), String>> {
    // On a smart object the call names, Lock All counts as it does for the active one (and Clear stays enabled under it).
    if let Some(checked) = explicit_filter_lock_enabled(s, id, p) {
        return Some(checked);
    }
    let check: fn(&SmartObject) -> std::result::Result<(), String> = match id {
        "layer.smartFilter.disableSmartFilters" | "layer.smartFilter.blendingOptions" | "layer.smartFilter.clearSmartFilters" => smart_filters_of,
        "layer.smartFilter.deleteFilterMask" | "layer.smartFilter.disableFilterMask" => filter_mask_of,
        _ => return None,
    };
    Some(named_smart(s, p).and_then(check))
}
fn smart_filters_of(sm: &SmartObject) -> std::result::Result<(), String> {
    if sm.smart_filters.is_empty() { Err("the smart object has no smart filters".into()) } else { Ok(()) }
}
fn filter_mask_of(sm: &SmartObject) -> std::result::Result<(), String> {
    sm.filter_mask.as_ref().map(|_| ()).ok_or_else(|| "the smart object has no filter mask".into())
}
/// The smart object the `layer` param of `p` names.
fn named_smart<'a>(s: &'a Session, p: &Value) -> std::result::Result<&'a SmartObject, String> {
    let d = s.active().ok_or("no document open")?;
    let Some(id) = crate::commands::explicit_layer(s, p).map_err(|e| e.to_string())? else { return active_smart(s) };
    match &d.doc.layer(id).ok_or("no such layer")?.content {
        LayerContent::Smart(sm) => Ok(sm),
        other => Err(format!("the layer is {} {} layer, not a smart object", other.article(), other.kind_name())),
    }
}
/// Clear Smart Filters (its spec needs the id as a literal).
const CLEAR_ID: &str = "layer.smartFilter.clearSmartFilters";
/// Lock All on the smart object itself, which keeps its smart filters and filter mask (#30610).
/// Partial locks, and a locked group around it, were not measured and keep the old behaviour.
fn filters_unlocked(s: &Session, id: LayerId) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    if d.doc.layer(id).is_some_and(|l| l.locks.all) {
        return Err("the smart object is locked (Lock All)".into());
    }
    Ok(())
}
fn active_filters_unlocked(s: &Session) -> std::result::Result<(), String> {
    s.active().and_then(|d| d.active_layer).map_or(Ok(()), |id| filters_unlocked(s, id))
}
fn can_disable_smart_filters(s: &Session) -> std::result::Result<(), String> {
    menu_has_smart_filters(s)?;
    active_filters_unlocked(s)
}
fn can_delete_filter_mask(s: &Session) -> std::result::Result<(), String> {
    menu_has_filter_mask(s)?;
    active_filters_unlocked(s)
}
/// The smart object a Smart Filter call runs on, as `layer_param` resolves it: the layer the call names when the
/// document has it, else the active layer.
fn filters_target<'a>(s: &'a Session, p: &Value) -> std::result::Result<(LayerId, &'a SmartObject), String> {
    let d = s.active().ok_or("no document open")?;
    let named = crate::commands::explicit_layer(s, p).ok().flatten().filter(|id| d.doc.layer(*id).is_some());
    let which = if named.is_some() { "the named layer" } else { "the active layer" };
    let id = match named {
        Some(id) => id,
        None => d.active_layer.ok_or("no active layer")?,
    };
    match &d.doc.layer(id).ok_or("no active layer")?.content {
        LayerContent::Smart(sm) => Ok((id, sm)),
        other => Err(format!("{which} is {} {} layer, not a smart object", other.article(), other.kind_name())),
    }
}
/// Disable / Enable Smart Filters, Add / Delete Filter Mask and Clear Smart Filters naming their layer are judged on that
/// layer, not on the active one, as the run does (it makes the named layer the target). Clear stays enabled under Lock All.
/// `None` for other commands and calls that name no layer.
pub(crate) fn explicit_filter_lock_enabled(s: &Session, id: &str, p: &Value) -> Option<std::result::Result<(), String>> {
    if !matches!(id, "layer.smartFilter.disableSmartFilters" | "layer.smartFilter.deleteFilterMask" | ADD_MASK_ID | CLEAR_ID) {
        return None;
    }
    let d = s.active()?;
    crate::commands::explicit_layer(s, p).ok().flatten().filter(|layer| d.doc.layer(*layer).is_some())?;
    Some(filters_target(s, p).and_then(|(layer, sm)| {
        if id == ADD_MASK_ID {
            return filter_mask_addable(s, layer, sm);
        }
        if id == "layer.smartFilter.deleteFilterMask" {
            if sm.filter_mask.is_none() {
                return Err("the smart object has no filter mask".into());
            }
            return filters_unlocked(s, layer);
        }
        if sm.smart_filters.is_empty() {
            return Err("the smart object has no smart filters".into());
        }
        if id == CLEAR_ID { Ok(()) } else { filters_unlocked(s, layer) }
    }))
}
/// Is `id` with `p` a Clear Smart Filters that leaves a smart object with filters alone because of Lock All? It adds no
/// History step, so `Session::dispatch` keeps a floating selection floating for it, and the journal keeps no step.
pub(crate) fn clear_does_nothing(s: &Session, id: &str, p: &Value) -> bool {
    id == CLEAR_ID && filters_target(s, p).is_ok_and(|(layer, sm)| !sm.smart_filters.is_empty() && filters_unlocked(s, layer).is_err())
}
/// Delete Filter Mask with `ifPresent`: enabled on any smart object, but one with a filter mask and Lock All is
/// refused, as the run refuses it.
pub(crate) fn delete_mask_if_present_enabled(s: &Session, p: &Value) -> std::result::Result<(), String> {
    let (layer, sm) = filters_target(s, p)?;
    if sm.filter_mask.is_some() { filters_unlocked(s, layer) } else { Ok(()) }
}
/// Add Filter Mask, whose spec needs the id as a literal too (#30607).
const ADD_MASK_ID: &str = "layer.smartFilter.addFilterMask";
fn can_add_filter_mask(s: &Session) -> std::result::Result<(), String> {
    let id = s.active().ok_or("no document open")?.active_layer.ok_or("no active layer")?;
    filter_mask_addable(s, id, active_smart(s)?)
}
/// Whether smart object `id` can get a filter mask: it has filters, none of them would lose its effect in a new render,
/// it has no mask yet, and no Lock All.
fn filter_mask_addable(s: &Session, id: LayerId, sm: &SmartObject) -> std::result::Result<(), String> {
    if sm.smart_filters.is_empty() {
        return Err("the smart object has no smart filters".into());
    }
    if sm.filter_mask.is_some() {
        return Err("the smart object already has a filter mask".into());
    }
    filters_unlocked(s, id)?;
    filters::refuse_kept_filter(sm, None).map_err(|e| e.to_string())
}
fn convertible(s: &Session) -> std::result::Result<(), String> {
    let mode = s.active().ok_or("no document open")?.doc.mode;
    match mode {
        ColorMode::Bitmap => return Err("Convert to Smart Object is unavailable in Bitmap mode".into()),
        ColorMode::Indexed => return Err("Convert to Smart Object is unavailable in Indexed Color mode".into()),
        _ => {}
    }
    super::enabled::has_layer(s)
}
/// Convert to Smart Object and Convert for Smart Filters naming their layer wrap only that layer, whatever else is
/// selected (`placing::convert_targets`): the lock that counts is that layer's, not the selection's (#26177).
/// `None` for other commands and calls that name no layer.
pub(crate) fn explicit_convert_enabled(s: &Session, id: &str, p: &Value) -> Option<std::result::Result<(), String>> {
    let base: fn(&Session) -> std::result::Result<(), String> = match id {
        "layer.smartObjects.convertToSmartObject" => convertible,
        "filter.convertForSmartFilters" => not_smart,
        _ => return None,
    };
    let layer = crate::commands::explicit_layer(s, p).ok().flatten()?;
    Some(base(s).and_then(|_| none_locked(s, &[layer])))
}
/// Replace Contents and Relink to File naming their layer: judged on that smart object and every
/// instance sharing its contents, not on the active layer, as the run does (#26177).
pub(crate) fn explicit_replace_enabled(s: &Session, id: &str, p: &Value) -> Option<std::result::Result<(), String>> {
    if !matches!(id, "layer.smartObjects.replaceContents" | "layer.smartObjects.relinkToFile") {
        return None;
    }
    crate::commands::explicit_layer(s, p).ok().flatten()?;
    Some(contents::replace_targets(s, p).map_err(|e| e.to_string()).and_then(|ids| none_locked(s, &ids)))
}
/// Export Contents naming its layer exports that smart object whatever else is selected (#27007). A `layer` that
/// names no layer is refused with its reason, as the run does, instead of judging the selection.
pub(crate) fn explicit_export_enabled(s: &Session, id: &str, p: &Value) -> Option<std::result::Result<(), String>> {
    if id != "layer.smartObjects.exportContents" {
        return None;
    }
    let layer = match crate::commands::explicit_layer(s, p) {
        Ok(Some(layer)) => layer,
        Ok(None) => return None,
        Err(e) => return Some(Err(e.to_string())),
    };
    if s.active()?.doc.layer(layer).is_none() {
        return Some(Err(format!("no layer with id {}", layer.0)));
    }
    Some(exportable(s, layer))
}
fn not_smart(s: &Session) -> std::result::Result<(), String> {
    super::enabled::has_layer(s)?;
    if active_smart(s).is_ok() { Err("the layer is already a smart object".into()) } else { Ok(()) }
}

/// Convert to Smart Object: also live on a layer that is already a smart object, which it nests in a new one, as
/// the reference does (#18485); a multi-layer selection nests any smart object in it the same way.
fn convertible_to_smart(s: &Session) -> std::result::Result<(), String> {
    convertible(s)?;
    // Lock All on a layer it would wrap greys the item, as in the reference application (#26177).
    targets_unlocked(s, placing::convert_targets)
}

macro_rules! spec {
    ($id:literal, $label:literal, $menu:expr, $params:literal, $en:expr, $run:expr) => {
        CommandSpec { id: $id, label: $label, menu: $menu, shortcut: None, params: $params, enabled: $en, run: $run, journal: true }
    };
}

mod contents;
mod filters;
mod interpolation;
pub(crate) mod mockup;
mod placing;
mod rendering;
#[cfg(test)]
mod reset_transform_noop_tests;
mod source;

pub(crate) use contents::on_close;
pub(crate) use contents::replace_placed_contents;
pub(crate) use contents::unreadable_warp_note;
pub use contents::{
    Fit, commit_child, contents_of, detach_psd_in_frame, detach_psd_in_pixels, replace_contents_bytes, replace_contents_fit, replace_contents_from_bytes,
};
use contents::{
    convert_to_embedded, convert_to_embedded_layers, convert_to_linked_folder, edit_contents, export_contents, is_smart_child, path_param, replace_contents,
    set_source, update_all,
};
pub use filters::filter_mask_paintable;
#[cfg(test)]
pub(crate) use filters::refresh_after_filter_mask_edit;
use filters::smart_mut;
pub use filters::takes_smart_filters;
pub(crate) use filters::{add_smart_filter, add_smart_filter_in, admit_transfer, filter_mask_surface, refresh_after_filter_mask_edit_in};
use filters::{blending_options, delete_filter, edit_filters, move_filter, set_filter_params, set_filter_visible, smart, transfer_filters};
pub use placing::detach_psd;
pub(crate) use placing::document_of_layers;
pub(crate) use placing::{
    affine_homography, empty_layer_to_smart, pixel_transform_and_box, placement_box, redraw_moved, set_placement, shift_smart, transform_placement,
};
use placing::{convert, reset_transform, shift_layer, via_copy};
pub use placing::{layer_has_smart_content, layer_to_smart, layers_to_smart, pixel_placement, placed_box, placed_box_with_placement, placement};
pub use rendering::WarningRenderSources;
pub use rendering::render_with_warnings_using;
#[cfg(test)]
use rendering::{NativeDigests, blend_surfaces, place, render_in};
pub use rendering::{PIN_SPACE, PIN_SPACE_OBJECT, is_blur_gallery, with_pin_space};
pub use rendering::{SourceCacheStatistics, source_cache_statistics};
pub use rendering::{
    apply_smart_filters, object_bounds, purge_stack_cache, refresh, refresh_layer, render, render_below_filter, stack_cache_bytes, stack_image,
    with_source_context,
};
pub(crate) use rendering::{drawn_frame, render_with_warnings, source_box};
use rendering::{refresh_link_or_fail, refresh_or_fail};
pub(crate) use rendering::{refresh_modified, require_refresh};
pub(crate) use source::authorize_source;
use source::authorized_source_bytes;
#[cfg(test)]
use source::svg_source_image_in;
pub use source::vector_scale;
pub(crate) use source::{RasterConversion, raster_profile, restore_unrendered, take_caches};
pub use source::{SourceImage, purge_source_cache, source_bytes, source_cache_bytes, source_decode_count, source_image, svg_source_image};
pub use unpack::asks_to_retain_transforms;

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
            |s| not_smart(s).and_then(|_| targets_unlocked(s, placing::convert_targets)),
            convert
        ),
        spec!("layer.convertToMockup", "Convert to Mockup", &["Layer"], r#"{"mode":str?}"#, mockup::enabled, |s, p| {
            if let Some(mode) = p["mode"].as_str()
                && mode != "fabric"
            {
                return Err(bad("layer.convertToMockup", "unsupported mode"));
            }
            mockup::convert(s, p["mode"] == "fabric")
        }),
        spec!("layer.smartObjects.newSmartObjectViaCopy", "New Smart Object via Copy", SO, r##"{"layer":id?}"##, one_embedded_smart_unlocked, |s, p| {
            lock_all(s, &via_copy_target(s, p)?)?;
            via_copy(s, p)
        }),
        spec!("layer.smartObjects.rasterize", "Rasterize", SO, r##"{"layer":id?}"##, only_smart_selected_unlocked, |s, p| s
            .execute("layer.rasterize.smartObject", p.clone())),
        spec!(
            "layer.smartObjects.editContents",
            "Edit Contents",
            SO,
            r##"{"layer":id?} → opens the contents as a new document; saving it (layer.smartObjects.saveContents) updates the smart object; closing it without saving discards the unsaved edits"##,
            top_selected_smart_unlocked,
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
        spec!(
            "layer.smartObjects.setInterpolation",
            "Smart Object Interpolation",
            &[],
            r##"{"layer":id?,"interpolation":"nearest"|"nearestNeighbor"|"bilinear"|"bicubic"} → {layer,interpolation} (the resampling the placement is rendered with; the object re-renders from its source in one undo step; the same value again changes nothing; refused with nothing changed when the object can't be re-rendered or is locked (Lock All); the Properties panel's Interpolation menu for a smart object; #12802)"##,
            can_set_interpolation,
            interpolation::set_interpolation
        ),
        spec!(
            "layer.smartObjects.saveContents",
            "Save Contents",
            &[],
            "{} (in an Edit Contents document) -> {updated: bool, warnings: [str]}",
            is_smart_child,
            |s, _| {
                let i = s.active_index().ok_or(EngineError::NoDocument)?;
                let warnings = commit_child(s, i)?;
                Ok(json!({"updated": warnings.is_some(), "warnings": warnings.unwrap_or_default()}))
            }
        ),
        spec!(
            "layer.smartObjects.replaceContents",
            "Replace Contents…",
            SO,
            r##"{"layer":id?,"path":str,"fit":"contents"|"cover"|"contain"|"none"?} → {layer,instances,warnings} — fit "contents" (the default) fills every instance’s existing frame: its position, rotation and size are kept (as Photoshop’s Replace Contents), so a file of another pixel size doesn’t change the object’s box, a repeated Replace Contents fills that same frame again, and a warp of the contents follows them into their new source space. "cover" and "contain" keep the new contents’ shape, scaled uniformly to cover the frame or to fit inside it and centred on it (what a cover extends past the frame is not cropped; a later Replace Contents fills the box these contents were placed in); "none" keeps each placement as it is, so the new contents show at their own pixel size from the old placement’s origin (a warp is kept as it is too, over the old contents’ box, so new contents of another size are warped by that box). Any other fit is refused with nothing changed. warnings report an instance whose frame couldn’t be measured or rescaled (its transform was kept), contents of another shape being stretched to fill the frame or extending past it, a warp "none" left on the old contents’ box, a smart filter that isn’t applied, and each instance (named with its id) whose warp from the PSD couldn’t be read, so it is drawn without that warp"##,
            |s| {
                replaceable_smart(s)?;
                one_selected_for_replace(s)
            },
            replace_contents
        ),
        spec!(
            "layer.smartObjects.exportContents",
            "Export Contents…",
            SO,
            r##"{"layer":id?,"path":str (another extension than the contents' own exports them in that format)}"##,
            one_exportable_smart,
            export_contents
        ),
        spec!("layer.smartObjects.relinkToFile", "Relink to File…", SO, r##"{"layer":id?,"path":str}"##, one_relinkable_smart, |s, p| {
            lock_all(s, &contents::replace_targets(s, p)?)?;
            let path = path_param("layer.smartObjects.relinkToFile", p)?.to_string();
            let file_name = base_name(&path);
            set_source(s, p, "Relink to File", false, false, |_, _| Ok(SmartSource::Linked { path })).map_err(|e| match e {
                // The SVG renderer only sees the file's bytes: name the file here (#31767).
                EngineError::Other(message) => match message.strip_prefix(UNREADABLE_SVG) {
                    Some(reason) => unreadable_contents(&file_name, reason),
                    None => EngineError::Other(message),
                },
                e => e,
            })
        }),
        spec!(
            "layer.smartObjects.updateModifiedContent",
            "Update Modified Content",
            SO,
            r##"{"layer":id?} -> {layer, warnings: [str]} (warnings report a layer whose warp from the PSD couldn't be read, so it is drawn without that warp)"##,
            |s| unmixed(s).and_then(|_| has_linked(s)),
            |s, p| {
                let id = layer_param(s, p)?;
                let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
                if photocraft_io::linked::is_library_linked(&doc.metadata, &smart(doc, id)?.source) {
                    return Err(other(LIBRARY_UPDATE_UNSUPPORTED));
                }
                let warnings = s.edit("Update Modified Smart Object", |doc, _| {
                    let note = contents::unreadable_warp_note(doc, id)?;
                    refresh_link_or_fail(doc, id, true)?;
                    Ok(note)
                })?;
                Ok(json!({"layer": id.0, "warnings": warnings.into_iter().collect::<Vec<_>>()}))
            }
        ),
        spec!(
            "layer.smartObjects.updateChanged",
            "Update Changed Linked Content",
            &[],
            "{} — re-render the active document's linked smart objects whose files changed on disk since they were last seen (size or modification time); the desktop app does this by itself every two seconds, as Photoshop does while a document is open. Files seen for the first time are only remembered. One Update Smart Objects undo step per file → {updated: [layer ids], warnings?: [str]}; warnings is only there when an updated layer's warp from the PSD couldn't be read, so it is drawn without that warp",
            |s| s.active().map(|_| ()).ok_or_else(|| "no document open".into()),
            crate::link_watch::update_changed
        ),
        spec!(
            "layer.smartObjects.updateAllModifiedContent",
            "Update All Modified Content",
            SO,
            "{} -> {updated: [layer ids], warnings: [str]} (warnings report each updated layer whose warp from the PSD couldn't be read, so it is drawn without that warp)",
            has_any_smart,
            |s, _| update_all(s)
        ),
        spec!(
            "layer.smartObjects.convertToLayers",
            "Convert to Layers",
            SO,
            r##"{"layer":id?, "retainFilters":bool?, "retainTransforms":bool?} (default: the active layer when it is a smart object, else the top-most selected one; contents unpacked at the placement: one layer, or a group named after the smart object; smart filters are discarded unless retainFilters is true, which bakes them into the pixels of contents that are one layer; several layers drop them anyway. retainTransforms false, on a scaled, rotated, skewed or distorted smart object, unpacks the contents at their own size, unrotated, centred where the object sits; default true keeps the transform)"##,
            any_selected_smart_unlocked,
            |s, p| unpack::convert_to_layers(s, &selected_target(s, p, is_smart))
        ),
        spec!(
            "layer.smartObjects.convertToEmbedded",
            "Embed Linked",
            SO,
            r##"{"layer":id?} (every linked smart object that links to the same file is embedded with it; default: with several layers selected, every selected linked smart object in one step, other layers skipped; else the active layer)"##,
            top_selected_linked,
            |s, p| match selected_linked(s, p) {
                Some(ids) => convert_to_embedded_layers(s, &ids),
                None => convert_to_embedded(s, &selected_linked_target(s, p)),
            }
        ),
        spec!(
            "layer.smartObjects.embedAllLinked",
            "Embed All Linked",
            SO,
            "{} (every linked smart object of the active document becomes embedded in one history step; a linked file that can't be read refuses the whole step and the error names it) -> {embedded: [layer ids], warnings: [str]}",
            has_any_smart,
            embed_all_linked
        ),
        spec!(
            "layer.smartObjects.convertToLinked",
            "Convert to Linked…",
            SO,
            r##"{"layer":id?,"path":str?,"folder":str?} (with `path`: writes the contents there and links that layer alone, leaving copies that shared its contents embedded; with `folder`: writes each target to its own `<layer name>.<ext>` file in one history step without overwriting existing files, a relative `folder` taken from the working directory and linked by its absolute path, and only embedded contents the document holds are written, never a file on disk; the files written are removed again when the step fails; default target: the active layer when it is an embedded smart object, else the top-most selected embedded smart object for `path`, directly selected embedded smart objects for `folder`; with `folder` and no `layer`, a selected group holding Smart Objects is refused; an explicit `layer` with `folder` must be embedded)"##,
            can_convert_to_linked,
            |s, p| {
                const CMD: &str = "layer.smartObjects.convertToLinked";
                let has_folder = p.get("folder").is_some_and(|v| !v.is_null());
                let has_path = p.get("path").is_some_and(|v| !v.is_null());
                if has_folder && has_path {
                    return Err(bad(CMD, "pass either `path` or `folder`, not both"));
                }
                if has_folder {
                    let folder = p.get("folder").and_then(Value::as_str).filter(|s| !s.is_empty()).ok_or_else(|| bad(CMD, "pass a non-empty `folder`"))?;
                    let ids = selected_embedded(s, p)?;
                    return convert_to_linked_folder(s, &ids, folder);
                }
                let target = convert_to_linked_target(s, p)?;
                let path = p.get("path").and_then(Value::as_str).filter(|s| !s.is_empty()).ok_or_else(|| bad(CMD, "pass `path` or `folder`"))?.to_string();
                let p = json!({"layer": target.0});
                // The reference names the History state "Convert Smart Object to Linked" (#26923).
                set_source(s, &p, "Convert Smart Object to Linked", false, true, |meta, src| {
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
            r##"{"layer":id?,"enabled":bool? (default: toggle)} (refused on a smart object with Lock All)"##,
            can_disable_smart_filters,
            |s, p| {
                let current = filter_target(s, p)?.filters_enabled;
                let enabled = p.get("enabled").and_then(Value::as_bool).unwrap_or(!current);
                let label = if enabled { "Enable All Smart Filters" } else { "Disable All Smart Filters" };
                edit_filters(s, p, label, |sm| {
                    sm.filters_enabled = enabled;
                    Ok(())
                })
            }
        ),
        spec!("layer.smartFilter.addFilterMask", "Add Filter Mask", SF, r##"{"layer":id?}"##, can_add_filter_mask, filters::add_filter_mask),
        spec!(
            "layer.smartFilter.deleteFilterMask",
            "Delete Filter Mask",
            SF,
            r##"{"layer":id?,"ifPresent":bool=false (true: a smart object without a filter mask is left as it is, as a Photoshop action's step needs where Photoshop added the mask by default)} (a mask on a smart object with Lock All is refused)"##,
            can_delete_filter_mask,
            |s, p| {
                if p.get("ifPresent").and_then(Value::as_bool) == Some(true) {
                    let id = layer_param(s, p)?;
                    if smart(&s.active().ok_or(EngineError::NoDocument)?.doc, id)?.filter_mask.is_none() {
                        return Ok(Value::Null);
                    }
                    // `ifPresent` needs only a smart object to be enabled, so the lock is asked here.
                    filters_unlocked(s, id).map_err(other)?;
                }
                edit_filters(s, p, "Delete Filter Mask", |sm| {
                    sm.drop_filter_mask();
                    Ok(())
                })
            }
        ),
        spec!(
            "layer.smartFilter.disableFilterMask",
            "Disable Filter Mask",
            SF,
            r##"{"layer":id?,"enabled":bool? (default: toggle)}"##,
            menu_has_filter_mask,
            |s, p| {
                let current = filter_target(s, p)?.filter_mask.as_ref().is_some_and(|mask| mask.enabled);
                let enabled = p.get("enabled").and_then(Value::as_bool).unwrap_or(!current);
                let label = if enabled { "Enable Filter Mask" } else { "Disable Filter Mask" };
                edit_filters(s, p, label, |sm| {
                    if let Some(m) = &mut sm.filter_mask {
                        m.enabled = enabled;
                    }
                    Ok(())
                })
            }
        ),
        spec!(
            "layer.smartFilter.blendingOptions",
            "Blending Options…",
            SF,
            r##"{"layer":id?,"index":u32? (0 = bottom; default top),"blend":str?,"opacity":0..1?,"activeLayer":bool=false (true: a call that names no `layer` edits the active layer, whatever else is selected, as a Photoshop action's step that targets the active layer needs; action playback treats a stored step that sets neither `layer` nor `activeLayer` as true)}"##,
            menu_has_smart_filters,
            blending_options
        ),
        spec!(
            "layer.smartFilter.clearSmartFilters",
            "Clear Smart Filters",
            SF,
            r##"{"layer":id?} (on a smart object with Lock All nothing changes and the result says `changed: false`)"##,
            menu_has_smart_filters,
            |s, p| {
                let id = layer_param(s, p)?;
                if let Err(why) = filters_unlocked(s, id) {
                    return Ok(json!({"layer": id.0, "changed": false, "reason": why}));
                }
                edit_filters(s, p, "Delete All Smart Filters", |sm| {
                    sm.smart_filters.clear();
                    sm.drop_filter_mask();
                    Ok(())
                })
            }
        ),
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
            r##"{"layer":id?,"index":u32?,"params":{…} (merged),"replace":bool=false (params replace the stored ones instead; a Blur Gallery filter keeps its recorded pinSpace unless they set one; a stored record with none is canvas, so a replacing client sends pinSpace canvas to move a filter to canvas space, and one copying such a record adds it)}"##,
            has_editable_smart_filters,
            set_filter_params
        ),
        spec!("layer.smartFilter.delete", "Delete Smart Filter", &[], r##"{"layer":id?,"index":u32?}"##, has_smart_filters, delete_filter),
        spec!("layer.smartFilter.move", "Move Smart Filter", &[], r##"{"layer":id?,"index":u32?,"to":u32}"##, has_smart_filters, move_filter),
        spec!(
            "layer.smartFilter.transfer",
            "Move or Copy Smart Filters",
            &[],
            r##"{"from":id,"to":id,"filter":u32? (default: all, with the filter mask),"copy":bool=false} → {from,to,converted} — a pixel, type, shape or fill layer `to` is converted to a smart object first, in the same undo step; `to` in the result is that smart object. A type layer with a textReplacement variable is refused"##,
            has_doc,
            transfer_filters
        ),
    ]
}

mod stack_cache;
mod unpack;

#[cfg(test)]
mod convert_generative_shift_tests;
#[cfg(test)]
mod convert_opacity_tests;
#[cfg(test)]
mod convert_to_linked_copies_tests;
#[cfg(test)]
mod convert_to_linked_folder_tests;
#[cfg(test)]
mod default_filter_mask_tests;
#[cfg(test)]
mod document_wide_enabled_tests;
#[cfg(test)]
mod edit_history_name_tests;
#[cfg(test)]
mod export_contents_enabled_tests;
#[cfg(test)]
mod filter_drop_convert_tests;
#[cfg(test)]
mod filter_edit_lock_all_tests;
#[cfg(test)]
mod gradient_stroke_frame_tests;
#[cfg(test)]
mod history_names_tests;
#[cfg(test)]
mod indexed_bitmap_tests;
#[cfg(test)]
mod levels_auto_flag_render_tests;
#[cfg(test)]
mod lock_all_tests;
#[cfg(test)]
mod menu_enabled_selection_tests;
#[cfg(test)]
mod menu_lock_all_tests;
#[cfg(test)]
mod place_cmyk_lab_bounds_tests;
#[cfg(test)]
mod psd_embedded_kind_tests;
#[cfg(test)]
mod psd_library_link_tests;
#[cfg(test)]
mod reset_transform_enabled_tests;
#[cfg(test)]
mod several_layers_tests;
#[cfg(test)]
mod smart_filter_history_names_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod update_modified_size_tests;

#[cfg(test)]
#[path = "smart_cmds/add_filter_mask_tests.rs"]
mod add_filter_mask_tests;

#[cfg(test)]
mod convert_to_linked_history_tests;
#[cfg(test)]
mod convert_to_linked_refused_tests;
