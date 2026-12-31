//! WebP Options' file size readout and in-document preview: while choosing between Lossy
//! (0–100) and Lossless, encodes the parked save's document with the exact [`ExportSettings`]
//! OK will write. The encoded length drives the size readout, and when Preview is checked the
//! encoded WebP bytes are decoded back into a temporary preview [`Document`] shown on the
//! canvas without modifying the open document.
//!
//! In the desktop app (`background_jobs` on) the encode/decode runs on a worker thread so the
//! dialog never stalls; in the web build and headless tests (`!background_jobs`) it runs inline
//! for deterministic results. One job runs at a time, and the last few answers are cached so
//! stepping back to settings already computed answers immediately. Documents over [`MAX_PX`]
//! are neither estimated nor previewed.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

use photocraft_doc::{DocId, Document};

use crate::{ExportSettings, PhotocraftApp};

/// The largest document, in pixels, whose size and live preview are computed (matches JPEG
/// Options' size readout limit).
#[cfg(not(target_arch = "wasm32"))]
const MAX_PX: u64 = 40_000_000;
/// The web build encodes in the frame: up to 4 MP keeps a settings change responsive.
#[cfg(target_arch = "wasm32")]
const MAX_PX: u64 = 4_000_000;

/// Unique high bit for WebP preview canvas keys (distinct from filter/type/frame/gradient keys).
const PREVIEW_KEY_TAG: u64 = 1u64 << 55;

/// Whether a document of `size` is within the live encode/preview budget.
pub(super) fn estimable(size: photocraft_doc::Size) -> bool {
    size.area() <= MAX_PX
}

/// Unique canvas cache key for a WebP preview of `(doc, revision, lossless, quality)`.
pub(super) fn preview_key(doc: DocId, revision: u64, lossless: bool, quality: u8) -> u64 {
    let hash = egui::Id::unique(("webp_preview", doc.0, revision, lossless, quality)).value();
    PREVIEW_KEY_TAG | (hash & (PREVIEW_KEY_TAG - 1))
}

/// Output of one encode (and optional decode) pass.
#[derive(Clone)]
pub(super) struct Computed {
    /// Encoded WebP file size in bytes, or `None` if encoding failed.
    pub(super) size: Option<u64>,
    /// Round-tripped WebP document for in-document canvas preview, when requested.
    pub(super) doc: Option<Arc<Document>>,
    /// Whether this entry already attempted decoding (so a decode failure isn't retried in a loop).
    pub(super) decoded: bool,
}

/// Encodes `doc` as WebP with `settings`; when `decode` is true, also decodes the resulting
/// bytes back into a preview document keeping `doc.id` so canvas colour management and Proof
/// Colors match the open document.
pub(super) fn compute(doc: &Document, settings: &ExportSettings, decode: bool) -> Computed {
    let Ok(exported) = photocraft_io::export(doc, "preview.webp", &settings.io_options()) else {
        return Computed { size: None, doc: None, decoded: decode };
    };
    let size = u64::try_from(exported.bytes.len()).ok();
    let preview_doc = if decode {
        photocraft_io::import("preview.webp", &exported.bytes).ok().map(|imported| {
            let mut preview = imported.document;
            preview.id = doc.id;
            Arc::new(preview)
        })
    } else {
        None
    };
    Computed { size, doc: preview_doc, decoded: decode }
}

/// What one cached result is for: the document as it is, and the WebP encoding parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Key {
    pub(super) doc: DocId,
    pub(super) revision: u64,
    pub(super) lossless: bool,
    pub(super) quality: u8,
}

/// How many worked-out settings are kept in memory so stepping between qualities answers at once.
const KEPT: usize = 8;

/// Where a worker leaves its answer: `Some` once finished.
type Slot = Arc<Mutex<Option<Computed>>>;

/// Cached WebP sizes and decoded preview documents kept on the parked save while the dialog is open.
#[derive(Default)]
pub(super) struct Cache {
    /// The last [`KEPT`] computed results, newest last.
    known: VecDeque<(Key, Computed)>,
    /// The encode/decode job currently running, if any.
    running: Option<(Key, bool, Slot)>,
    /// The most recently requested key and whether Preview was enabled.
    active: Option<(Key, bool)>,
}

impl Cache {
    /// Polls or starts computing `key` (with `decode` when Preview is on). Returns the cached
    /// result if it already satisfies `decode`, or `None` while the worker is still running.
    pub(super) fn update<J>(
        &mut self,
        key: Key,
        decode: bool,
        async_job: bool,
        make: impl FnOnce() -> J,
        done: impl FnOnce() + Send + 'static,
    ) -> Option<Computed>
    where
        J: FnOnce() -> Computed + Send + 'static,
    {
        self.active = Some((key, decode));
        self.collect();
        let ready = self.entry_of(key).filter(|c| !decode || c.decoded);
        if ready.is_none() && self.running.is_none() {
            let slot = Slot::default();
            run(make(), Arc::clone(&slot), async_job, done);
            self.running = Some((key, decode, slot));
            self.collect();
        }
        self.entry_of(key)
    }

    /// The preview document to show on the canvas for `doc` at `revision`, if Preview is active
    /// and a decoded preview for the current settings (or the latest matching document/revision
    /// while a new slider step encodes) is ready.
    pub(super) fn shown_doc(&self, doc: DocId, revision: u64) -> Option<(Arc<Document>, u64)> {
        let (key, preview_on) = self.active?;
        if !preview_on || key.doc != doc || key.revision != revision {
            return None;
        }
        // Prefer exact match for the current settings; while a worker encodes the next slider
        // step, keep showing the most recent decoded preview for the same document & revision so
        // the canvas doesn't flash back to the uncompressed original between steps.
        if let Some(entry) = self.entry_of(key)
            && let Some(preview) = &entry.doc
        {
            return Some((Arc::clone(preview), preview_key(key.doc, key.revision, key.lossless, key.quality)));
        }
        self.known.iter().rev().find_map(|(k, c)| {
            (k.doc == doc && k.revision == revision)
                .then_some(c.doc.as_ref())
                .flatten()
                .map(|preview| (Arc::clone(preview), preview_key(k.doc, k.revision, k.lossless, k.quality)))
        })
    }

    fn entry_of(&self, key: Key) -> Option<Computed> {
        self.known.iter().find(|(k, _)| *k == key).map(|(_, c)| c.clone())
    }

    fn collect(&mut self) {
        let Some((key, _, slot)) = &self.running else { return };
        let Some(computed) = slot.lock().unwrap_or_else(PoisonError::into_inner).take() else { return };
        let key = *key;
        self.running = None;
        self.known.retain(|(k, _)| *k != key);
        if self.known.len() == KEPT {
            self.known.pop_front();
        }
        self.known.push_back((key, computed));
    }
}

/// Runs `job` on a worker thread (native when `async_job` is true) or inline (web / tests),
/// stores the result in `slot`, and notifies `done`.
fn run(job: impl FnOnce() -> Computed + Send + 'static, slot: Slot, async_job: bool, done: impl FnOnce() + Send + 'static) {
    let answer = Arc::clone(&slot);
    let work = move || {
        let computed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).unwrap_or(Computed { size: None, doc: None, decoded: true });
        *answer.lock().unwrap_or_else(PoisonError::into_inner) = Some(computed);
        done();
    };
    #[cfg(not(target_arch = "wasm32"))]
    if async_job {
        if std::thread::Builder::new().name("webp-options-preview".into()).spawn(work).is_err() {
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(Computed { size: None, doc: None, decoded: true });
        }
        return;
    }
    let _ = async_job;
    work();
}

/// Snapshot of the waiting WebP save's document and base [`ExportSettings`].
pub(super) struct Source {
    doc: Arc<Document>,
    revision: u64,
    base: ExportSettings,
}

impl Source {
    /// Captures the parked WebP save's document and settings; `None` when no WebP save is parked
    /// or the document was closed.
    pub(super) fn of(app: &mut PhotocraftApp) -> Option<Self> {
        let save = app.parked_save.take()?;
        let source = Self::from_save(app, &save);
        app.parked_save = Some(save);
        source
    }

    fn from_save(app: &mut PhotocraftApp, save: &crate::format_prompts::ParkedSave) -> Option<Self> {
        if !matches!(save.format, crate::format_prompts::ParkedFormat::Webp(_)) {
            return None;
        }
        let st = app.session.documents().iter().find(|st| st.doc.id == save.doc)?;
        let (doc, revision) = (Arc::clone(&st.doc), st.revision);
        Some(Source { doc, revision, base: save.settings(app) })
    }

    pub(super) fn estimable(&self) -> bool {
        estimable(self.doc.size)
    }

    pub(super) fn key(&self, lossless: bool, quality: u8) -> Key {
        Key { doc: self.doc.id, revision: self.revision, lossless, quality: if lossless { 100 } else { quality.min(100) } }
    }

    pub(super) fn job(&self, lossless: bool, quality: u8, decode: bool) -> impl FnOnce() -> Computed + Send + 'static {
        let (doc, settings) = (Arc::clone(&self.doc), self.settings(lossless, quality));
        move || compute(&doc, &settings, decode)
    }

    fn settings(&self, lossless: bool, quality: u8) -> ExportSettings {
        ExportSettings { webp_lossless: lossless, webp_quality: (!lossless).then_some(quality.min(100)), ..self.base.clone() }
    }
}
