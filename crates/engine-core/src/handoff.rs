//! Bounded native session checkpoint and chronological replay for migration.
//!
//! This codec never installs ownership, touches recovery keys, reads a stored
//! path or treats replay as authority to edit. The desktop coordinator owns the
//! freeze/lease/activation transaction. Unsupported state is an explicit refusal.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};

use base64::Engine as _;
use photocraft_doc::{DocId, Document, LayerContent, Size};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::actions_cmds::ActionsExt;
use crate::color_cmds::ColorExt;
use crate::presets::PresetsExt;
use crate::{EngineError, Result, Session};

pub mod editing_session;
mod tiles;
mod tools;
mod trace;
pub(crate) use trace::AutomaticRecording;
pub use trace::{Recording, ReplayReport, ReplayStatus, Transfer};

const VERSION: u32 = 2;
pub const MAX_CHECKPOINT_BYTES: usize = 64 * 1024 * 1024;
const MAX_NATIVE_BYTES: usize = 32 * 1024 * 1024;
const MAX_DECODED_BYTES: u64 = 256 * 1024 * 1024;
const MAX_DOCUMENTS: usize = 32;
const MAX_SNAPSHOTS: usize = 512;
const MAX_ID: u64 = 10_000_000;

fn bad(message: impl std::fmt::Display) -> EngineError {
    EngineError::Other(format!("session handoff: {message}"))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct NativeDocument {
    bytes: Arc<str>,
    hash: String,
    semantic: String,
    replay_semantic: String,
    tile_aliases: Vec<u64>,
}

#[derive(Clone, Debug)]
struct NativeEncoding {
    bytes: Arc<str>,
    hash: String,
    semantic: String,
    replay_semantic: String,
}

/// Retain checked codec output only for unchanged, live document allocations.
/// A weak reference does not pin history. Copy-on-write changes either allocate
/// a new document or detach the weak reference, so neither can hit the old entry.
#[derive(Clone, Debug, Default)]
struct ObservationCache {
    encodings: HashMap<usize, (Weak<Document>, NativeEncoding)>,
    bytes: usize,
}

impl ObservationCache {
    fn prune(&mut self) {
        self.encodings.retain(|_, (owner, encoding)| {
            let live = owner.strong_count() != 0;
            if !live {
                self.bytes -= encoding.bytes.len();
            }
            live
        });
    }

    fn encoding(&mut self, doc: &Arc<Document>) -> Result<NativeEncoding> {
        let address = Arc::as_ptr(doc) as usize;
        if let Some((owner, encoding)) = self.encodings.get(&address)
            && owner.upgrade().is_some_and(|live| Arc::ptr_eq(&live, doc))
        {
            return Ok(encoding.clone());
        }
        let encoding = NativeEncoding::capture(doc)?;
        // These are optional acceleration bytes, within the same cap as a
        // checkpoint. Large or evicted documents still use the same codec.
        if self.encodings.len() < MAX_SNAPSHOTS && encoding.bytes.len() <= MAX_CHECKPOINT_BYTES - self.bytes {
            self.bytes += encoding.bytes.len();
            self.encodings.insert(address, (Arc::downgrade(doc), encoding.clone()));
        }
        Ok(encoding)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Checkpoint {
    version: u32,
    documents: Vec<NativeDocument>,
    states: Vec<crate::doc_state::handoff::DocStateHandoff>,
    active: Option<usize>,
    opening_order: Vec<DocId>,
    tools: tools::ToolsHandoff,
    preferences: crate::prefs::Preferences,
    color: crate::color_cmds::handoff::ColorStateDto,
    presets: crate::presets::handoff::PresetStateDto,
    journal: Vec<(String, Value)>,
    typed_layer: Option<(DocId, photocraft_doc::LayerId)>,
    type_defaults: Option<(photocraft_doc::text::CharStyle, photocraft_doc::text::ParagraphStyle)>,
    quick_mask: crate::state::QuickMaskOptions,
    edit: crate::state::EditState,
    analysis: crate::state::AnalysisState,
    file_menu: crate::state::FileMenuState,
    action_recording: crate::actions_record::ActionRecording,
    patterns: u64,
    pattern_pixels_revision: u64,
    samplers_removed: usize,
}

fn load_options() -> photocraft_format::LoadOptions {
    photocraft_format::LoadOptions {
        preserve_ids: true,
        max_manifest_bytes: 8 * 1024 * 1024,
        max_blob_bytes: MAX_NATIVE_BYTES,
        max_total_bytes: MAX_DECODED_BYTES,
        max_canvas_side: 4096,
        max_canvas_pixels: 4096 * 4096,
    }
}

fn decode_native_document(entry: &NativeDocument, bytes: &[u8], decoded: &mut u64, tiles: &mut tiles::ImportTiles) -> Result<Arc<Document>> {
    if bytes.len() > MAX_NATIVE_BYTES || blake3::hash(bytes).to_hex().as_str() != entry.hash {
        return Err(bad("corrupt/oversize native snapshot"));
    }
    let (semantic, replay_semantic) = document_digests(photocraft_format::read_manifest(bytes).map_err(bad)?)?;
    if semantic != entry.semantic || replay_semantic != entry.replay_semantic {
        return Err(bad("snapshot semantic identity mismatch"));
    }
    let (mut doc, count) = photocraft_format::load_from_bytes_measured(bytes, &load_options()).map_err(bad)?;
    *decoded = decoded.checked_add(count).ok_or_else(|| bad("decoded size overflow"))?;
    tiles.restore(&mut doc, &entry.tile_aliases)?;
    if decoded.checked_add(tiles.copied_bytes()).is_none_or(|total| total > MAX_DECODED_BYTES) {
        return Err(bad("decoded snapshot and tile unsharing budget exceeded"));
    }
    Ok(Arc::new(doc))
}

fn document_digests(mut manifest: photocraft_format::Manifest) -> Result<(String, String)> {
    use photocraft_format::manifest::{ContentM, LayerM};

    fn omit_default_tiles(layers: &mut [LayerM], default_hashes: &mut HashMap<String, String>) -> Result<bool> {
        let mut changed = false;
        for layer in layers {
            match &mut layer.content {
                ContentM::Group { children, .. } => changed |= omit_default_tiles(children, default_hashes)?,
                ContentM::Raster { surface } if !surface.tiles.is_empty() => {
                    let encoded = surface.default.as_bytes();
                    if encoded.len() != 2 * surface.format.bytes_per_pixel() {
                        return Err(bad("invalid raster default pixel"));
                    }
                    if !default_hashes.contains_key(&surface.default) {
                        let (pairs, _) = encoded.as_chunks::<2>();
                        let pixel: Vec<u8> =
                            pairs.iter().map(|pair| u8::from_str_radix(std::str::from_utf8(pair).map_err(bad)?, 16).map_err(bad)).collect::<Result<_>>()?;
                        let side = photocraft_geom::TILE_SIZE as usize;
                        let stripe = pixel.repeat(side);
                        let mut hash = blake3::Hasher::new();
                        for _ in 0..side {
                            hash.update(&stripe);
                        }
                        default_hashes.insert(surface.default.clone(), hash.finalize().to_hex().to_string());
                    }
                    let default_hash = &default_hashes[&surface.default];
                    let previous = surface.tiles.len();
                    surface.tiles.retain(|tile| &tile.hash != default_hash);
                    changed |= previous != surface.tiles.len();
                }
                _ => {}
            }
        }
        Ok(changed)
    }

    let hash = |doc: &photocraft_format::manifest::DocM| -> Result<String> { Ok(blake3::hash(&serde_json::to_vec(doc).map_err(bad)?).to_hex().to_string()) };
    let exact = hash(&manifest.document)?;
    // Live preview may leave an allocated tile full of the default pixel. Its presence does
    // not affect any pixel in replay. Keep the complete tile table and aliases for restoration.
    let replay = if omit_default_tiles(&mut manifest.document.layers, &mut HashMap::new())? { hash(&manifest.document)? } else { exact.clone() };
    Ok((exact, replay))
}

impl NativeEncoding {
    fn capture(doc: &Document) -> Result<Self> {
        let bytes = photocraft_format::save_to_bytes(doc, &Default::default()).map_err(bad)?;
        if bytes.len() > MAX_NATIVE_BYTES {
            return Err(bad("native snapshot exceeds size bound"));
        }
        let restored = photocraft_format::load_from_bytes_with(&bytes, &load_options()).map_err(bad)?;
        if doc != &restored {
            return Err(bad("native codec does not preserve this snapshot exactly; retaining original"));
        }
        // Native tile/blob refs hash uncompressed data. Ignore the file envelope's
        // generator/compression when comparing logical documents across builds.
        let (semantic, replay_semantic) = document_digests(photocraft_format::read_manifest(&bytes).map_err(bad)?)?;
        Ok(Self {
            hash: blake3::hash(&bytes).to_hex().to_string(),
            bytes: base64::engine::general_purpose::STANDARD.encode(bytes).into(),
            semantic,
            replay_semantic,
        })
    }
}

fn encode_document(
    doc: &Arc<Document>,
    table: &mut Vec<NativeDocument>,
    identities: &mut Vec<Arc<Document>>,
    tiles: &mut tiles::ExportTiles,
    cache: Option<&mut ObservationCache>,
) -> Result<u64> {
    if let Some(index) = identities.iter().position(|prior| Arc::ptr_eq(prior, doc)) {
        return Ok(index as u64);
    }
    if table.len() >= MAX_SNAPSHOTS {
        return Err(bad("too many distinct native snapshots"));
    }
    // Recheck current scratch readability, resource budgets and alias structure
    // across the entire snapshot, including every retained history document.
    let tile_aliases = tiles.capture(doc)?;
    let NativeEncoding { bytes, hash, semantic, replay_semantic } = match cache {
        Some(cache) => cache.encoding(doc)?,
        None => NativeEncoding::capture(doc)?,
    };
    let key = table.len() as u64;
    identities.push(doc.clone());
    table.push(NativeDocument { bytes, hash, semantic, replay_semantic, tile_aliases });
    Ok(key)
}

fn supported_layers(layers: &[photocraft_doc::Layer], depth: usize) -> bool {
    depth <= 32
        && layers.iter().all(|layer| {
            layer.video.is_none()
                && matches!(layer.content, LayerContent::Raster(_) | LayerContent::Group(_))
                && layer.children().is_none_or(|children| supported_layers(children, depth + 1))
        })
}

fn actions_are_empty(state: &crate::actions_cmds::ActionState) -> bool {
    // Attaching even a fresh preset store bumps the list revision. The counter
    // belongs to the local store; an empty list with it still has no library to transfer.
    state.list.actions().is_empty()
        && state.list.sets().is_empty()
        && state.list.library_undo().is_none()
        && state.called.is_none()
        && state.library_undo.is_none()
        && !state.replaced_before_attachment
}

impl Session {
    fn document_checkpoint_quiescent(&self) -> Result<()> {
        if !self.handoff_jobs_quiescent()
            || self.link_scan.is_some()
            || !self.held_opens.is_empty()
            || !self.pending_preflights.is_empty()
            || self.live_commit.is_some()
            || self.action_history.is_some()
            || self.paused_action_history.iter().any(|lease| lease.strong_count() != 0)
            || self.batch_open.is_some()
            || self.batch_raw_open.is_some()
            || self.batch_open_notices.is_some()
            || self.coalesce_request.is_some()
            || self.color_restrict.is_some()
            || self.filter_mask_layer.is_some()
            || self.sampler_map.is_some()
            || self.symmetry_map.is_some()
        {
            return Err(bad("operation/continuation/worker is not quiescent"));
        }
        Ok(())
    }

    fn checkpoint_actions_idle(&self) -> bool {
        self.recording.playing == 0
            && self.recording.playback_stack.is_empty()
            && self.recording.batch_depth == 0
            && self.recording.script_depth == 0
            && !self.file_menu.firing
    }

    fn handoff_ready(&self) -> Result<()> {
        if self.docs.is_empty() || self.docs.len() > MAX_DOCUMENTS {
            return Err(bad("unsupported open document count"));
        }
        self.document_checkpoint_quiescent()?;
        if self.clipboard.is_some()
            || self.style_clipboard.is_some()
            || self.path_fill_clipboard.is_some()
            || self.path_stroke_clipboard.is_some()
            || !self.smart_links.is_empty()
            || !self.link_stamps.is_empty()
            || !self.link_missing.is_empty()
            || !self.patterns.stored.is_empty()
        {
            return Err(bad("clipboard, external link or lazy asset unsupported in this checkpoint version"));
        }
        if self.recording.target.is_some() || !self.checkpoint_actions_idle() {
            return Err(bad("action/script/event is active"));
        }
        if self.prefs().script_events.enabled || !self.file_menu.image_assets.is_empty() {
            return Err(bad("active document automation is unsupported in an isolated handoff"));
        }
        if !actions_are_empty(self.actions()) {
            return Err(bad("nondefault Actions library is not supported by this checkpoint version"));
        }
        if self.slot::<Option<crate::print_cmds::Spooler>>()?.is_some() || self.slot::<Option<crate::print_cmds::PrinterSource>>()?.is_some() {
            return Err(bad("printing is not quiescent"));
        }
        if !self.slots.handoff_known_slots() {
            return Err(bad("unrecognized session slot"));
        }
        for state in &self.docs {
            if state.doc.timeline.is_some() || !supported_layers(&state.doc.layers, 0) {
                return Err(bad("first handoff version supports raster/group documents without external media only"));
            }
        }
        Ok(())
    }

    pub(crate) fn handoff_checkpoint(&self) -> Result<Checkpoint> {
        self.capture_handoff(None)
    }

    fn cached_handoff_observation(&self, cache: &mut ObservationCache) -> Result<String> {
        cache.prune();
        self.capture_handoff(Some(cache))?.into_observation_digest()
    }

    fn capture_handoff(&self, mut cache: Option<&mut ObservationCache>) -> Result<Checkpoint> {
        self.handoff_ready()?;
        let mut table = Vec::new();
        let mut identities = Vec::new();
        let mut tiles = tiles::ExportTiles::new();
        let mut states = Vec::new();
        for state in &self.docs {
            states.push(crate::doc_state::handoff::export(state, |doc| encode_document(doc, &mut table, &mut identities, &mut tiles, cache.as_deref_mut()))?);
        }
        // Global patterns use the existing lossless native codec too. Identity0
        // is a private data container, never an admitted/open document.
        let mut pattern_doc = Document::new("Session patterns", Size { width: 1, height: 1 }, photocraft_doc::ColorMode::Rgb, photocraft_doc::SampleType::U8);
        pattern_doc.id = DocId(0);
        pattern_doc.patterns = self.patterns.items.clone();
        let patterns = encode_document(&Arc::new(pattern_doc), &mut table, &mut identities, &mut tiles, None)?;
        let mut preferences = self.prefs.get().clone();
        // Receiver authority is recreated locally, never imported from A.
        preferences.integrations = Default::default();
        let encoded = serde_json::to_value(&preferences).map_err(bad)?;
        let roundtrip: crate::prefs::Preferences = serde_json::from_value(encoded).map_err(bad)?;
        if preferences != roundtrip {
            return Err(bad("preferences contain unsupported nonpersistent session fields"));
        }
        let checkpoint = Checkpoint {
            version: VERSION,
            documents: table,
            states,
            active: self.active,
            opening_order: self.open_document_order.clone(),
            tools: tools::export(&self.tools)?,
            preferences,
            color: crate::color_cmds::handoff::export(self.color())?,
            presets: crate::presets::handoff::export(self.presets())?,
            journal: self.journal.clone(),
            typed_layer: self.typed_layer,
            type_defaults: self.type_defaults.clone(),
            quick_mask: self.quick_mask_options,
            edit: self.edit_state.clone(),
            analysis: self.analysis.clone(),
            file_menu: self.file_menu.clone(),
            action_recording: self.recording.clone(),
            patterns,
            pattern_pixels_revision: self.patterns.pixels_rev,
            samplers_removed: self.samplers_removed,
        };
        checkpoint.encode()?;
        Ok(checkpoint)
    }

    /// Export a complete supported native session. No queued autosave is reused.
    pub fn export_handoff(&self) -> Result<Vec<u8>> {
        self.handoff_checkpoint()?.encode()
    }

    /// Restore into a NEW isolated session; this grants no writer authority.
    pub fn import_handoff(bytes: &[u8]) -> Result<Self> {
        Checkpoint::decode(bytes)?.restore()
    }

    /// Install only into an empty/quiescent receiver, retaining B's approved
    /// runtime capabilities/resources. Existing B documents are never discarded.
    pub fn install_handoff(&mut self, bytes: &[u8]) -> Result<()> {
        self.install_prepared_handoff(Self::import_handoff(bytes)?)
    }

    /// Check receiver-side state before a desktop coordinator issues READY.
    pub fn validate_handoff_receiver(&self) -> Result<()> {
        if !self.docs.is_empty() || !self.handoff_jobs_quiescent() || !self.slots.handoff_known_slots() {
            return Err(bad("receiver is not empty and quiescent or has unknown slots"));
        }
        if !actions_are_empty(self.actions()) {
            return Err(bad("receiver has a nonempty Actions library or active action state"));
        }
        Ok(())
    }

    /// Install already prepared isolated data, including its verified recording
    /// when present. This still confers no writer authority; the app fences and
    /// owns the receiver's lease before calling it.
    pub fn install_prepared_handoff(&mut self, mut prepared: Self) -> Result<()> {
        self.validate_handoff_receiver()?;
        prepared.handoff_ready()?;
        prepared.authorize = self.authorize;
        prepared.automation_gate = self.automation_gate;
        #[cfg(windows)]
        {
            prepared.shared_update_files = self.shared_update_files;
        }
        prepared.prefs.edit(|prefs| prefs.integrations = self.prefs.get().integrations.clone());
        let prepared_store = prepared.slot_mut::<Option<crate::preset_store::PresetStore>>()?;
        *prepared_store = self.slot_mut::<Option<crate::preset_store::PresetStore>>()?.take();
        prepared.scratch_runtime = self.scratch_runtime.take();
        prepared.scratch_applied = self.scratch_applied.take();
        prepared.scratch_epoch = self.scratch_epoch;
        // Retain the receiver's empty list revision with its store. Replacing it
        // with the restored default could alias the store's last written revision.
        prepared.actions_mut().list = self.actions().list.clone();
        *self = prepared;
        photocraft_compose::psblend::set_text_gamma(self.color().settings.text_gamma());
        photocraft_compose::multichannel::set_spot_dot_gain(self.color().settings.spot_dot_gain);
        Ok(())
    }
}

impl Checkpoint {
    pub(crate) fn encode(&self) -> Result<Vec<u8>> {
        let bytes = serde_json::to_vec(self).map_err(bad)?;
        if bytes.len() > MAX_CHECKPOINT_BYTES {
            return Err(bad("checkpoint exceeds byte bound"));
        }
        Ok(bytes)
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_CHECKPOINT_BYTES {
            return Err(bad("checkpoint exceeds byte bound"));
        }
        let value: Value = serde_json::from_slice(bytes).map_err(bad)?;
        let checkpoint: Self = serde_json::from_value(value.clone()).map_err(bad)?;
        // Compare the on-wire serde representation on both sides. to_value(f32)
        // widens to f64, whereas the JSON writer emits the shortest f32 decimal;
        // mixing those paths falsely rejects ordinary fractional brush settings.
        let encoded: Value = serde_json::from_slice(&serde_json::to_vec(&checkpoint).map_err(bad)?).map_err(bad)?;
        if encoded != value {
            return Err(bad("checkpoint schema would discard or default fields"));
        }
        checkpoint.validate_shape()?;
        Ok(checkpoint)
    }

    fn validate_shape(&self) -> Result<()> {
        if self.version != VERSION
            || self.states.is_empty()
            || self.states.len() > MAX_DOCUMENTS
            || self.documents.is_empty()
            || self.documents.len() > MAX_SNAPSHOTS
            || self.active.is_some_and(|index| index >= self.states.len())
        {
            return Err(bad("unsupported or malformed checkpoint"));
        }
        Ok(())
    }

    pub(crate) fn restore(&self) -> Result<Session> {
        let mut docs = Vec::new();
        let mut decoded = 0u64;
        let mut tiles = tiles::ImportTiles::new();
        for entry in &self.documents {
            let bytes = base64::engine::general_purpose::STANDARD.decode(entry.bytes.as_bytes()).map_err(bad)?;
            docs.push(decode_native_document(entry, &bytes, &mut decoded, &mut tiles)?);
        }
        let mut session = Session::default();
        for dto in &self.states {
            if dto.max_layer_id() > MAX_ID {
                return Err(bad("implausible metadata ID"));
            }
            photocraft_doc::ensure_ids_above(dto.max_layer_id());
            let state = crate::doc_state::handoff::import(dto.clone(), &docs)?;
            session.pcraft_caches.insert(state.doc.id, Default::default());
            session.docs.push(craft_tracked::Tracked::new(state));
        }
        let ids: HashSet<_> = session.docs.iter().map(|state| state.doc.id).collect();
        if ids.len() != session.docs.len() || self.opening_order.len() != ids.len() || self.opening_order.iter().copied().collect::<HashSet<_>>() != ids {
            return Err(bad("document identity/open order mismatch"));
        }
        if self.color.document_ids().any(|id| !ids.contains(&id)) {
            return Err(bad("color state references a missing document"));
        }
        session.active = self.active;
        session.open_document_order = self.opening_order.clone();
        session.tools = tools::import(self.tools.clone())?;
        session.prefs.edit(|prefs| *prefs = self.preferences.clone());
        *session.color_mut() = crate::color_cmds::handoff::import(self.color.clone())?;
        *session.presets_mut() = crate::presets::handoff::import(self.presets.clone())?.into();
        session.journal = self.journal.clone();
        session.typed_layer = self.typed_layer;
        session.type_defaults = self.type_defaults.clone();
        session.quick_mask_options = self.quick_mask;
        session.edit_state = self.edit.clone();
        session.analysis = self.analysis.clone();
        session.file_menu = self.file_menu.clone();
        session.recording = self.action_recording.clone();
        let pattern_doc = docs.get(usize::try_from(self.patterns).map_err(bad)?).ok_or_else(|| bad("missing patterns snapshot"))?;
        session.patterns.items = pattern_doc.patterns.clone();
        session.patterns.pixels_rev = self.pattern_pixels_revision;
        session.samplers_removed = self.samplers_removed;
        session.note_active_change();
        session.handoff_ready()?;
        // Successful replay is separate from successful restoration. Re-export
        // actual B state and compare every declared logical field, including
        // both history sides, journal and explicit counters, before returning it.
        if session.handoff_checkpoint()?.restoration_digest()? != self.restoration_digest()? {
            return Err(bad("restored native session differs from the declared continuation"));
        }
        Ok(session)
    }

    /// Generic semantic projection: document digests hash uncompressed native
    /// data, while damage/revision caches and the old journal are not tool output.
    pub(crate) fn observation(&self) -> Result<Value> {
        self.projection(true)
    }

    fn projection(&self, replay: bool) -> Result<Value> {
        Self::project(serde_json::to_value(self).map_err(bad)?, &self.documents, replay)
    }

    fn project(mut value: Value, documents: &[NativeDocument], replay: bool) -> Result<Value> {
        let object = value.as_object_mut().ok_or_else(|| bad("invalid observation"))?;
        // Restore preserves native Arc alias identities. Observations compare
        // the referenced semantic values, not an implementation's sharing graph.
        object.remove("documents");
        let resolve = |key: &mut Value| -> Result<()> {
            let index = key.as_u64().and_then(|index| usize::try_from(index).ok()).ok_or_else(|| bad("invalid observed document key"))?;
            let document = documents.get(index).ok_or_else(|| bad("missing observed document"))?;
            let digest = if replay { &document.replay_semantic } else { &document.semantic };
            *key = Value::String(digest.clone());
            Ok(())
        };
        fn document_refs(value: &mut Value, resolve: &impl Fn(&mut Value) -> Result<()>) -> Result<()> {
            match value {
                Value::Array(values) => {
                    for value in values {
                        document_refs(value, resolve)?;
                    }
                }
                Value::Object(fields) => {
                    for (key, value) in fields {
                        if key == "document" {
                            resolve(value)?;
                        } else {
                            if key == "last_record"
                                && let Some(before) = value.as_object_mut().and_then(|fields| fields.get_mut("before"))
                            {
                                resolve(before)?;
                            }
                            document_refs(value, resolve)?;
                        }
                    }
                }
                _ => {}
            }
            Ok(())
        }
        if let Some(states) = object.get_mut("states") {
            document_refs(states, &resolve)?;
            if !replay && let Some(states) = states.as_array_mut() {
                for state in states.iter_mut().filter_map(Value::as_object_mut) {
                    // Input versions are validated before restoration. Compare the decoded
                    // fields so a legacy document can be re-exported with the current codec.
                    state.remove("version");
                }
            }
        }
        if let Some(patterns) = object.get_mut("patterns") {
            resolve(patterns)?;
        }
        if replay {
            object.remove("journal");
            object.remove("typed_layer");
        }
        // Keep retained observations bounded for long traces. Compare the
        // complete projected values by digest, never substitute A's outputs.
        for key in ["tools", "preferences", "presets", "color"] {
            if let Some(value) = object.get_mut(key) {
                if replay
                    && key == "preferences"
                    && let Some(preferences) = value.as_object_mut()
                {
                    // The desktop saves this startup copy of the live brush on a later frame.
                    // Commands use the live brush above. Full restoration retains both values.
                    preferences.remove("lastBrush");
                }
                if replay
                    && key == "tools"
                    && let Some(tools) = value.as_object_mut()
                {
                    for counter in ["presets_rev", "brush_rev", "brush_saved_rev"] {
                        tools.remove(counter);
                    }
                }
                let digest = blake3::hash(&serde_json::to_vec(value).map_err(bad)?).to_hex().to_string();
                *value = Value::String(digest);
            }
        }
        if replay && let Some(states) = object.get_mut("states").and_then(Value::as_array_mut) {
            for state in states {
                if let Some(state) = state.as_object_mut() {
                    for key in ["last_damage", "damage_span", "damage_log", "pixel_revision", "view_revision"] {
                        state.remove(key);
                    }
                }
            }
        }
        Ok(value)
    }

    pub(crate) fn observation_digest(&self) -> Result<String> {
        Ok(blake3::hash(&serde_json::to_vec(&self.observation()?).map_err(bad)?).to_hex().to_string())
    }

    fn into_observation_digest(mut self) -> Result<String> {
        // The observation uses semantic references, so skip copying compressed
        // packages into JSON only to discard them immediately.
        let documents = std::mem::take(&mut self.documents);
        let projected = Self::project(serde_json::to_value(self).map_err(bad)?, &documents, true)?;
        Ok(blake3::hash(&serde_json::to_vec(&projected).map_err(bad)?).to_hex().to_string())
    }

    fn restoration_digest(&self) -> Result<String> {
        Ok(blake3::hash(&serde_json::to_vec(&self.projection(false)?).map_err(bad)?).to_hex().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_observations_keep_complete_checkpoint_and_branch_identity() {
        use photocraft_doc::{Color, ColorMode, SampleType};
        use serde_json::json;

        let mut source = crate::session();
        source.add_document(Document::with_background("cached history", Size::new(8, 8), ColorMode::Rgb, SampleType::U8, Color::WHITE), None);
        source.execute("layer.new.layer", json!({})).unwrap();
        let mut cache = ObservationCache::default();
        let mut observations = Vec::new();
        for (command, params) in [
            ("layer.setProps", json!({"name":"first retained change","opacity":0.4})),
            ("layer.setProps", json!({"name":"second retained change","opacity":0.7})),
            ("edit.undo", json!({})),
            ("edit.redo", json!({})),
            ("edit.undo", json!({})),
            ("layer.setProps", json!({"name":"new branch","opacity":0.2})),
        ] {
            source.execute(command, params).unwrap();
            cache.prune();
            let complete = source.handoff_checkpoint().unwrap();
            let cached = source.capture_handoff(Some(&mut cache)).unwrap();
            assert_eq!(cached.encode().unwrap(), complete.encode().unwrap());
            let observed = source.cached_handoff_observation(&mut cache).unwrap();
            assert_eq!(observed, complete.observation_digest().unwrap());
            observations.push(observed);
        }
        assert_ne!(observations[1], observations[2]);
        assert_ne!(observations[3], observations[5]);
        assert!(!source.active().unwrap().history.can_redo());
    }

    #[test]
    fn observation_cache_neither_pins_documents_nor_reuses_a_changed_document() {
        use photocraft_doc::{ColorMode, SampleType};

        let mut doc = Arc::new(Document::new("original", Size::new(8, 8), ColorMode::Rgb, SampleType::U8));
        let mut cache = ObservationCache::default();
        let before = cache.encoding(&doc).unwrap();
        assert_eq!(Arc::strong_count(&doc), 1);
        assert!(Arc::ptr_eq(&before.bytes, &cache.encoding(&doc).unwrap().bytes));
        Arc::make_mut(&mut doc).name = "changed".into();
        cache.prune();
        assert_eq!(cache.bytes, 0);
        let after = cache.encoding(&doc).unwrap();
        assert_ne!(before.semantic, after.semantic);
        drop(doc);
        cache.prune();
        assert!(cache.encodings.is_empty());
        assert_eq!(cache.bytes, 0);
    }

    #[test]
    fn attached_empty_actions_store_allows_handoff_without_resetting_local_revision() {
        use crate::preset_store::{MemBackend, PresetStoreExt, open};
        use photocraft_doc::{Color, ColorMode, SampleType};

        let mut source = crate::session();
        let mut receiver = crate::session();
        for session in [&mut source, &mut receiver] {
            assert!(session.attach_preset_store(open(Box::new(MemBackend::default()))).is_empty());
            assert_ne!(session.actions().list.revision(), 0);
        }
        source.add_document(Document::with_background("empty Actions fixture", Size::new(8, 8), ColorMode::Rgb, SampleType::U8, Color::WHITE), None);
        let bytes = source.export_handoff().unwrap();
        let receiver_revision = receiver.actions().list.revision();
        receiver.validate_handoff_receiver().unwrap();
        receiver.install_handoff(&bytes).unwrap();
        assert_eq!(receiver.actions().list.revision(), receiver_revision);
        assert_eq!(receiver.active().unwrap().doc, source.active().unwrap().doc);

        source.actions_mut().list.new_set("Empty custom set").unwrap();
        assert!(source.export_handoff().is_err());
        let mut occupied_receiver = crate::session();
        occupied_receiver.actions_mut().list.new_set("Private receiver set").unwrap();
        assert!(occupied_receiver.validate_handoff_receiver().is_err());
        assert!(occupied_receiver.install_handoff(&bytes).is_err());
        assert_eq!(occupied_receiver.actions().list.sets(), ["Private receiver set"]);
    }

    #[test]
    #[cfg(windows)]
    fn installing_a_checkpoint_preserves_the_receiver_file_effect_fence() {
        use photocraft_doc::{Color, ColorMode, SampleType};

        let mut source = crate::session();
        source.add_document(Document::with_background("fenced fixture", Size::new(8, 8), ColorMode::Rgb, SampleType::U8, Color::WHITE), None);
        let bytes = source.export_handoff().unwrap();
        let mut receiver = crate::session();
        receiver.set_update_file_restriction(true);
        receiver.install_handoff(&bytes).unwrap();
        assert!(receiver.check_update_file_effects("file.save", &serde_json::Value::Null).is_err());
    }

    #[test]
    fn fractional_native_settings_restore_but_unknown_nested_state_is_refused() {
        use photocraft_doc::{Color, ColorMode, SampleType};

        // Original synthetic pixels and settings; no external input or asset.
        let mut source = crate::session();
        source.add_document(Document::with_background("fractional fixture", Size::new(8, 8), ColorMode::Rgb, SampleType::U8, Color::WHITE), None);
        source.tools.foreground = [0.3, 0.4, 0.7, 1.0];
        source.tools.brush.hardness = 0.8;
        let bytes = source.export_handoff().unwrap();
        let restored = Session::import_handoff(&bytes).unwrap();
        assert_eq!(restored.active().unwrap().doc, source.active().unwrap().doc);
        assert_eq!(tools::export(&restored.tools).unwrap(), tools::export(&source.tools).unwrap());

        let mut unknown: Value = serde_json::from_slice(&bytes).unwrap();
        unknown["preferences"]["unknown_handoff_setting"] = Value::Bool(true);
        assert!(Session::import_handoff(&serde_json::to_vec(&unknown).unwrap()).is_err());
    }
}
