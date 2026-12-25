//! Background autosave and crash recovery.

use crate::common;
use std::sync::Arc;

use common::*;
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{DocId, Document};
use photocraft_format::*;

#[test]
fn autosave_then_recover() {
    let dir = temp_dir("recovery");
    let mut doc = Document::new("Autosave recovery", photocraft_geom::Size::new(8, 6), ColorMode::Rgb, SampleType::U16);
    doc.icc_profile = Some(blob(1, 500));
    let mut paint = photocraft_doc::Layer::raster("Paint", doc.pixel_format());
    let pixels = paint.surface_mut().unwrap();
    pixels.write_pixel(2, 3, &[0.25, 0.5, 0.75, 1.0]);
    pixels.write_pixel(-1, 3, &[1.0, 0.25, 0.5, 0.5]);
    let mut mask = photocraft_doc::LayerMask::hide_all();
    mask.surface.write_pixel(2, 3, &[0.5]);
    paint.mask = Some(mask);
    doc.layers.push(paint);
    let doc = Arc::new(doc);
    let saver = Autosaver::new(&dir, "doc-1");
    saver.request(doc.clone(), 7, Some("/work/a.pcraft".into()), SaveOptions::default());
    let r = saver.flush().expect("a save ran");
    let stats = r.unwrap();
    assert!(stats.tiles_written >= 3 && stats.blobs_written > 0, "autosave writes both paint tiles, the mask tile and the ICC blob");
    let entries = list_recovery(&dir);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].info.revision, 7);
    assert_eq!(entries[0].info.original_path.as_deref(), Some("/work/a.pcraft"));
    assert_eq!(entries[0].info.document_name, "Autosave recovery");
    assert_eq!(recover(&entries[0]).unwrap(), *doc);
    discard_recovery(&dir, &entries[0]).unwrap();
    assert!(list_recovery(&dir).is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

/// A recovered document opened from a multi-frame GIF comes back at its original path with its
/// frame count, so File › Save still goes through Save As rather than writing one frame over
/// the animation (#5733).
#[test]
fn recovery_keeps_the_source_image_count() {
    let dir = temp_dir("recovery-source-images");
    let mut doc = Document::new("Animation recovery", photocraft_geom::Size::new(8, 8), ColorMode::Rgb, SampleType::U8);
    let mut layer = photocraft_doc::Layer::raster("Pixels", doc.pixel_format());
    layer.surface_mut().unwrap().write_pixel(3, 4, &[1.0, 0.0, 0.0, 1.0]);
    doc.layers.push(layer);
    doc.file_encoding.source_images = Some(4);
    let saver = Autosaver::new(&dir, "gif-1");
    saver.request(Arc::new(doc), 1, Some("/work/anim.gif".into()), SaveOptions::default());
    saver.flush().expect("a save ran").unwrap();
    let entries = list_recovery(&dir);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].info.original_path.as_deref(), Some("/work/anim.gif"));
    assert_eq!(recover(&entries[0]).unwrap().file_encoding.source_images, Some(4));
    std::fs::remove_dir_all(dir).unwrap();
}

/// Autosaves are unsaved documents: on Unix the folders the autosaver makes are owner-only, and a
/// recovery folder that already exists keeps its mode.
#[cfg(unix)]
#[test]
fn the_autosaver_makes_owner_only_folders() {
    use std::os::unix::fs::PermissionsExt as _;
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    let base = temp_dir("recovery-modes");
    let doc = Arc::new(rich_doc(ColorMode::Rgb, SampleType::U8));
    // A recovery folder that doesn't exist yet is made with the first autosave, owner-only like
    // its bundle.
    let new = base.join("new");
    let saver = Autosaver::new(&new, "doc-1");
    saver.request(doc.clone(), 1, None, SaveOptions::default());
    saver.flush().expect("a save ran").unwrap();
    assert_eq!(mode(&new), 0o700);
    assert_eq!(mode(&new.join("doc-1.pcraft")), 0o700);
    // A folder that already exists keeps its mode; the bundle made inside it is owner-only.
    let old = base.join("old");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::set_permissions(&old, std::fs::Permissions::from_mode(0o755)).unwrap();
    let saver = Autosaver::new(&old, "doc-1");
    saver.request(doc, 1, None, SaveOptions::default());
    saver.flush().expect("a save ran").unwrap();
    assert_eq!(mode(&old), 0o755);
    assert_eq!(mode(&old.join("doc-1.pcraft")), 0o700);
    std::fs::remove_dir_all(base).unwrap();
}

/// A queued snapshot can fail later; callers must observe and retry that revision.
#[test]
fn background_save_outcomes_report_failure_then_recovery() {
    let root = temp_dir("retry-failed-write");
    let blocked = root.join("recovery");
    std::fs::write(&blocked, b"not a directory").unwrap();
    // Not dropped on a failure: dropping joins the worker, which waits for a write in progress,
    // so a stuck write would hold the test past its own bound until nextest kills it.
    let saver = std::mem::ManuallyDrop::new(Autosaver::new(&blocked, "doc"));
    let mut doc = Document::new("Autosave retry", photocraft_geom::Size::new(8, 8), ColorMode::Rgb, SampleType::U8);
    let mut layer = photocraft_doc::Layer::raster("Pixels", doc.pixel_format());
    layer.surface_mut().unwrap().write_pixel(3, 4, &[1.0, 0.0, 0.0, 1.0]);
    doc.layers.push(layer);
    let doc = Arc::new(doc);
    saver.request_checked(doc.clone(), 7, None, SaveOptions::default()).unwrap();

    // The bound turns a worker that never reports into a failure instead of a hang. Writes still
    // flush to disk. The old rich fixture took over 30 s on a busy Windows runner, so keep the
    // generous deadline below the nextest CI profile's 10-minute limit.
    const PATIENCE: std::time::Duration = std::time::Duration::from_secs(5 * 60);
    let receive = |saver: &Autosaver| {
        let deadline = std::time::Instant::now() + PATIENCE;
        while std::time::Instant::now() < deadline {
            if let Some(outcome) = saver.take_completed().into_iter().next() {
                return outcome;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("autosave worker did not report its completed write within {PATIENCE:?}");
    };
    let (revision, result) = receive(&saver);
    assert_eq!(revision, 7);
    assert!(result.is_err(), "the recovery location is not a directory");

    std::fs::remove_file(&blocked).unwrap();
    std::fs::create_dir(&blocked).unwrap();
    saver.request_checked(doc.clone(), 7, None, SaveOptions::default()).unwrap();
    let (revision, result) = receive(&saver);
    assert_eq!(revision, 7);
    result.unwrap();
    let entries = list_recovery(&blocked);
    assert_eq!(entries.len(), 1);
    assert_eq!(recover(&entries[0]).unwrap(), *doc);
    drop(std::mem::ManuallyDrop::into_inner(saver));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn repeated_autosaves_are_incremental_and_coalesced() {
    let dir = temp_dir("coalesce");
    let saver = Autosaver::new(&dir, "k");
    let mut doc = Document::new("Coalesced autosave", photocraft_geom::Size::new(12, 8), ColorMode::Rgb, SampleType::U8);
    let mut background = photocraft_doc::Layer::raster("Unchanged", doc.pixel_format());
    background.surface_mut().unwrap().write_pixel(6, 3, &[0.0, 1.0, 0.0, 1.0]);
    doc.layers.push(background);
    let edits = photocraft_doc::Layer::raster("Edits", doc.pixel_format());
    let edits_id = edits.id;
    doc.layers.push(edits);
    for i in 0..5 {
        doc.layer_mut(edits_id).unwrap().surface_mut().unwrap().write_pixel(i, 0, &[1.0, 0.0, 0.0, 1.0]);
        saver.request(Arc::new(doc.clone()), i as u64, None, SaveOptions::default());
    }
    saver.flush().unwrap().unwrap();
    let e = list_recovery(&dir);
    assert_eq!(e[0].info.revision, 4, "newest snapshot wins");
    assert_eq!(recover(&e[0]).unwrap(), doc);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn discard_removes_everything() {
    let dir = temp_dir("discard");
    let mut doc = Document::new("Discard", photocraft_geom::Size::new(8, 8), ColorMode::Grayscale, SampleType::U8);
    let mut layer = photocraft_doc::Layer::raster("Pixels", doc.pixel_format());
    layer.surface_mut().unwrap().write_pixel(2, 2, &[0.5, 1.0]);
    doc.layers.push(layer);
    let key = "x y/z";
    save_once(&dir, key, doc.clone());

    let saver = Autosaver::new(&dir, key);
    let bundle = saver.bundle_path();
    assert_eq!(bundle, dir.join("x_y_z.pcraft"));
    let sidecar = bundle.with_extension("json");
    assert!(bundle.is_dir() && sidecar.is_file(), "discard starts with a saved recovery entry");
    doc.layers[0].surface_mut().unwrap().write_pixel(3, 2, &[0.75, 1.0]);
    saver.request_checked(Arc::new(doc), 2, None, SaveOptions::default()).unwrap();
    saver.discard().unwrap();
    assert!(list_recovery(&dir).is_empty());
    assert!(!bundle.exists());
    assert!(!sidecar.exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn list_ignores_junk() {
    let dir = temp_dir("junk");
    std::fs::write(dir.join("bogus.json"), b"{}").unwrap();
    std::fs::write(dir.join("other.txt"), b"x").unwrap();
    assert!(list_recovery(&dir).is_empty());
    assert!(list_recovery(&dir.join("missing")).is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

/// Save one snapshot under `key` and wait for it.
fn save_once(dir: &std::path::Path, key: &str, doc: Document) {
    let saver = Autosaver::new(dir, key);
    saver.request(Arc::new(doc), 1, None, SaveOptions::default());
    saver.flush().unwrap().unwrap();
}

/// The recovered documents by entry key, ids cleared (they're reassigned on open).
fn recovered(store: &RecoveryStore) -> std::collections::BTreeMap<String, Document> {
    store
        .recover()
        .into_iter()
        .map(|(e, mut doc)| {
            doc.id = DocId(0);
            (e.info.key, doc)
        })
        .collect()
}

fn same(mut doc: Document) -> Document {
    doc.id = DocId(0);
    doc
}

#[test]
fn recovered_entries_survive_a_second_crash_until_saved_or_closed() {
    let dir = temp_dir("second-crash");
    let snapshot = |id, x, mode| {
        let mut doc = Document::new("Second crash", photocraft_geom::Size::new(12, 8), mode, SampleType::U8);
        doc.id = DocId(id);
        let mut layer = photocraft_doc::Layer::raster("Pixels", doc.pixel_format());
        layer.surface_mut().unwrap().write_pixel(x, 0, &[1.0; 4]);
        doc.layers.push(layer);
        doc
    };
    let (a, b) = (snapshot(1, 3, ColorMode::Rgb), snapshot(2, 5, ColorMode::Grayscale));
    // Launch 1 autosaves two unsaved documents, then crashes (dropping waits for the writes).
    {
        let mut launch = RecoveryStore::new(&dir);
        launch.autosave(&Arc::new(a.clone()), 4, None);
        launch.autosave(&Arc::new(b.clone()), 6, Some("/work/b.pcraft".into()));
    }
    assert_eq!(list_recovery(&dir).len(), 2);
    // Launch 2 recovers both and crashes before its first autosave: nothing may be lost.
    let keys: Vec<String> = {
        let mut launch = RecoveryStore::new(&dir);
        let docs = recovered(&launch);
        assert_eq!(docs.len(), 2);
        assert_eq!(list_recovery(&dir).len(), 2, "recovering must not delete the entries");
        for (i, key) in docs.keys().enumerate() {
            launch.adopt(10 + i as u64, key);
        }
        docs.into_keys().collect()
    };
    // Launch 3 still has both, pixels intact; one is edited and autosaved, the other closed.
    let mut edited = a.clone();
    edited.id = DocId(20);
    edited.layers[0].surface_mut().unwrap().write_pixel(9, 0, &[1.0; 4]);
    {
        let mut launch = RecoveryStore::new(&dir);
        let docs = recovered(&launch);
        assert_eq!(docs.values().cloned().collect::<Vec<_>>(), vec![same(a.clone()), same(b.clone())]);
        launch.adopt(20, &keys[0]);
        launch.adopt(21, &keys[1]);
        launch.autosave(&Arc::new(edited.clone()), 9, None);
        launch.discard(21).unwrap();
        assert_eq!(list_recovery(&dir).len(), 1, "closing removes the adopted entry");
    }
    // The autosave replaced the adopted entry in place: no duplicate, newest content.
    let entries = list_recovery(&dir);
    assert_eq!(entries.len(), 1);
    assert_eq!((entries[0].info.key.as_str(), entries[0].info.revision), (keys[0].as_str(), 9));
    // Launch 4 recovers it once more and saves it: the entry goes.
    let mut launch = RecoveryStore::new(&dir);
    assert_eq!(recovered(&launch).into_values().collect::<Vec<_>>(), vec![same(edited)]);
    launch.adopt(30, &keys[0]);
    launch.discard(30).unwrap();
    assert!(list_recovery(&dir).is_empty());
    drop(launch);
    std::fs::remove_dir_all(dir).unwrap();
}

/// #3438: a session about to end without asking (its window's graphics device was lost) writes
/// everything queued before it returns, so the next launch recovers it.
#[test]
fn flush_writes_every_queued_autosave_before_returning() {
    let dir = temp_dir("flush");
    let snapshot = |id, x, mode| {
        let mut doc = Document::new("Queued autosave", photocraft_geom::Size::new(8, 8), mode, SampleType::U8);
        doc.id = DocId(id);
        let mut layer = photocraft_doc::Layer::raster("Pixels", doc.pixel_format());
        layer.surface_mut().unwrap().write_pixel(x, 0, &[1.0; 4]);
        doc.layers.push(layer);
        doc
    };
    let (a, b) = (snapshot(1, 3, ColorMode::Rgb), snapshot(2, 5, ColorMode::Grayscale));
    let mut store = RecoveryStore::new(&dir);
    store.autosave_checked(&Arc::new(a.clone()), 4, None).unwrap();
    store.autosave_checked(&Arc::new(b.clone()), 6, Some("/work/b.pcraft".into())).unwrap();
    let mut done = store.flush();
    done.sort_by_key(|(id, ..)| *id);
    assert_eq!(done, vec![(1, 4, Ok(())), (2, 6, Ok(()))]);
    // On disk while the store is still alive, not only once it is dropped.
    let docs = recovered(&RecoveryStore::new(&dir));
    assert_eq!(docs.len(), 2);
    assert!(docs.values().any(|d| *d == same(a.clone())) && docs.values().any(|d| *d == same(b.clone())));
    // A later autosave (trying a failed write again) starts a new worker on the same entry.
    let newer = snapshot(1, 4, ColorMode::Rgb);
    store.autosave_checked(&Arc::new(newer.clone()), 5, None).unwrap();
    assert_eq!(store.flush(), vec![(1, 5, Ok(()))]);
    let docs = recovered(&RecoveryStore::new(&dir));
    assert_eq!(docs.len(), 2, "the same entry, not a new one");
    assert!(docs.values().any(|d| *d == same(newer.clone())) && !docs.values().any(|d| *d == same(a.clone())));
    drop(store);
    std::fs::remove_dir_all(dir).unwrap();
}

/// #6464 review: a document saved or closed after a flush (the app stayed open because a recovery
/// write failed) still has its entry removed, so it doesn't come back at the next launch.
#[test]
fn discard_after_flush_removes_the_entry() {
    let snapshot = |id, x| {
        let mut doc = Document::new("Discard after flush", photocraft_geom::Size::new(8, 8), ColorMode::Rgb, SampleType::U8);
        doc.id = DocId(id);
        let mut layer = photocraft_doc::Layer::raster("Pixels", doc.pixel_format());
        layer.surface_mut().unwrap().write_pixel(x, 0, &[1.0, 0.0, 0.0, 1.0]);
        doc.layers.push(layer);
        Arc::new(doc)
    };
    let dir = temp_dir("discard-after-flush");
    let mut store = RecoveryStore::new(&dir);
    store.autosave_checked(&snapshot(1, 3), 4, None).unwrap();
    assert_eq!(store.flush(), vec![(1, 4, Ok(()))]);
    assert_eq!(list_recovery(&dir).len(), 1);
    store.discard(1).unwrap();
    assert!(list_recovery(&dir).is_empty(), "the flushed document's entry is gone");
    // And after a retry wrote the entry again through a new worker.
    store.autosave_checked(&snapshot(2, 5), 6, None).unwrap();
    assert_eq!(store.flush(), vec![(2, 6, Ok(()))]);
    store.autosave_checked(&snapshot(2, 6), 7, None).unwrap();
    assert_eq!(store.flush(), vec![(2, 7, Ok(()))]);
    assert_eq!(list_recovery(&dir).len(), 1, "one entry per document");
    store.discard(2).unwrap();
    assert!(list_recovery(&dir).is_empty());
    drop(store);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn new_documents_never_overwrite_surviving_entries() {
    let snapshot = |x, mode| {
        let mut doc = Document::new("Recovery collision", photocraft_geom::Size::new(12, 8), mode, SampleType::U8);
        doc.id = DocId(1);
        let mut layer = photocraft_doc::Layer::raster("Pixels", doc.pixel_format());
        layer.surface_mut().unwrap().write_pixel(x, 0, &[1.0; 4]);
        doc.layers.push(layer);
        doc
    };
    let dir = temp_dir("collision");
    // An earlier launch (including builds that keyed entries by bare document id) left `doc-1`.
    let old = snapshot(3, ColorMode::Rgb);
    save_once(&dir, "doc-1", old.clone());
    // A store from another launch left an entry for its own document 1 too.
    let other = snapshot(6, ColorMode::Grayscale);
    RecoveryStore::new(&dir).autosave(&Arc::new(other.clone()), 2, None);
    assert_eq!(list_recovery(&dir).len(), 2);
    // This launch adopts `doc-1` for its document 5, and its own new document 1 autosaves.
    let fresh = snapshot(8, ColorMode::Rgb);
    {
        let mut launch = RecoveryStore::new(&dir);
        launch.adopt(5, "doc-1");
        launch.autosave(&Arc::new(fresh.clone()), 3, None);
    }
    let docs = recovered(&RecoveryStore::new(&dir));
    assert_eq!(docs.len(), 3, "the new document got an entry of its own");
    assert_eq!(docs.get("doc-1"), Some(&same(old)), "the adopted entry is untouched");
    assert!(docs.values().any(|d| *d == same(other.clone())));
    assert!(docs.values().any(|d| *d == same(fresh.clone())));
    // Closing the new document removes only its own entry.
    let mut launch = RecoveryStore::new(&dir);
    launch.adopt(5, "doc-1");
    launch.autosave(&Arc::new(fresh), 3, None);
    launch.discard(1).unwrap();
    assert_eq!(list_recovery(&dir).len(), 3);
    launch.discard(5).unwrap();
    assert_eq!(list_recovery(&dir).len(), 2);
    drop(launch);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sidecars_cannot_point_at_other_bundles() {
    let dir = temp_dir("sidecar-key");
    let inner = dir.join("Recovery");
    save_once(&dir, "outside", rich_doc(ColorMode::Rgb, SampleType::U8));
    save_once(&inner, "k", rich_doc(ColorMode::Rgb, SampleType::U8));
    let info = std::fs::read_to_string(inner.join("k.json")).unwrap();
    // A copied sidecar (its name isn't its key) and one whose key leaves the directory.
    std::fs::write(inner.join("copy.json"), &info).unwrap();
    std::fs::write(inner.join("escape.json"), info.replace("\"k\"", "\"../outside\"")).unwrap();
    let entries = list_recovery(&inner);
    assert_eq!(entries.iter().map(|e| e.info.key.as_str()).collect::<Vec<_>>(), ["k"]);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Once the manifest is committed the save has succeeded: an unreferenced object that cannot be
/// removed (here a folder squatting on a tile name, like a locked or vanished file) must not turn
/// the directory save (autosave's path) into a reported failure.
#[test]
fn failed_cleanup_after_commit_does_not_fail_the_save() {
    let dir = temp_dir("cleanup-best-effort").join("doc.pcraft");
    std::fs::create_dir_all(&dir).unwrap();
    let mut doc = Document::new("Cleanup", photocraft_geom::Size::new(8, 8), ColorMode::Rgb, SampleType::U8);
    let mut layer = photocraft_doc::Layer::raster("Pixels", doc.pixel_format());
    layer.surface_mut().unwrap().write_pixel(3, 4, &[1.0, 0.0, 0.0, 1.0]);
    doc.layers.push(layer);
    let mut w = PcraftWriter::new();
    let first = w.save_dir(&doc, &dir, &SaveOptions::default()).unwrap();
    assert_eq!(first.tiles_written, 1);
    let tiles = dir.join("tiles");
    let stale = std::fs::read_dir(&tiles).unwrap().next().unwrap().unwrap().path();
    let stuck = tiles.join("0000000000000000000000000000000000000000000000000000000000000000.zst").join("inner");
    std::fs::create_dir_all(&stuck).unwrap();

    doc.layers[0].surface_mut().unwrap().write_pixel(3, 4, &[0.0, 1.0, 0.0, 1.0]);
    let stats = w.save_dir(&doc, &dir, &SaveOptions::default()).expect("the committed save reports success");
    assert_eq!(stats.objects_removed, 1, "the obsolete tile was collected");
    assert!(!stale.exists());
    assert!(stuck.is_dir(), "the non-file entry was left intact");
    assert_eq!(load_path(&dir).unwrap(), doc);
    std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
}

/// #9034: while a document's autosave replaces its entry, a listing (another launch's recovery
/// prompt, or the launch's own check after closing a second document) sees that entry exactly
/// once. On Windows the sidecar used to be replaced through `ReplaceFileW`, which moves the old
/// sidecar to a backup name before moving the new one in: a listing in between found the bundle
/// without a sidecar and listed it a second time (or, the other way round, not at all).
#[test]
fn a_listing_during_an_autosave_sees_the_entry_exactly_once() {
    let dir = temp_dir("listing-during-autosave");
    let doc = Document::new("Busy", photocraft_doc::Size { width: 4, height: 4 }, ColorMode::Rgb, SampleType::U8);
    save_once(&dir, "busy", doc.clone());
    let doc = Arc::new(doc);
    let saver = Autosaver::new(&dir, "busy");
    let listed_revision = || {
        let entries = list_recovery(&dir);
        let [entry] = entries.as_slice() else { panic!("expected one entry during autosave: {entries:?}") };
        assert_eq!(entry.info.key, "busy");
        entry.info.revision
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5 * 60);
    // Each replacement is another opportunity to observe a transient missing sidecar.
    for revision in 2..=200 {
        saver.request_checked(doc.clone(), revision, None, SaveOptions::default()).unwrap();
        loop {
            let completed = saver.take_completed();
            // List on this thread while the autosave worker writes. The preceding sidecar or
            // its replacement supplies the revision. A sidecar-less fallback reports zero.
            let listed = listed_revision();
            match completed.as_slice() {
                [] => {
                    assert!((revision - 1..=revision).contains(&listed), "listed revision {listed} while writing {revision}");
                    assert!(std::time::Instant::now() < deadline, "autosave did not complete revision {revision}");
                }
                [(written, result)] => {
                    assert_eq!(*written, revision);
                    result.as_ref().unwrap();
                    assert_eq!(listed, revision, "the completed replacement is visible");
                    break;
                }
                _ => panic!("expected one completed write: {completed:?}"),
            }
        }
    }
    assert!(saver.flush().is_some_and(|r| r.is_ok()));
    std::fs::remove_dir_all(dir).unwrap();
}

/// A small document with one pixel at `x`.
fn marked(id: u64, x: i32) -> Document {
    let mut doc = Document::new("Shared folder", photocraft_geom::Size::new(12, 8), ColorMode::Rgb, SampleType::U8);
    doc.id = DocId(id);
    let mut layer = photocraft_doc::Layer::raster("Pixels", doc.pixel_format());
    layer.surface_mut().unwrap().write_pixel(x, 0, &[1.0; 4]);
    doc.layers.push(layer);
    doc
}

/// Runs only as the child of the ownership tests: another PhotoCraft with a document open. It
/// claims what the folder holds, or autosaves a document of its own, says so, and then keeps
/// running until its standard input closes or it is killed.
#[test]
fn another_photocraft() {
    use std::io::{Read, Write};
    let Some(dir) = std::env::var_os("PHOTOCRAFT_TEST_RECOVERY_OWNER") else { return };
    let mut store = RecoveryStore::new(std::path::PathBuf::from(dir));
    let (claimed, _) = store.claim();
    if claimed.is_empty() {
        store.autosave(&Arc::new(marked(7, 3)), 1, None);
        assert!(store.flush().iter().all(|(.., r)| r.is_ok()));
    }
    println!("\nowner-ready {}", claimed.len());
    std::io::stdout().flush().unwrap();
    let _ = std::io::stdin().read_to_end(&mut Vec::new());
    // Nothing is discarded: this is a crash, whichever way it ends.
    std::process::exit(0);
}

/// Another PhotoCraft process on `dir`, ready; the number is how many entries it took over.
fn start_another(dir: &std::path::Path) -> (std::process::Child, usize) {
    use std::io::BufRead;
    use std::process::{Command, Stdio};
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "autosave::another_photocraft", "--nocapture"])
        .env("PHOTOCRAFT_TEST_RECOVERY_OWNER", dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let lines = std::io::BufReader::new(child.stdout.take().unwrap()).lines();
    let ready = lines.map_while(|l| l.ok()).find_map(|l| l.strip_prefix("owner-ready ").map(|n| n.parse().unwrap()));
    (child, ready.expect("the other process started"))
}

fn end(mut child: std::process::Child) {
    child.kill().unwrap();
    child.wait().unwrap();
}

/// A second PhotoCraft on the same folder must leave the documents open in the first one alone:
/// it used to recover them too, and closing its copies deleted the first one's only recovery data.
#[test]
fn a_running_photocrafts_entries_are_not_taken_over_until_it_is_gone() {
    let dir = temp_dir("owned-elsewhere");
    let (first, claimed) = start_another(&dir);
    assert_eq!(claimed, 0);
    assert_eq!(list_recovery(&dir).len(), 1);
    let key = list_recovery(&dir)[0].info.key.clone();

    let mut second = RecoveryStore::new(&dir);
    let (offered, elsewhere) = second.claim();
    assert!(offered.is_empty() && elsewhere, "the first process has the document open");
    // Even an entry adopted anyway stays the first process's.
    assert!(!second.adopt(40, &key));
    second.autosave(&Arc::new(marked(40, 5)), 2, None);
    assert!(second.flush().iter().all(|(.., r)| r.is_ok()));
    assert_eq!(list_recovery(&dir).len(), 2, "the second process autosaves under a key of its own");
    second.discard(40).unwrap();
    let left = list_recovery(&dir);
    assert_eq!(left.iter().map(|e| &e.info.key).collect::<Vec<_>>(), [&key], "closing the document here keeps the first process's entry");

    // The first process dies; its lock file stays and means nothing.
    end(first);
    assert!(dir.join(format!("{key}.lock")).is_file());
    let (offered, elsewhere) = second.claim();
    assert!(!elsewhere);
    assert_eq!(offered.len(), 1, "now it is recoverable");
    assert_eq!(recover(&offered[0]).unwrap().layers[0].surface().unwrap().pixel(3, 0), [1.0; 4]);
    assert!(second.claim().0.is_empty(), "offered once");
    // Owned here now, it is removed with its document, and the lock file with the store.
    assert!(second.adopt(41, &key));
    second.discard(41).unwrap();
    assert!(list_recovery(&dir).is_empty());
    drop(second);
    assert!(!dir.join(format!("{key}.lock")).exists());
    std::fs::remove_dir_all(dir).unwrap();
}

/// Of two launches after a crash, one recovers the documents, and the other finds them again if
/// that one crashes too.
#[test]
fn only_one_of_two_launches_recovers_an_entry() {
    let dir = temp_dir("claimed-once");
    save_once(&dir, "crashed", marked(1, 3));
    let (first, claimed) = start_another(&dir);
    assert_eq!(claimed, 1, "an entry without a lock file, as older versions leave, is recovered");
    let mut second = RecoveryStore::new(&dir);
    assert!(second.claim().0.is_empty());
    end(first);
    assert_eq!(second.claim().0.len(), 1);
    drop(second);
    std::fs::remove_dir_all(dir).unwrap();
}

/// An entry that could not be removed stays owned: the next autosave of its document may write it
/// again, and another PhotoCraft must not have taken it by then.
#[test]
fn an_entry_that_could_not_be_removed_stays_owned() {
    let dir = temp_dir("removal-fails");
    let doc = Arc::new(marked(60, 3));
    let mut store = RecoveryStore::new(&dir);
    store.autosave(&doc, 1, None);
    assert!(store.flush().iter().all(|(.., r)| r.is_ok()));
    let key = list_recovery(&dir)[0].info.key.clone();
    let (bundle, aside, lock) = (dir.join(format!("{key}.pcraft")), dir.join("aside"), dir.join(format!("{key}.lock")));
    // A file where the bundle's folder should be makes the removal fail on every system.
    std::fs::rename(&bundle, &aside).unwrap();
    std::fs::write(&bundle, b"in the way").unwrap();
    assert!(store.discard(60).is_err());
    std::fs::remove_file(&bundle).unwrap();
    std::fs::rename(&aside, &bundle).unwrap();

    let mut other = RecoveryStore::new(&dir);
    let (offered, elsewhere) = other.claim();
    assert!(offered.is_empty() && elsewhere, "the entry is still there and still the first store's");
    store.autosave(&doc, 2, None);
    assert!(store.flush().iter().all(|(.., r)| r.is_ok()));
    assert_eq!(list_recovery(&dir).iter().map(|e| (e.info.key.as_str(), e.info.revision)).collect::<Vec<_>>(), [(key.as_str(), 2)]);
    // Once it can be removed, it is, and the lock goes with the store.
    store.discard(60).unwrap();
    assert!(list_recovery(&dir).is_empty());
    drop((store, other));
    assert!(!lock.exists());
    std::fs::remove_dir_all(dir).unwrap();
}

/// A recovered entry that can't be removed when its document is saved or closed isn't forgotten: it
/// would be offered again at the next launch.
#[test]
fn a_recovered_entry_that_could_not_be_removed_is_removed_later() {
    for later in ["the document's next discard", "another document's discard", "the end"] {
        let dir = temp_dir("removal-later");
        save_once(&dir, "work", marked(1, 3));
        let mut store = RecoveryStore::new(&dir);
        assert_eq!(store.claim().0.len(), 1);
        store.adopt(70, "work");
        let (bundle, aside) = (dir.join("work.pcraft"), dir.join("aside"));
        std::fs::rename(&bundle, &aside).unwrap();
        std::fs::write(&bundle, b"in the way").unwrap();
        assert!(store.discard(70).is_err());
        std::fs::remove_file(&bundle).unwrap();
        std::fs::rename(&aside, &bundle).unwrap();
        // The document is still open: its autosave replaces the old snapshot, not joins it.
        store.autosave(&Arc::new(marked(70, 9)), 2, None);
        assert!(store.flush().iter().all(|(.., r)| r.is_ok()));
        assert_eq!(list_recovery(&dir).iter().map(|e| (e.info.key.as_str(), e.info.revision)).collect::<Vec<_>>(), [("work", 2)]);
        // Closed, while its entry can't be removed again.
        std::fs::rename(&bundle, &aside).unwrap();
        std::fs::write(&bundle, b"in the way").unwrap();
        assert!(store.discard(70).is_err());
        std::fs::remove_file(&bundle).unwrap();
        std::fs::rename(&aside, &bundle).unwrap();
        match later {
            "the document's next discard" => store.discard(70).unwrap(),
            "another document's discard" => store.discard(71).unwrap(),
            _ => {}
        }
        assert_eq!(list_recovery(&dir).is_empty(), later != "the end", "{later}");
        drop(store);
        assert!(list_recovery(&dir).is_empty(), "{later}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// Recovery that was cancelled leaves its entries to another PhotoCraft instead of keeping their
/// locks until this one quits.
#[test]
fn an_entry_that_was_never_opened_can_be_given_back() {
    let dir = temp_dir("given-back");
    save_once(&dir, "opened", marked(1, 3));
    save_once(&dir, "cancelled", marked(2, 5));
    let (mut store, mut other) = (RecoveryStore::new(&dir), RecoveryStore::new(&dir));
    assert_eq!(store.claim().0.len(), 2);
    store.adopt(80, "opened");
    store.unclaim("opened");
    store.unclaim("cancelled");
    assert!(store.claim().0.is_empty(), "not offered here again");
    let (offered, elsewhere) = other.claim();
    assert_eq!(offered.iter().map(|e| e.info.key.as_str()).collect::<Vec<_>>(), ["cancelled"]);
    assert!(elsewhere, "an open document's entry stays its store's");
    drop((store, other));
    std::fs::remove_dir_all(dir).unwrap();
}

/// An entry adopted while its lock file was unusable may belong to another PhotoCraft by the time
/// the lock works again. It is then neither written nor removed here.
#[test]
fn an_entry_adopted_without_a_lock_is_left_to_a_later_owner() {
    for autosaved in [false, true] {
        let dir = temp_dir("owner-later");
        save_once(&dir, "work", marked(1, 3));
        let lock = dir.join("work.lock");
        std::fs::create_dir(&lock).unwrap();
        let (mut store, mut other) = (RecoveryStore::new(&dir), RecoveryStore::new(&dir));
        assert_eq!(store.claim().0.len(), 1);
        store.adopt(90, "work");
        if autosaved {
            store.autosave(&Arc::new(marked(90, 9)), 2, None);
            assert!(store.flush().iter().all(|(.., r)| r.is_ok()));
        }
        std::fs::remove_dir(&lock).unwrap();
        assert_eq!(other.claim().0.len(), 1);
        let theirs = list_recovery(&dir)[0].info.revision;
        if autosaved {
            store.autosave(&Arc::new(marked(90, 9)), 3, None);
            assert!(store.flush().iter().all(|(.., r)| r.is_ok()));
            assert_eq!(list_recovery(&dir).len(), 2, "it autosaves under a key of its own now");
        }
        store.discard(90).unwrap();
        assert_eq!(list_recovery(&dir).iter().map(|e| (e.info.key.as_str(), e.info.revision)).collect::<Vec<_>>(), [("work", theirs)]);
        drop((store, other));
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// While a lock doesn't work, another PhotoCraft can take the entry over, write newer work to it and
/// crash. The newer work stays, to be recovered, whatever this store still wanted to do with the
/// entry, and whether the lock works by then or not.
#[test]
fn newer_work_of_another_photocraft_survives_a_lock_that_did_not_work() {
    for (wanted, works_again) in ["removal, tried again", "removal, tried again at the end", "removal", "adoption", "autosave", "autosave, to its own key"]
        .into_iter()
        .flat_map(|wanted| [(wanted, true), (wanted, false)])
    {
        let dir = temp_dir("lock-regained");
        let mut store = RecoveryStore::new(&dir);
        let autosave = |store: &mut RecoveryStore, doc: Document, revision| {
            store.autosave(&Arc::new(doc), revision, None);
            assert!(store.flush().iter().all(|(.., r)| r.is_ok()), "{wanted}, {works_again}");
        };
        let unlockable = |key: &str| std::fs::create_dir(dir.join(format!("{key}.lock"))).unwrap();
        let key = if wanted == "autosave, to its own key" {
            // The store's keys end in the document's id, so another document's tells this one's.
            autosave(&mut store, marked(1, 1), 1);
            let first = list_recovery(&dir)[0].info.key.clone();
            store.discard(1).unwrap();
            let key = format!("{}2", first.strip_suffix('1').unwrap());
            unlockable(&key);
            autosave(&mut store, marked(2, 3), 1);
            key
        } else {
            save_once(&dir, "work", marked(1, 3));
            unlockable("work");
            assert_eq!(store.claim().0.len(), 1);
            if wanted != "adoption" {
                assert!(store.adopt(2, "work"));
            }
            "work".to_string()
        };
        if wanted.starts_with("removal, tried again") {
            let (bundle, aside) = (dir.join("work.pcraft"), dir.join("aside"));
            std::fs::rename(&bundle, &aside).unwrap();
            std::fs::write(&bundle, b"in the way").unwrap();
            assert!(store.discard(2).is_err());
            std::fs::remove_file(&bundle).unwrap();
            std::fs::rename(&aside, &bundle).unwrap();
        }

        if works_again {
            std::fs::remove_dir(dir.join(format!("{key}.lock"))).unwrap();
        }
        let mut other = RecoveryStore::new(&dir);
        assert_eq!(other.claim().0.len(), 1);
        assert!(other.adopt(5, &key));
        let newer = marked(5, 7);
        autosave(&mut other, newer.clone(), 9);
        drop(other);

        match wanted {
            "removal, tried again" => store.discard(99).unwrap(),
            "removal" => store.discard(2).unwrap(),
            "adoption" => assert!(!store.adopt(2, "work")),
            "autosave" | "autosave, to its own key" => {
                autosave(&mut store, marked(2, 5), 2);
                assert_eq!(list_recovery(&dir).len(), 2, "{wanted}, {works_again}");
                store.discard(2).unwrap();
            }
            _ => {}
        }
        drop(store);
        let left = list_recovery(&dir);
        assert_eq!(left.iter().map(|e| (&e.info.key, e.info.revision)).collect::<Vec<_>>(), [(&key, 9)], "{wanted}, {works_again}");
        assert_eq!(recover(&left[0]).unwrap(), newer, "{wanted}, {works_again}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// Without a working lock, a store's own autosaves never make its entry look like another's, however
/// closely they follow each other.
#[test]
fn autosaves_without_a_lock_stay_in_their_entry() {
    let dir = temp_dir("no-lock-autosaves");
    save_once(&dir, "work", marked(1, 3));
    std::fs::create_dir(dir.join("work.lock")).unwrap();
    let mut store = RecoveryStore::new(&dir);
    assert_eq!(store.claim().0.len(), 1);
    assert!(store.adopt(2, "work"));
    let manifest = || std::fs::read(dir.join("work.pcraft").join("manifest.json")).ok();
    for revision in 1..=20_i32 {
        let before = manifest();
        store.autosave(&Arc::new(marked(2, revision % 8)), revision.unsigned_abs().into(), None);
        // The next one comes as soon as this one is published, though its save isn't done yet.
        while store.take_completed().is_empty() && manifest().is_none_or(|now| Some(now) == before) {
            std::thread::yield_now();
        }
    }
    assert!(store.flush().iter().all(|(.., r)| r.is_ok()));
    assert_eq!(list_recovery(&dir).iter().map(|e| (e.info.key.as_str(), e.info.revision)).collect::<Vec<_>>(), [("work", 20)]);
    store.discard(2).unwrap();
    assert!(list_recovery(&dir).is_empty());
    drop(store);
    std::fs::remove_dir_all(dir).unwrap();
}

/// When nobody else wrote to the entry meanwhile, it is this store's again with the lock.
#[test]
fn an_entry_nobody_else_wrote_is_kept_when_its_lock_works_again() {
    for autosaved in [false, true] {
        let dir = temp_dir("lock-regained-alone");
        save_once(&dir, "work", marked(1, 3));
        std::fs::create_dir(dir.join("work.lock")).unwrap();
        let mut store = RecoveryStore::new(&dir);
        assert_eq!(store.claim().0.len(), 1);
        assert!(store.adopt(2, "work"));
        if autosaved {
            store.autosave(&Arc::new(marked(2, 5)), 2, None);
            assert!(store.flush().iter().all(|(.., r)| r.is_ok()));
        }
        std::fs::remove_dir(dir.join("work.lock")).unwrap();
        store.autosave(&Arc::new(marked(2, 7)), 3, None);
        assert!(store.flush().iter().all(|(.., r)| r.is_ok()));
        assert_eq!(list_recovery(&dir).iter().map(|e| (e.info.key.as_str(), e.info.revision)).collect::<Vec<_>>(), [("work", 3)]);
        let (offered, elsewhere) = RecoveryStore::new(&dir).claim();
        assert!(offered.is_empty() && elsewhere, "locked again");
        store.discard(2).unwrap();
        assert!(list_recovery(&dir).is_empty());
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// An entry that can't be read when its document is saved may be this store's or not. Its removal
/// is tried again, so the saved document isn't offered at the next launch.
#[test]
fn an_entry_that_could_not_be_read_is_removed_later() {
    let dir = temp_dir("lock-regained-unreadable");
    save_once(&dir, "work", marked(1, 3));
    std::fs::create_dir(dir.join("work.lock")).unwrap();
    let mut store = RecoveryStore::new(&dir);
    assert_eq!(store.claim().0.len(), 1);
    assert!(store.adopt(2, "work"));
    std::fs::remove_dir(dir.join("work.lock")).unwrap();
    let (manifest, aside) = (dir.join("work.pcraft").join("manifest.json"), dir.join("aside"));
    std::fs::rename(&manifest, &aside).unwrap();
    std::fs::create_dir(&manifest).unwrap();
    assert!(store.discard(2).is_err());
    std::fs::remove_dir(&manifest).unwrap();
    std::fs::rename(&aside, &manifest).unwrap();
    assert_eq!(list_recovery(&dir).len(), 1);
    store.discard(99).unwrap();
    assert!(list_recovery(&dir).is_empty());
    drop(store);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Makes `key`'s manifest unreadable until the returned function is called.
fn unreadable(dir: &std::path::Path, key: &str) -> impl FnOnce() + use<> {
    let (manifest, aside) = (dir.join(format!("{key}.pcraft")).join("manifest.json"), dir.join("aside"));
    std::fs::rename(&manifest, &aside).unwrap();
    std::fs::create_dir(&manifest).unwrap();
    move || {
        std::fs::remove_dir(&manifest).unwrap();
        std::fs::rename(&aside, &manifest).unwrap();
    }
}

/// A store that has offered the entry `work` while its lock didn't work, which it does now.
fn offered_without_a_lock(dir: &std::path::Path) -> RecoveryStore {
    std::fs::create_dir(dir.join("work.lock")).unwrap();
    let mut store = RecoveryStore::new(dir);
    assert!(store.claim().0.iter().any(|e| e.info.key == "work"));
    std::fs::remove_dir(dir.join("work.lock")).unwrap();
    store
}

/// An entry that can't be read when its document is opened may be this store's or not. It goes with
/// the document, unless another PhotoCraft has taken it over by then.
#[test]
fn an_entry_that_could_not_be_read_when_opened_goes_with_its_document() {
    for (autosaved, taken_over) in [(false, false), (true, false), (false, true), (true, true)] {
        let dir = temp_dir("adopt-unreadable");
        save_once(&dir, "work", marked(1, 3));
        let mut store = offered_without_a_lock(&dir);
        let readable = unreadable(&dir, "work");
        assert!(!store.adopt(2, "work"), "nothing is known to hold a copy of it");
        readable();
        let mut other = RecoveryStore::new(&dir);
        if taken_over {
            assert_eq!(other.claim().0.len(), 1);
            assert!(other.adopt(5, "work"));
            other.autosave(&Arc::new(marked(5, 7)), 9, None);
            assert!(other.flush().iter().all(|(.., r)| r.is_ok()));
        }
        if autosaved {
            store.autosave(&Arc::new(marked(2, 5)), 2, None);
            assert!(store.flush().iter().all(|(.., r)| r.is_ok()));
        }
        store.discard(2).unwrap();
        let left = list_recovery(&dir);
        let theirs = if taken_over { vec![("work", 9)] } else { vec![] };
        assert_eq!(left.iter().map(|e| (e.info.key.as_str(), e.info.revision)).collect::<Vec<_>>(), theirs, "{autosaved}");
        drop((store, other));
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// After a crash, both entries of a document are offered, and each goes with the document it is
/// opened as.
#[test]
fn both_entries_of_a_document_are_offered_after_a_crash() {
    let dir = temp_dir("two-entries-crash");
    save_once(&dir, "work", marked(1, 3));
    let mut store = offered_without_a_lock(&dir);
    let readable = unreadable(&dir, "work");
    assert!(!store.adopt(2, "work"));
    store.autosave(&Arc::new(marked(2, 5)), 2, None);
    assert!(store.flush().iter().all(|(.., r)| r.is_ok()));
    readable();
    // The crash: its locks are gone, its entries are not.
    drop(store);
    let mut store = RecoveryStore::new(&dir);
    let keys: Vec<String> = store.claim().0.into_iter().map(|e| e.info.key).collect();
    assert_eq!(keys.len(), 2);
    for (id, key) in (10..).zip(&keys) {
        assert!(store.adopt(id, key));
    }
    store.discard(10).unwrap();
    assert_eq!(list_recovery(&dir).iter().map(|e| &e.info.key).collect::<Vec<_>>(), [&keys[1]]);
    store.discard(11).unwrap();
    assert!(list_recovery(&dir).is_empty());
    drop(store);
    std::fs::remove_dir_all(dir).unwrap();
}

/// A document with two entries takes both along, and leaves another document's alone.
#[test]
fn a_document_with_two_entries_leaves_the_others_alone() {
    let dir = temp_dir("two-entries-beside");
    save_once(&dir, "work", marked(1, 3));
    save_once(&dir, "beside", marked(4, 1));
    let mut store = offered_without_a_lock(&dir);
    assert!(store.adopt(3, "beside"));
    let readable = unreadable(&dir, "work");
    assert!(!store.adopt(2, "work"));
    for (id, revision) in [(2, 2), (3, 5)] {
        store.autosave(&Arc::new(marked(id, 5)), revision, None);
    }
    assert!(store.flush().iter().all(|(.., r)| r.is_ok()));
    readable();
    assert_eq!(list_recovery(&dir).len(), 3);
    store.discard(2).unwrap();
    assert_eq!(list_recovery(&dir).iter().map(|e| (e.info.key.as_str(), e.info.revision)).collect::<Vec<_>>(), [("beside", 5)]);
    store.discard(3).unwrap();
    assert!(list_recovery(&dir).is_empty());
    drop(store);
    std::fs::remove_dir_all(dir).unwrap();
}

/// An entry that can't be read when its document is autosaved may be this store's or not. The
/// document autosaves to another entry then, and once it is saved neither is offered again.
#[test]
fn an_entry_that_could_not_be_read_for_an_autosave_is_removed_with_its_document() {
    for (adopted, flushed) in [(true, false), (true, true), (false, false), (false, true)] {
        let dir = temp_dir("autosave-unreadable");
        let mut store = RecoveryStore::new(&dir);
        let finish = |store: &mut RecoveryStore| assert!(store.flush().iter().all(|(.., r)| r.is_ok()), "{adopted}, {flushed}");
        let key = if adopted {
            save_once(&dir, "work", marked(1, 3));
            std::fs::create_dir(dir.join("work.lock")).unwrap();
            assert_eq!(store.claim().0.len(), 1);
            assert!(store.adopt(2, "work"));
            "work".to_string()
        } else {
            // The store's keys end in the document's id, so another document's tells this one's.
            store.autosave(&Arc::new(marked(1, 1)), 1, None);
            finish(&mut store);
            let first = list_recovery(&dir)[0].info.key.clone();
            store.discard(1).unwrap();
            let key = format!("{}2", first.strip_suffix('1').unwrap());
            std::fs::create_dir(dir.join(format!("{key}.lock"))).unwrap();
            store.autosave(&Arc::new(marked(2, 3)), 1, None);
            while store.take_completed().is_empty() {
                std::thread::yield_now();
            }
            key
        };
        std::fs::remove_dir(dir.join(format!("{key}.lock"))).unwrap();
        let readable = unreadable(&dir, &key);
        store.autosave(&Arc::new(marked(2, 5)), 2, None);
        if flushed {
            finish(&mut store);
        }
        readable();
        store.autosave(&Arc::new(marked(2, 7)), 3, None);
        if flushed {
            finish(&mut store);
            let entries = list_recovery(&dir);
            assert_eq!(entries.len(), 2, "{adopted}: it stays with its other entry");
            assert_eq!(entries.iter().map(|e| e.info.revision).max(), Some(3));
        }
        store.discard(2).unwrap();
        assert!(list_recovery(&dir).is_empty(), "{adopted}, {flushed}: the saved document is offered again");
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// A lock that can't be taken for any other reason than an owner never hides an entry.
#[test]
fn an_entry_is_recovered_when_its_lock_file_is_unusable() {
    let dir = temp_dir("lock-unusable");
    save_once(&dir, "work", marked(1, 3));
    save_once(&dir, "stale", marked(2, 5));
    std::fs::create_dir(dir.join("work.lock")).unwrap();
    std::fs::write(dir.join("stale.lock"), b"left by a crash").unwrap();
    let mut store = RecoveryStore::new(&dir);
    let (offered, elsewhere) = store.claim();
    assert_eq!((offered.len(), elsewhere), (2, false));
    assert!(store.claim().0.is_empty(), "offered once, locked or not");
    store.adopt(50, "work");
    store.autosave(&Arc::new(marked(50, 9)), 3, None);
    assert!(store.flush().iter().all(|(.., r)| r.is_ok()));
    store.discard(50).unwrap();
    assert_eq!(list_recovery(&dir).len(), 1);
    drop(store);
    std::fs::remove_dir_all(dir).unwrap();
}
