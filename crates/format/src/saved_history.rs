//! The optional undo history of a bundle (#6053).
//!
//! The manifest's `history` member names the blob that lists the states, the hash it is stored
//! under in `blobs/`:
//!
//! ```text
//! {history_version, current_label, current, states: [{label, active, selected, visibility, manifest}]}
//! ```
//!
//! Each state's `manifest` names another blob: that state as a manifest of its own (see
//! [`crate::manifest`]), read and migrated like `manifest.json`. Its tiles and blobs are the
//! bundle's own content-addressed objects, so pixels a step left alone are stored once.
//!
//! The member is never required. A version that doesn't know it skips it and opens the document as
//! before, and what that version saves has no history: its manifest names none. A history that is
//! newer than this build, damaged or over the load budget is dropped while the document still
//! opens.

use std::collections::BTreeMap;
use std::sync::Arc;

use photocraft_doc::{DocId, Document, LayerId, SavedHistory, SavedState};
use serde::{Deserialize, Serialize};

use crate::convert::{self, Loader};
use crate::manifest::{Hash, Manifest};
use crate::store::{BlobHashCache, Collect, Object, TileHashCache, manifest_json, read_manifest_bytes};
use crate::{FormatError, LoadOptions, Result};

/// Version of the history's own layout (not of the documents in it, which follow
/// [`crate::FORMAT_VERSION`]). A newer one is ignored rather than refused.
pub const HISTORY_VERSION: u32 = 1;

/// The layers a state targets, and those whose visibility its step changed.
#[derive(Default, Serialize, Deserialize)]
struct TargetM {
    #[serde(default)]
    active: Option<u64>,
    #[serde(default)]
    selected: Vec<u64>,
    #[serde(default)]
    visibility: Vec<u64>,
}

impl TargetM {
    fn new(active: Option<LayerId>, selected: &[LayerId], visibility: &[LayerId]) -> Self {
        let ids = |v: &[LayerId]| v.iter().map(|l| l.0).collect();
        TargetM { active: active.map(|l| l.0), selected: ids(selected), visibility: ids(visibility) }
    }
}

#[derive(Serialize, Deserialize)]
struct StateM {
    label: String,
    #[serde(flatten)]
    target: TargetM,
    /// The blob that holds the state's own manifest.
    manifest: Hash,
}

#[derive(Serialize, Deserialize)]
struct HistoryM {
    history_version: u32,
    #[serde(default)]
    current_label: String,
    #[serde(default)]
    current: TargetM,
    /// Oldest first.
    states: Vec<StateM>,
}

/// What a history adds to a save: the blob the manifest's `history` member names, and the
/// objects only the history references (that blob included).
pub(crate) struct Prepared {
    pub hash: Hash,
    pub objects: BTreeMap<String, Object>,
}

/// The history of a save whose document stores `stored`. States are taken newest first while what
/// only they add fits in [`SavedHistory::max_bytes`] and in `load_room`, what the load budget
/// leaves beside the document's own objects, so a loader that reads the document can read them
/// too. `None` when no state fits. A state that can't be written ends the history there instead of
/// failing: the history must never cost the document its save. Every state is written with `id`,
/// the document's own.
pub(crate) fn prepare(
    h: &SavedHistory,
    id: DocId,
    generator: &str,
    stored: &BTreeMap<String, Object>,
    load_room: u64,
    (tile_hashes, blob_hashes): (&mut TileHashCache, &mut BlobHashCache),
) -> Option<Prepared> {
    let limits = LoadOptions::default();
    let room = h.max_bytes.min(load_room);
    let mut list = HistoryM {
        history_version: HISTORY_VERSION,
        current_label: h.current_label.clone(),
        current: TargetM::new(h.current_active, &h.current_selected, &h.current_visibility),
        states: Vec::new(),
    };
    // The list itself is loaded too: count it without its states, then each state, and the comma
    // before every one but the first.
    let mut spent = serde_json::to_vec(&list).ok()?.len() as u64;
    let mut objects = BTreeMap::<String, Object>::new();
    for s in h.states.iter().rev() {
        if s.doc.scratch_health().is_err() || convert::check_nesting(&s.doc.layers).is_err() {
            break;
        }
        let mut c = Collect::with_caches(&mut *tile_hashes, &mut *blob_hashes);
        let Ok(mut document) = convert::doc_m(&s.doc, &mut c) else { break };
        document.id = id.0;
        // Checks the nesting, the items and the numbers as for the document's own manifest.
        let Ok(manifest) = manifest_json(&Manifest::new(generator.to_owned(), document), false, None) else { break };
        if manifest.len() > limits.max_manifest_bytes {
            break;
        }
        let manifest = Arc::new(manifest);
        let state =
            StateM { label: s.label.clone(), target: TargetM::new(s.active, &s.selected, &s.visibility), manifest: convert::Sink::blob(&mut c, &manifest) };
        let Ok(entry) = serde_json::to_vec(&state) else { break };
        let Ok(own) = c.into_objects() else { break };
        let added: Vec<(String, Object)> = own.into_iter().filter(|(path, _)| !stored.contains_key(path) && !objects.contains_key(path)).collect();
        let listed = entry.len() as u64 + u64::from(!list.states.is_empty());
        let total = added.iter().map(|(_, o)| o.loaded_len()).fold(spent.saturating_add(listed), u64::saturating_add);
        if total > room {
            break;
        }
        spent = total;
        objects.extend(added);
        list.states.push(state);
    }
    if list.states.is_empty() {
        return None;
    }
    list.states.reverse();
    let json = serde_json::to_vec(&list).ok().filter(|json| json.len() <= limits.max_manifest_bytes)?;
    let hash = crate::store::hash_bytes(&json);
    objects.insert(craft_pcraft_format::blob_path(&hash)?, Object::Blob(Arc::new(json)));
    Some(Prepared { hash, objects })
}

/// The blob hash the manifest bytes `raw` name as the undo history, if they do. Anything else
/// under that member is no history: it must not keep the document from opening.
pub(crate) fn named_in(raw: &[u8]) -> Option<Hash> {
    #[derive(Deserialize)]
    struct Members {
        #[serde(default)]
        history: Option<serde_json::Value>,
    }
    match serde_json::from_slice::<Members>(raw).ok()?.history {
        Some(serde_json::Value::String(hash)) => Some(hash),
        _ => None,
    }
}

/// Reads the history stored as blob `hash` for the document `doc`, with `loader` (the one that
/// loaded `doc`, so the states share its decoded tiles and its byte budget). `Ok(None)` when it
/// isn't one this build reads or can't follow the document; `Err` when it is damaged. Either way
/// the caller opens `doc` without it.
pub(crate) fn load(hash: &str, doc: &Document, loader: &mut Loader<'_>, opts: &LoadOptions) -> Result<Option<SavedHistory>> {
    // Undo swaps documents within one tab, so the states must be the document's own, with the
    // file's ids: a remapped load can't relate them.
    if !loader.preserve_ids {
        return Ok(None);
    }
    let raw = loader.fetch.blob_bounded(hash, opts.max_manifest_bytes)?;
    let limits = crate::store::manifest_limits(opts.max_manifest_bytes);
    let v = craft_pcraft_format::parse_manifest(&raw, &limits)?;
    let version = v.get("history_version").and_then(serde_json::Value::as_u64).ok_or_else(|| FormatError::corrupt("history has no history_version"))?;
    if version == 0 || version > u64::from(HISTORY_VERSION) {
        return Ok(None);
    }
    let list: HistoryM = serde_json::from_value(v)?;
    let ids = |v: &[u64]| -> Vec<LayerId> { v.iter().map(|&i| LayerId(i)).collect() };
    let mut states = Vec::with_capacity(list.states.len());
    for s in list.states {
        let raw = loader.fetch.blob_bounded(&s.manifest, opts.max_manifest_bytes)?;
        let m = read_manifest_bytes(&raw, opts)?;
        crate::store::admit_canvas(m.document.size, opts)?;
        let state = loader.document(&m.document)?;
        if state.id != doc.id {
            return Ok(None);
        }
        states.push(SavedState {
            label: s.label,
            doc: Arc::new(state),
            active: s.target.active.map(LayerId),
            selected: ids(&s.target.selected),
            visibility: ids(&s.target.visibility),
        });
    }
    if states.is_empty() {
        return Ok(None);
    }
    Ok(Some(SavedHistory {
        states,
        current_label: list.current_label,
        current_active: list.current.active.map(LayerId),
        current_selected: ids(&list.current.selected),
        current_visibility: ids(&list.current.visibility),
        max_bytes: 0,
    }))
}

/// Whether the ZIP bundle `bytes` holds an undo history.
pub fn is_in(bytes: &[u8]) -> bool {
    crate::store::ZipSource::new(bytes)
        .and_then(|src| crate::store::ByteSource::get(&src, crate::store::MANIFEST, LoadOptions::default().max_manifest_bytes))
        .is_ok_and(|raw| named_in(&raw).is_some())
}
