//! File › Open as Smart Object… (#11678): a file opens as a new untitled document with the file's
//! size, resolution, colour mode, bit depth and profile, holding one embedded smart object layer.
//!
//! The layer is built as File › Place Embedded builds one (an embedded smart object at the file's own
//! size and position `0, 0`) and put into the document before it is admitted, so the opening
//! snapshot already shows it.

use super::open::decode_open_source;
use super::paths::{file_name, read_file, stem, untitled_name};
use super::{Affine, Arc, Document, EngineError, Layer, LayerContent, Result, Session, SmartObject, SmartSource, Value, flattened_checked, json, str_param};
use crate::layer_place::Place;

const CMD: &str = "file.openAsSmartObject";

/// The history step's name.
const LABEL: &str = "Open As Smart Object";

/// Opens the file as a document holding one embedded smart object. The read, decode and flatten
/// run on the job's worker (inline under `execute`); the document is built, given File › Open's
/// colour policy and admitted, or held for its profile prompt, when the job is applied. The reply
/// has the shape of File › Open's job: `{document, docId, name, layer, warnings, color}`, or
/// `{held, name, warnings, color, smartObject}` while the profile prompt waits.
pub(super) fn open_as_smart_object(s: &mut Session, p: &Value) -> Result<Value> {
    let path = str_param(p, "path", CMD)?.to_string();
    let name = file_name(&path);
    let opts = crate::jobs::import_options(s.prefs());
    // An interactive caller (the app) asks before opening a PSD that had damaged data, as File > Open does.
    let confirm_damage = p.get("confirmDamage").and_then(Value::as_bool).unwrap_or(false);
    crate::jobs::run_open(
        s,
        &format!("Opening {name}"),
        move |ctx| {
            ctx.progress(0.0, "Reading");
            let bytes = read_file(&path)?;
            ctx.check()?;
            ctx.progress(0.05, "Decoding");
            let decoded = decode_open_source(&name, &bytes, &opts)?;
            Ok((path, name, Arc::new(bytes), decoded))
        },
        move |ctx, (path, name, bytes, mut decoded)| {
            super::recover_decoded_native_caches(&mut decoded, ctx)?;
            if decoded.native_pcraft
                && let Some(layer) = super::native_cache::unrestored_embedded_layer(&decoded.imported.document)
            {
                return Err(EngineError::Other(format!("couldn't rebuild the cache for \"{layer}\"")));
            }
            ctx.check()?;
            ctx.progress(0.9, "Flattening");
            let photocraft_io::DecodedOpen { imported: r, damaged, native_pcraft } = decoded;
            // The file as one image: the smart object's rendered contents.
            let pixels = crate::jobs::scratch_checked(Some(&r.document), || flattened_checked(&r.document, r.document.pixel_format(), CMD))?;
            let raw = !native_pcraft && r.warnings.iter().any(|w| w.contains(photocraft_io::raw::DEVELOPED_NOTE));
            let raw_render_recipe = if raw {
                photocraft_io::raw::developed_demosaic(&r.warnings).map(|method| photocraft_doc::RawRenderRecipe {
                    version: 1,
                    demosaic: method.id().into(),
                    source_hash: *blake3::hash(&bytes).as_bytes(),
                })
            } else {
                None
            };
            ctx.check()?;
            // The original file name retains its extension for Edit Contents.
            let source = SmartSource::Embedded { file_name: name.clone(), bytes };
            let mut smart = SmartObject::new(source, Affine::IDENTITY, Some(pixels));
            smart.raw_render_recipe = raw_render_recipe;
            Ok((path, name, r, smart, Flags { damaged: confirm_damage && damaged, raw }))
        },
        |s, (path, name, r, smart, flags)| apply(s, &path, &name, r, smart, flags),
    )
}

/// What the worker found about the file that decides how the document is completed.
struct Flags {
    /// The file had damaged data and the caller asked to confirm it.
    damaged: bool,
    /// A camera raw, developed by the raw decoder: it gets the raw defaults and no profile prompt.
    raw: bool,
}

fn apply(s: &mut Session, path: &str, file: &str, r: photocraft_io::ImportResult, smart: SmartObject, Flags { damaged, raw }: Flags) -> Result<Value> {
    let warnings = r.warnings;
    let mut src = r.document;
    super::tag_exr_colorspace(s, file, &mut src);
    if raw {
        super::raw_defaults(s, &warnings, &mut src);
    }
    let layer_name = stem(path);
    // "<name>-1", the next free number while a document with that name is open.
    let name = untitled_name(&layer_name, |n| s.documents().iter().any(|d| d.doc.name == n) || s.held_open_named(n));

    let mut doc = Document::new(name.clone(), src.size, src.mode, src.depth);
    doc.resolution_dpi = src.resolution_dpi;
    doc.icc_profile = src.icc_profile.clone();
    doc.color_table = src.color_table.clone();
    doc.duotone = src.duotone.clone();

    let layer = Layer::new(layer_name, LayerContent::Smart(smart));
    let layer_id = layer.id;
    crate::layer_place::insert_new(&mut doc, None, layer, Place::AutoEditable);

    // File › Open's completion: a raw has no embedded profile to ask about; otherwise the profile
    // prompt holds the document, and without a question the Color Settings policy is applied.
    let question = s.color.open_question(&doc).filter(|_| !raw);
    if damaged || question.is_some() {
        let held = s.hold_open(doc, false);
        return Ok(json!({"held": held, "name": name, "warnings": warnings, "color": question, "damaged": damaged, "smartObject": true}));
    }
    let color = s.color.open_policy(&mut doc, s.prefs().file_handling.ignore_exif_profile_tag);
    let index = admit_as_smart_object(s, doc);
    let id = s.documents().get(index).map(|st| st.doc.id.0);
    // Admission numbers the document again, so the reply reads the name it was admitted under.
    let name = s.documents().get(index).map_or(name, |st| st.doc.name.clone());
    Ok(json!({"document": index, "docId": id, "name": name, "layer": layer_id.0, "warnings": warnings, "color": color, "smartObject": true}))
}

/// Admits a document built by Open as Smart Object (one smart object layer) as an untitled
/// document: the opening snapshot already shows the placed layer, is named after it, and the
/// history is the single state "Open As Smart Object", as File › Open's is one state.
pub fn admit_as_smart_object(s: &mut Session, mut doc: Document) -> usize {
    let layer_name = doc.layers.first().map(|l| l.name.clone());
    // The number was free when the file was read, but documents held for their prompts did not count
    // then, and one of them may have been cancelled since: take the first free one now, as each
    // document is admitted.
    if let Some(base) = &layer_name {
        doc.name = untitled_name(base, |n| s.documents().iter().any(|d| d.doc.name == n));
    }
    // Untitled: no path, so Save asks where to save.
    let index = s.add_document(doc, None);
    if let Some(st) = s.active_mut() {
        if let (Some(first), Some(name)) = (st.snapshots_mut().iter_mut().find(|snap| snap.id == 0), layer_name) {
            first.name = name;
        }
        st.history.set_current_label(LABEL);
    }
    index
}
