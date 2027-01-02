//! Linked smart objects follow their files while the document is open, as in Photoshop
//! ("Linked Smart Objects update automatically when the Photoshop document is open, provided the
//! source file has changed", <https://helpx.adobe.com/photoshop/desktop/create-manage-layers/smart-objects/update-linked-smart-objects.html>):
//! a file another app saves (VectorCraft, LightCraft, Illustrator) updates its layers without
//! Layer › Smart Objects › Update Modified Content.
//!
//! The active document's linked files are compared by size and modification time with what they
//! were when last seen; the layers of a file whose stamp moved are re-rendered from it, one
//! [`UPDATE_SMART_OBJECTS`] undo step per file for every layer that shows it, as the reference
//! app names it (Update Modified Content run from the menu keeps its own state name, Update
//! Modified Smart Object). The desktop app
//! takes the stamps every two seconds and when its window comes back to the front, on a worker
//! thread so a file on a slow network share never holds up the interface
//! ([`LinkWatchExt::start_link_scan`], [`LinkWatchExt::poll_link_scan`]);
//! `layer.smartObjects.updateChanged` takes them on the spot (CLI, agents).
//!
//! Stamps are kept per document: one in the background is looked at when it comes to the front.
//! A file seen for the first time is only remembered; one that can't be read (another app is still
//! writing it) is tried again once it changes again, not on every look. One that is too large for
//! Memory Usage (a Stack Mode or a placed result past it) keeps its old pixels and is reported in the look's
//! `warnings`; it is tried again when the file changes again or Memory Usage does.
//!
//! The document itself records the stamp of each file as its layers last read it
//! ([`photocraft_doc::Metadata::linked_stamps`], saved with it). A file whose stamp differs from that
//! record when the document is opened changed while it was closed: its layers keep the pixels the
//! document stored and are out of date ([`LinkWatchExt::out_of_date_links`], the Layers panel's
//! out-of-date filter) until Update Modified Content or Update All Modified Content reads the file
//! again, as in the reference application (#18180). Only smart objects
//! of the document itself follow their files, not ones nested in another smart object's contents.
//! While a background job runs on the document, its files aren't looked at: an update would replace
//! the snapshot the job works on and its result would be thrown away. The first look after the job
//! ends catches up.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, PoisonError};

use photocraft_doc::{Document, LayerContent, LayerId, SmartSource};
use serde_json::{Value, json};

use crate::{EngineError, Result, Session};

/// History label of the update a changed linked file makes by itself (the menu's Update Modified
/// Content adds "Update Modified Smart Object").
pub const UPDATE_SMART_OBJECTS: &str = "Update Smart Objects";

pub use crate::state::{LinkScan, Stamp};

/// The record of a file whose layers read different versions of it: no file has this stamp, so it
/// stays out of date until a layer reads the file again.
pub(crate) const MIXED_VERSIONS: Stamp = (u64::MAX, 0);

/// Stamps `file`, a linked path resolved by [`crate::doc_path`]; `None` (not looked at, like a
/// missing file) when it is not followed.
#[cfg(not(target_arch = "wasm32"))]
fn stamp(file: Option<&std::path::Path>) -> Option<Stamp> {
    let meta = std::fs::metadata(file?).ok()?;
    let modified = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some((meta.len(), modified.as_nanos()))
}

#[cfg(target_arch = "wasm32")]
fn stamp(_: Option<&std::path::Path>) -> Option<Stamp> {
    None
}

/// Records in `doc` the stamp of the file smart object `id` has just read, so a save keeps it
/// ([`photocraft_doc::Metadata::linked_stamps`]). Nothing for an embedded smart object or a file that
/// can't be stamped (missing, not followed, the web app).
pub(crate) fn record_read(doc: &mut Document, id: LayerId) {
    let Some(LayerContent::Smart(sm)) = doc.layer(id).map(|l| &l.content) else { return };
    let SmartSource::Linked { path } = &sm.source else { return };
    let Some(now) = stamp(crate::doc_path::resolve(path).ok().as_deref()) else { return };
    if doc.metadata.linked_stamps.get(path) != Some(&now) {
        let path = path.clone();
        doc.metadata.linked_stamps.insert(path, now);
    }
}

/// Document `index` was just added: stamp each linked file it recorded a stamp for, as the first
/// look would, so the ones that changed since show as out of date from the start (#18180).
pub(crate) fn note_opened(s: &mut Session, index: usize) {
    let Some(st) = s.docs.get(index) else { return };
    if st.doc.metadata.linked_stamps.is_empty() {
        return;
    }
    let doc = st.doc.id.0;
    let seen: Vec<(String, Stamp)> = resolved_files(st)
        .into_iter()
        .filter(|(p, _, _)| st.doc.metadata.linked_stamps.contains_key(p))
        .filter_map(|(p, file, _)| Some((p, stamp(file.as_deref())?)))
        .collect();
    for (path, now) in seen {
        s.link_stamps.insert((doc, path), now);
    }
    note_out_of_date(s, index);
}

/// The linked files of document `st` that are out of date: the stamp the document recorded
/// differs from the one last seen on disk.
fn out_of_date(s: &Session, st: &crate::DocState) -> HashSet<String> {
    let doc = st.doc.id.0;
    linked_files(&st.doc)
        .into_iter()
        .filter_map(|(path, _)| {
            let recorded = st.doc.metadata.linked_stamps.get(&path)?;
            let seen = s.link_stamps.get(&(doc, path.clone()))?;
            (recorded != seen).then_some(path)
        })
        .collect()
}

/// Keep [`Session::link_out_of_date`] in step with document `index` after a look or an open.
fn note_out_of_date(s: &mut Session, index: usize) {
    let Some(st) = s.docs.get(index) else { return };
    let doc = st.doc.id.0;
    let now: HashSet<(u64, String)> = out_of_date(s, st).into_iter().map(|p| (doc, p)).collect();
    let open: HashSet<u64> = s.documents().iter().map(|d| d.doc.id.0).collect();
    let mut next: HashSet<(u64, String)> = s.link_out_of_date.iter().filter(|(d, _)| *d != doc && open.contains(d)).cloned().collect();
    next.extend(now);
    if *s.link_out_of_date != next {
        *s.link_out_of_date = next;
    }
}

/// The files of `d`'s linked smart objects, with the layers showing each. A file embedded in an
/// opened PSD (a `Linked` uuid, [`photocraft_io::linked::is_embedded`]) is not on disk.
pub fn linked_files(d: &Document) -> Vec<(String, Vec<u64>)> {
    let mut by_file: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    let embedded = photocraft_io::linked::embedded_uuids(&d.metadata);
    for (_, _, l) in d.walk() {
        if let LayerContent::Smart(sm) = &l.content
            && let SmartSource::Linked { path } = &sm.source
            && !embedded.contains(path)
        {
            by_file.entry(path.clone()).or_default().push(l.id.0);
        }
    }
    by_file.into_iter().collect()
}

/// `layer.smartObjects.updateChanged`: stamp the active document's linked files now and update
/// the layers of the ones that changed.
pub(crate) fn update_changed(s: &mut Session, _: &Value) -> Result<Value> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let (doc, files) = (st.doc.id.0, resolved_files(st));
    let now = files.into_iter().map(|(p, file, ids)| (p, ids, stamp(file.as_deref()))).collect();
    // Drop a look still running on a worker thread. It stamped the files before this one, and
    // applying it later would replace this look's result.
    s.link_scan = None;
    apply_link_stamps(s, doc, now)
}

/// [`linked_files`] of `st`'s document with the file each path resolves to, or `None` for a path
/// that is not followed ([`crate::doc_path`]).
fn resolved_files(st: &crate::DocState) -> Vec<(String, Option<std::path::PathBuf>, Vec<u64>)> {
    let document = st.link_path().map(std::path::Path::new);
    linked_files(&st.doc)
        .into_iter()
        .map(|(p, ids)| {
            let file = crate::doc_path::resolve_in(&p, document).ok();
            (p, file, ids)
        })
        .collect()
}

/// Watching the active document's linked smart object files (the link fields are core session data).
pub trait LinkWatchExt {
    /// Start stamping the active document's linked files on a worker thread, unless a look is
    /// still running (or the build has no files to look at: the web app).
    fn start_link_scan(&mut self);
    /// The active document's linked files that were not there at the last look (the Layers
    /// panel's Missing filter). A path that is not followed ([`crate::doc_path`]) is never looked
    /// at, so it is not listed.
    fn missing_links(&self) -> HashSet<String>;
    /// Moves whenever the missing linked files ([`Self::missing_links`]) of any open document change.
    fn missing_links_revision(&self) -> craft_tracked::Revision;
    /// Apply a finished look (`None` while there is none, or it is still running).
    fn poll_link_scan(&mut self) -> Option<Result<Value>>;
    /// The active document's linked files that changed since its layers last read them, seen when
    /// the document was opened or at a look that could not update them (the Layers panel's Out of
    /// Date filter, #18180). A file updated by Update Modified Content leaves the list at once.
    fn out_of_date_links(&self) -> HashSet<String>;
    /// Moves when a look or an open changes [`Self::out_of_date_links`]; an update of the layers
    /// changes the document instead.
    fn out_of_date_links_revision(&self) -> craft_tracked::Revision;
}

impl LinkWatchExt for Session {
    fn start_link_scan(&mut self) {
        if self.link_scan.is_some() || cfg!(target_arch = "wasm32") {
            return;
        }
        let Some(st) = self.active() else { return };
        let (doc, files) = (st.doc.id.0, resolved_files(st));
        // Nothing to look at: no links, or none that is followed. None of them is listed as
        // missing either, so a link added back isn't shown missing before its first look.
        if files.iter().all(|(_, file, _)| file.is_none()) {
            if self.link_missing.iter().any(|(d, _)| *d == doc) {
                self.link_missing.retain(|(d, _)| *d != doc);
            }
            return;
        }
        let slot: LinkScan = Arc::default();
        let out = slot.clone();
        let spawned = std::thread::Builder::new().name("link-watch".into()).spawn(move || {
            let stamps = files
                .into_iter()
                .map(|(p, file, ids)| {
                    let stamp = stamp(file.as_deref());
                    (p, file, ids, stamp)
                })
                .collect();
            *out.lock().unwrap_or_else(PoisonError::into_inner) = Some((doc, stamps));
        });
        if spawned.is_ok() {
            self.link_scan = Some(slot);
        }
    }

    fn missing_links(&self) -> HashSet<String> {
        let Some(doc) = self.active().map(|d| d.doc.id.0) else { return HashSet::new() };
        self.link_missing.iter().filter(|(d, _)| *d == doc).map(|(_, p)| p.clone()).collect()
    }

    fn missing_links_revision(&self) -> craft_tracked::Revision {
        self.link_missing.revision()
    }

    fn out_of_date_links(&self) -> HashSet<String> {
        self.active().map(|st| out_of_date(self, st)).unwrap_or_default()
    }

    fn out_of_date_links_revision(&self) -> craft_tracked::Revision {
        self.link_out_of_date.revision()
    }

    fn poll_link_scan(&mut self) -> Option<Result<Value>> {
        let (doc, stamps) = self.link_scan.as_ref()?.lock().unwrap_or_else(PoisonError::into_inner).take()?;
        self.link_scan = None;
        // A relink or embed while the look ran, or a new folder after Save As: it stamped files
        // the document no longer links in that way, so drop it; the next look takes the current
        // links.
        if let Some(st) = self.active().filter(|st| st.doc.id.0 == doc)
            && !resolved_files(st).iter().map(|(p, file, ids)| (p, file, ids)).eq(stamps.iter().map(|(p, file, ids, _)| (p, file, ids)))
        {
            return Some(Ok(json!({"updated": []})));
        }
        Some(apply_link_stamps(self, doc, stamps.into_iter().map(|(p, _, ids, stamp)| (p, ids, stamp)).collect()))
    }
}

/// Remember which of document `doc`'s files in `now` were not there, and forget the files of
/// closed documents. The web app has no files to look at, so it lists none.
fn note_missing_links(s: &mut Session, doc: u64, now: &[(String, Vec<u64>, Option<Stamp>)]) {
    let open: HashSet<u64> = s.documents().iter().map(|d| d.doc.id.0).collect();
    let mut missing: HashSet<(u64, String)> = s.link_missing.iter().filter(|(d, _)| *d != doc && open.contains(d)).cloned().collect();
    if !cfg!(target_arch = "wasm32") {
        let document = s.active().and_then(|st| st.link_path().map(str::to_string));
        for (path, _, stamp) in now {
            if stamp.is_none() && crate::doc_path::resolve_in(path, document.as_deref().map(std::path::Path::new)).is_ok() {
                missing.insert((doc, path.clone()));
            }
        }
    }
    if *s.link_missing != missing {
        *s.link_missing = missing;
    }
}

/// Compare the stamps of document `doc`'s linked files with the ones last seen and update the
/// layers of the changed ones. Returns `{updated: [layer ids]}`, plus `warnings` for copies drawn
/// without a PSD warp that could not be read and for files refused for Memory Usage.
fn apply_link_stamps(s: &mut Session, doc: u64, now: Vec<(String, Vec<u64>, Option<Stamp>)>) -> Result<Value> {
    // The document went to the back meanwhile: it's looked at when it's in front again.
    if s.active().map(|d| d.doc.id.0) != Some(doc) {
        return Ok(json!({"updated": []}));
    }
    note_missing_links(s, doc, &now);
    // A background job holds the document: refreshing now would replace the snapshot it works
    // on and its result would be discarded. The stamps stay as they were, so the change is
    // seen again by the first look after the job ends.
    if s.active_job().is_some() {
        return Ok(json!({"updated": []}));
    }
    // This document's last stamps; those of closed documents are dropped.
    let open: HashSet<u64> = s.documents().iter().map(|d| d.doc.id.0).collect();
    let mut before: HashMap<String, Stamp> = HashMap::new();
    s.link_stamps.retain(|(d, p), stamp| {
        if *d == doc {
            before.insert(p.clone(), *stamp);
            false
        } else {
            open.contains(d)
        }
    });
    s.link_refused.retain(|(d, _), _| open.contains(d));
    let budget = crate::transform_cmds::budget();
    let mut changed = Vec::new();
    for (path, ids, stamp) in now {
        match (before.get(&path), stamp) {
            // Not there right now (an app saving by delete and rename): keep the last stamp.
            (Some(old), None) => {
                s.link_stamps.insert((doc, path), *old);
            }
            (old, Some(new)) => {
                // A change refused for lack of memory is tried again once Memory Usage differs
                // from what refused it, as well as when the file changes again.
                let moved = old.is_some_and(|o| *o != new);
                let retry = old.is_some() && s.link_refused.get(&(doc, path.clone())).is_some_and(|at| *at != budget);
                if moved || retry {
                    changed.push((path.clone(), ids));
                }
                s.link_stamps.insert((doc, path), new);
            }
            (None, None) => {}
        }
    }
    let mut updated = Vec::new();
    let mut warnings = Vec::new();
    let doc_id = doc;
    for (path, ids) in changed {
        // A preserved id can repeat in a file: only a layer the changed file is the source
        // of follows it, never another layer that borrowed the id.
        let Some(doc) = s.active().map(|d| d.doc.clone()) else { break };
        let ids: Vec<u64> = ids
            .into_iter()
            .filter(|id| {
                doc.layer(LayerId(*id))
                    .is_some_and(|l| matches!(&l.content, LayerContent::Smart(sm) if matches!(&sm.source, SmartSource::Linked { path: p } if *p == path)))
            })
            .collect();
        if ids.is_empty() {
            continue;
        }
        let r = s.edit(UPDATE_SMART_OBJECTS, |d, _| {
            let mut notes = Vec::new();
            for id in &ids {
                // Read before the re-render, which draws a copy with an unreadable PSD warp flat (#10518).
                let note = crate::smart_cmds::unreadable_warp_note(d, LayerId(*id))?;
                if !crate::smart_cmds::refresh_modified(d, LayerId(*id))? {
                    return Err(EngineError::Other(format!("{path} can't be read")));
                }
                notes.extend(note);
            }
            Ok(notes)
        });
        match r {
            Ok(notes) => {
                s.link_refused.remove(&(doc_id, path));
                updated.extend(ids);
                warnings.extend(notes);
            }
            // Too large for Memory Usage: the edit left nothing behind and the old pixels stay.
            // Say so, and try again once the setting changes or the file changes again, not on
            // every look: the refusal comes after the file is decoded.
            Err(e) if crate::allocation::is_memory_usage_refusal(&e) => {
                warnings.push(format!("{path} was not updated: {e}"));
                s.link_refused.insert((doc_id, path), budget);
            }
            // Not readable (still being written, or not a format smart objects read): the edit
            // left nothing behind, and the file is tried again once it changes again, not on
            // every look.
            Err(_) => {
                s.link_refused.remove(&(doc_id, path));
            }
        }
    }
    if let Some(index) = s.active_index() {
        note_out_of_date(s, index);
    }
    // `warnings` is only there when a copy was drawn without its warp.
    if warnings.is_empty() { Ok(json!({"updated": updated})) } else { Ok(json!({"updated": updated, "warnings": warnings})) }
}

#[cfg(test)]
#[path = "link_watch_out_of_date_tests.rs"]
mod out_of_date_tests;

#[cfg(test)]
mod tests {
    use photocraft_geom::Rect;
    use serde_json::json;

    use super::LinkWatchExt;
    use crate::{EngineError, Session};

    fn dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("photocraft-link-watch-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// The bytes of a solid-colour `w × h` PNG (made in a folder of its own: tests run in
    /// parallel).
    fn png(w: u32, h: u32, color: &str) -> Vec<u8> {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let d = dir(&format!("png-{}-{n}", color.trim_start_matches('#')));
        let path = d.join("x.png").to_string_lossy().into_owned();
        let mut s = crate::session();
        s.execute("file.new", json!({"width": w, "height": h, "background": color})).unwrap();
        s.execute("file.saveACopy", json!({"path": path, "layers": false})).unwrap();
        std::fs::read(&path).unwrap()
    }

    /// Write `bytes` to `path` so its modification time moves even on coarse file systems.
    fn save(path: &std::path::Path, bytes: &[u8]) {
        std::thread::sleep(std::time::Duration::from_millis(30));
        std::fs::write(path, bytes).unwrap();
    }

    /// A 40×40 white document with the file at `path` placed linked → (session, layer id).
    fn placed(path: &std::path::Path) -> (Session, u64) {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
        s.execute("file.placeLinked", json!({"path": path.to_string_lossy()})).unwrap();
        let id = s.active().unwrap().active_layer.unwrap().0;
        (s, id)
    }

    fn centre(s: &Session) -> [f32; 3] {
        let p = photocraft_compose::render(&s.active().unwrap().doc, Rect::new(20, 20, 21, 21)).px[0];
        [p[0], p[1], p[2]]
    }

    fn is(c: [f32; 3], rgb: [f32; 3]) -> bool {
        c.iter().zip(rgb).all(|(a, b)| (a - b).abs() < 0.02)
    }

    const RED: [f32; 3] = [1.0, 0.0, 0.0];
    const BLUE: [f32; 3] = [0.0, 0.0, 1.0];

    #[test]
    fn a_linked_smart_object_follows_its_file() {
        let d = dir("follow");
        let path = d.join("art.png");
        std::fs::write(&path, png(10, 10, "#ff0000")).unwrap();
        let (mut s, id) = placed(&path);
        assert!(is(centre(&s), RED));
        // First look: remembered, nothing to update.
        assert_eq!(s.execute("layer.smartObjects.updateChanged", json!({})).unwrap(), json!({"updated": []}));
        save(&path, &png(10, 10, "#0000ff"));
        assert_eq!(s.execute("layer.smartObjects.updateChanged", json!({})).unwrap(), json!({"updated": [id]}));
        assert!(is(centre(&s), BLUE), "{:?}", centre(&s));
        // An Update Smart Objects step: undoing it is respected until the file changes again.
        assert!(s.undo());
        assert!(is(centre(&s), RED));
        assert_eq!(s.execute("layer.smartObjects.updateChanged", json!({})).unwrap(), json!({"updated": []}));
        assert!(is(centre(&s), RED));
    }

    #[test]
    fn a_layer_that_borrowed_a_changed_files_layer_id_is_not_refreshed() {
        let d = dir("borrowed-id");
        let (red, other) = (d.join("red.png"), d.join("other.png"));
        std::fs::write(&red, png(10, 10, "#ff0000")).unwrap();
        std::fs::write(&other, png(10, 10, "#00ff00")).unwrap();
        let (mut s, id) = placed(&red);
        s.execute("file.placeLinked", json!({"path": other.to_string_lossy()})).unwrap();
        // A file can preserve one layer id on two layers: the layer of the other file takes the
        // red layer's id and ends up first in the walk.
        let borrowed = s.active().unwrap().active_layer.unwrap();
        s.edit("borrow id", |doc, _| {
            let mut l = doc.remove(borrowed).ok_or(EngineError::Other("no layer".into()))?;
            l.id = super::LayerId(id);
            doc.layers.insert(0, l);
            Ok(())
        })
        .unwrap();
        s.execute("layer.smartObjects.updateChanged", json!({})).unwrap();
        save(&red, &png(10, 10, "#0000ff"));
        // The change to red.png reaches no layer: the only layer with its id is sourced elsewhere.
        assert_eq!(s.execute("layer.smartObjects.updateChanged", json!({})).unwrap(), json!({"updated": []}));
    }

    #[test]
    fn a_file_still_being_written_is_tried_again() {
        let d = dir("partial");
        let path = d.join("art.png");
        std::fs::write(&path, png(10, 10, "#ff0000")).unwrap();
        let (mut s, id) = placed(&path);
        s.execute("layer.smartObjects.updateChanged", json!({})).unwrap();
        let undo = s.active().unwrap().history.past_len();
        // Another app has only written the start of the file so far.
        let full = png(10, 10, "#0000ff");
        save(&path, &full[..16]);
        assert_eq!(s.execute("layer.smartObjects.updateChanged", json!({})).unwrap(), json!({"updated": []}));
        assert!(is(centre(&s), RED), "the last good pixels stay");
        assert_eq!(s.active().unwrap().history.past_len(), undo, "no step for a failed update");
        save(&path, &full);
        assert_eq!(s.execute("layer.smartObjects.updateChanged", json!({})).unwrap(), json!({"updated": [id]}));
        assert!(is(centre(&s), BLUE));
    }

    /// A Stack Mode too large to combine is reported, keeps the old pixels, and is not decoded
    /// again on every look: only when the file or Memory Usage changes.
    #[test]
    fn a_stack_refused_for_memory_is_reported_and_tried_again_when_the_setting_changes() {
        let svg = |side: u32, shapes: u32| {
            let rects: String = (0..shapes).map(|i| format!("<rect x=\"{}\" width=\"8\" height=\"8\" fill=\"#f00\"/>", i * 16)).collect();
            format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{side}\" height=\"{side}\">{rects}</svg>")
        };
        let d = dir("stack-refused");
        let path = d.join("art.svg");
        std::fs::write(&path, svg(40, 1)).unwrap();
        let (mut s, id) = placed(&path);
        s.execute("layer.smartObjects.stackMode.mean", json!({})).unwrap();
        s.execute("layer.smartObjects.updateChanged", json!({})).unwrap();
        // Four 16 MP float frames and the combined one: past the 1 GiB an SVG source may take.
        save(&path, svg(4000, 4).as_bytes());
        let first = s.execute("layer.smartObjects.updateChanged", json!({})).unwrap();
        assert_eq!(first["updated"], json!([]));
        let said = first["warnings"].to_string();
        assert!(said.contains("was not updated") && said.contains("Stack Mode over 4 layers"), "{first}");
        // The file hasn't changed since: not decoded again, not reported again.
        assert_eq!(s.execute("layer.smartObjects.updateChanged", json!({})).unwrap(), json!({"updated": []}));
        // Memory Usage changed since the refusal: tried again, and refused again.
        let key = (s.active().unwrap().doc.id.0, super::linked_files(&s.active().unwrap().doc)[0].0.clone());
        assert!(s.link_refused.contains_key(&key));
        s.link_refused.insert(key.clone(), 0);
        let again = s.execute("layer.smartObjects.updateChanged", json!({})).unwrap();
        assert!(again["warnings"].to_string().contains("Stack Mode over 4 layers"), "{again}");
        assert_eq!(s.link_refused.get(&key), Some(&crate::transform_cmds::budget()));
        // A file that fits again updates the layer and clears the refusal.
        save(&path, svg(40, 4).as_bytes());
        assert_eq!(s.execute("layer.smartObjects.updateChanged", json!({})).unwrap(), json!({"updated": [id]}));
        assert!(!s.link_refused.contains_key(&key));
    }

    /// The placed result of a changed file can pass Memory Usage too (an image scaled up, saved
    /// larger): it is reported and tried again like a Stack Mode refusal.
    #[test]
    fn a_placement_refused_for_memory_is_reported_and_tried_again_when_the_setting_changes() {
        let d = dir("placement-refused");
        let path = d.join("art.png");
        std::fs::write(&path, png(10, 10, "#ff0000")).unwrap();
        let (mut s, id) = placed(&path);
        // Scaled to 1000 x 1000 px, which fits; a 40 x 40 px file at that scale does not.
        s.edit("scale", |doc, _| {
            let Some(super::LayerContent::Smart(sm)) = doc.layer_mut(super::LayerId(id)).map(|l| &mut l.content) else {
                return Err(EngineError::Other("no smart object".into()));
            };
            sm.transform.m[0] = 100.0;
            sm.transform.m[3] = 100.0;
            Ok(())
        })
        .unwrap();
        s.execute("layer.smartObjects.updateChanged", json!({})).unwrap();
        save(&path, &png(40, 40, "#0000ff"));
        let first = s.execute("layer.smartObjects.updateChanged", json!({})).unwrap();
        assert_eq!(first["updated"], json!([]));
        let said = first["warnings"].to_string();
        assert!(said.contains("was not updated") && said.contains("Memory Usage allows"), "{first}");
        // Not looked at again while neither the file nor Memory Usage changes.
        assert_eq!(s.execute("layer.smartObjects.updateChanged", json!({})).unwrap(), json!({"updated": []}));
        let key = (s.active().unwrap().doc.id.0, super::linked_files(&s.active().unwrap().doc)[0].0.clone());
        s.link_refused.insert(key.clone(), 0);
        let again = s.execute("layer.smartObjects.updateChanged", json!({})).unwrap();
        assert!(again["warnings"].to_string().contains("Memory Usage allows"), "{again}");
        assert_eq!(s.link_refused.get(&key), Some(&crate::transform_cmds::budget()));
    }

    #[test]
    fn a_document_in_the_back_catches_up_in_front() {
        let d = dir("back");
        let path = d.join("art.png");
        std::fs::write(&path, png(10, 10, "#ff0000")).unwrap();
        let (mut s, id) = placed(&path);
        s.execute("layer.smartObjects.updateChanged", json!({})).unwrap();
        s.execute("file.new", json!({"width": 10, "height": 10})).unwrap();
        save(&path, &png(10, 10, "#0000ff"));
        assert_eq!(s.execute("layer.smartObjects.updateChanged", json!({})).unwrap(), json!({"updated": []}));
        s.set_active(0);
        assert_eq!(s.execute("layer.smartObjects.updateChanged", json!({})).unwrap(), json!({"updated": [id]}));
        assert!(is(centre(&s), BLUE));
    }

    #[test]
    fn a_look_lists_the_linked_files_that_are_not_there() {
        let d = dir("missing");
        let path = d.join("art.png");
        std::fs::write(&path, png(10, 10, "#ff0000")).unwrap();
        let (mut s, _) = placed(&path);
        let stored = super::linked_files(&s.active().unwrap().doc)[0].0.clone();
        assert!(s.missing_links().is_empty(), "nothing looked at yet");
        s.execute("layer.smartObjects.updateChanged", json!({})).unwrap();
        assert!(s.missing_links().is_empty());
        std::fs::remove_file(&path).unwrap();
        s.execute("layer.smartObjects.updateChanged", json!({})).unwrap();
        assert_eq!(s.missing_links(), [stored.clone()].into());
        // Only the document's own files: another one in front lists none.
        s.execute("file.new", json!({"width": 10, "height": 10})).unwrap();
        assert!(s.missing_links().is_empty());
        s.set_active(0);
        assert_eq!(s.missing_links(), [stored].into());
        std::fs::write(&path, png(10, 10, "#0000ff")).unwrap();
        s.execute("layer.smartObjects.updateChanged", json!({})).unwrap();
        assert!(s.missing_links().is_empty(), "the file is back");
    }

    #[test]
    fn a_reopened_document_lists_no_file_missing_before_it_closed() {
        let d = dir("reopen");
        let (path, saved) = (d.join("art.png"), d.join("doc.pcraft"));
        std::fs::write(&path, png(10, 10, "#ff0000")).unwrap();
        let (mut s, _) = placed(&path);
        s.execute("file.saveACopy", json!({"path": saved.to_string_lossy()})).unwrap();
        let id = s.active().unwrap().doc.id;
        std::fs::remove_file(&path).unwrap();
        s.execute("layer.smartObjects.updateChanged", json!({})).unwrap();
        assert_eq!(s.missing_links().len(), 1);
        s.close(0);
        std::fs::write(&path, png(10, 10, "#0000ff")).unwrap();
        let bytes = std::fs::read(&saved).unwrap();
        crate::file_cmds::open_bytes_as(&mut s, "doc.pcraft", &bytes, None, Some(saved.to_string_lossy().into_owned())).unwrap();
        assert_eq!(s.active().unwrap().doc.id, id, "the saved document keeps its id");
        assert!(s.missing_links().is_empty(), "nothing looked at since it opened");
    }

    #[test]
    fn a_look_started_before_update_changed_does_not_replace_its_result() {
        let d = dir("stale");
        let path = d.join("art.png");
        std::fs::write(&path, png(10, 10, "#ff0000")).unwrap();
        let (mut s, _) = placed(&path);
        s.start_link_scan();
        let t0 = std::time::Instant::now();
        while s.link_scan.as_ref().is_some_and(|l| l.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_none()) {
            assert!(t0.elapsed().as_secs() < 10, "the look never finished");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        std::fs::remove_file(&path).unwrap();
        s.execute("layer.smartObjects.updateChanged", json!({})).unwrap();
        assert_eq!(s.missing_links().len(), 1);
        let _ = s.poll_link_scan();
        assert_eq!(s.missing_links().len(), 1, "the earlier look found the file, but it is gone");
    }

    #[test]
    fn a_scan_finished_after_close_cannot_change_a_reopened_document() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("art.png");
        let saved = directory.path().join("doc.pcraft");
        std::fs::write(&path, png(10, 10, "#ff0000")).unwrap();
        let (mut s, layer) = placed(&path);
        s.execute("file.saveACopy", json!({"path": saved.to_string_lossy()})).unwrap();
        let id = s.active().unwrap().doc.id;
        let stored = super::linked_files(&s.active().unwrap().doc)[0].0.clone();
        let scan = std::sync::Arc::new(std::sync::Mutex::new(None));
        s.link_scan = Some(scan.clone());
        s.close(0);
        let bytes = std::fs::read(&saved).unwrap();
        crate::file_cmds::open_bytes_as(&mut s, "doc.pcraft", &bytes, None, Some(saved.to_string_lossy().into_owned())).unwrap();
        assert_eq!(s.active().unwrap().doc.id, id);
        *scan.lock().unwrap() = Some((id.0, vec![(stored.clone(), crate::doc_path::resolve_in(&stored, Some(&saved)).ok(), vec![layer], None)]));
        assert!(s.poll_link_scan().is_none());
        assert!(s.missing_links().is_empty());
    }

    #[test]
    fn a_scan_taken_in_the_old_folder_is_dropped_after_save_as() {
        let old = dir("saveas-old");
        let new = dir("saveas-new");
        std::fs::write(new.join("art.png"), png(10, 10, "#ff0000")).unwrap();
        let (mut s, layer) = placed(&new.join("art.png"));
        s.saved_to(new.join("doc.pcraft").to_string_lossy().into_owned());
        s.execute("layer.smartObjects.relinkToFile", json!({"path": "art.png"})).unwrap();
        s.saved_to(old.join("doc.pcraft").to_string_lossy().into_owned());
        let doc = s.active().unwrap().doc.id.0;
        // The look ran in the old folder, where art.png is not.
        let file = Some(old.join("art.png"));
        s.link_scan = Some(std::sync::Arc::new(std::sync::Mutex::new(Some((doc, vec![("art.png".to_string(), file, vec![layer], None)])))));
        s.saved_to(new.join("doc.pcraft").to_string_lossy().into_owned());
        assert_eq!(s.poll_link_scan().unwrap().unwrap(), json!({"updated": []}));
        assert!(s.missing_links().is_empty());
    }

    #[test]
    fn a_pathless_document_with_a_link_base_follows_and_lists_its_relative_links() {
        // A smart object's contents opened for editing have no file of their own; their relative
        // links resolve against the file they came from (#12239).
        let d = dir("link-base");
        let path = d.join("art.png");
        std::fs::write(&path, png(10, 10, "#ff0000")).unwrap();
        let (mut s, _) = placed(&path);
        s.saved_to(d.join("doc.pcraft").to_string_lossy().into_owned());
        s.execute("layer.smartObjects.relinkToFile", json!({"path": "art.png"})).unwrap();
        let st = s.active_mut().unwrap();
        st.link_base = st.path.take();
        std::fs::remove_file(&path).unwrap();
        s.execute("layer.smartObjects.updateChanged", json!({})).unwrap();
        assert_eq!(s.missing_links(), ["art.png".to_string()].into(), "the deleted file is listed through the link base");
    }

    #[test]
    fn a_document_without_links_lists_none_missing() {
        let d = dir("unlinked");
        let path = d.join("art.png");
        std::fs::write(&path, png(10, 10, "#ff0000")).unwrap();
        let (mut s, id) = placed(&path);
        std::fs::remove_file(&path).unwrap();
        s.execute("layer.smartObjects.updateChanged", json!({})).unwrap();
        assert_eq!(s.missing_links().len(), 1);
        s.execute("layer.delete", json!({"layer": id})).unwrap();
        s.start_link_scan();
        assert!(s.missing_links().is_empty(), "the last linked layer is gone");
    }

    #[test]
    fn a_look_at_links_that_changed_meanwhile_is_dropped() {
        let d = dir("relinked");
        let path = d.join("art.png");
        std::fs::write(&path, png(10, 10, "#ff0000")).unwrap();
        let (mut s, layer) = placed(&path);
        let doc = s.active().unwrap().doc.id.0;
        let stored = super::linked_files(&s.active().unwrap().doc)[0].0.clone();
        let inject = |s: &mut Session, file: &str| {
            let resolved = crate::doc_path::resolve_in(file, None).ok();
            let scan = std::sync::Arc::new(std::sync::Mutex::new(Some((doc, vec![(file.to_string(), resolved, vec![layer], None)]))));
            s.link_scan = Some(scan);
        };
        // Taken before a relink: its file is no longer linked.
        inject(&mut s, &d.join("before-relink.png").to_string_lossy());
        assert_eq!(s.poll_link_scan().unwrap().unwrap(), json!({"updated": []}));
        assert!(s.missing_links().is_empty(), "a file no longer linked is not listed");
        // Taken of the current links: applied.
        inject(&mut s, &stored);
        s.poll_link_scan().unwrap().unwrap();
        assert_eq!(s.missing_links(), [stored].into());
    }

    #[test]
    fn a_background_look_updates_changed_files() {
        let d = dir("scan");
        let path = d.join("art.png");
        std::fs::write(&path, png(10, 10, "#ff0000")).unwrap();
        let (mut s, id) = placed(&path);
        let look = |s: &mut Session| {
            s.start_link_scan();
            let t0 = std::time::Instant::now();
            loop {
                if let Some(r) = s.poll_link_scan() {
                    return r.unwrap();
                }
                assert!(t0.elapsed().as_secs() < 10, "the look never finished");
                std::thread::yield_now();
            }
        };
        assert_eq!(look(&mut s), json!({"updated": []}));
        save(&path, &png(10, 10, "#0000ff"));
        assert_eq!(look(&mut s), json!({"updated": [id]}));
        assert!(is(centre(&s), BLUE));
        assert!(s.link_scan.is_none());
    }

    #[test]
    fn a_refresh_waits_for_a_running_job_on_the_document() {
        let d = dir("job");
        let path = d.join("art.png");
        std::fs::write(&path, png(10, 10, "#ff0000")).unwrap();
        let (mut s, id) = placed(&path);
        s.execute("layer.smartObjects.updateChanged", json!({})).unwrap();
        let (release, job) = gated_job(&mut s);
        save(&path, &png(10, 10, "#0000ff"));
        let snapshot = s.active().unwrap().doc.clone();
        // The path the desktop app's timer takes: it doesn't go through the command conflict check.
        assert_eq!(super::update_changed(&mut s, &json!({})).unwrap(), json!({"updated": []}));
        assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &snapshot), "the job's snapshot must stay in place");
        release.send(()).unwrap();
        s.wait_job(job).unwrap();
        // The job finished; the change that came meanwhile is picked up exactly once.
        assert_eq!(s.execute("layer.smartObjects.updateChanged", json!({})).unwrap(), json!({"updated": [id]}));
        assert!(is(centre(&s), BLUE));
        assert_eq!(s.execute("layer.smartObjects.updateChanged", json!({})).unwrap(), json!({"updated": []}));
    }

    #[test]
    fn a_job_on_another_document_does_not_hold_up_a_refresh() {
        let d = dir("job-other");
        let path = d.join("art.png");
        std::fs::write(&path, png(10, 10, "#ff0000")).unwrap();
        let (mut s, id) = placed(&path);
        s.execute("layer.smartObjects.updateChanged", json!({})).unwrap();
        s.execute("file.new", json!({"width": 10, "height": 10})).unwrap();
        let (release, job) = gated_job(&mut s);
        s.set_active(0);
        save(&path, &png(10, 10, "#0000ff"));
        assert_eq!(super::update_changed(&mut s, &json!({})).unwrap(), json!({"updated": [id]}));
        assert!(is(centre(&s), BLUE));
        release.send(()).unwrap();
        s.wait_job(job).unwrap();
    }

    /// A background job that locks the active document until something is sent on the returned
    /// sender.
    fn gated_job(s: &mut Session) -> (std::sync::mpsc::Sender<()>, crate::jobs::JobId) {
        let (release, gate) = std::sync::mpsc::channel::<()>();
        let r = s.start_job("test.gated", json!({}), "Gated job", true, move |_| gate.recv().map_err(|_| EngineError::Cancelled), |_, ()| Ok(json!(null)));
        match r.unwrap() {
            crate::jobs::Started::Job(j) => (release, j),
            other => panic!("expected a background job, got {other:?}"),
        }
    }
}
