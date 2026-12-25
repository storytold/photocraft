//! Background autosave and crash recovery.

use crate::common;
use std::sync::Arc;

use common::*;
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{DocId, Document};
use photocraft_format::*;

// Rich autosave fixtures can exceed 30 seconds on a contended Windows runner.
const AUTOSAVE_PATIENCE: std::time::Duration = std::time::Duration::from_secs(5 * 60);

/// `doc` as document `id` with pixel (x, 0) of its paint layer set, so versions are told apart.
fn edit(mut doc: Document, id: u64, x: i32) -> Document {
    doc.id = DocId(id);
    let layer = doc.layers[1].id;
    doc.layer_mut(layer).unwrap().surface_mut().unwrap().write_pixel(x, 0, &[1.0, 0.0, 0.0, 1.0]);
    doc
}

fn version(id: u64, x: i32, mode: ColorMode) -> Document {
    edit(rich_doc(mode, SampleType::U8), id, x)
}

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
    // flush to disk. Keep the deadline below the nextest CI profile's 10-minute limit.
    let receive = |saver: &Autosaver| {
        let deadline = std::time::Instant::now() + AUTOSAVE_PATIENCE;
        while std::time::Instant::now() < deadline {
            if let Some(outcome) = saver.take_completed().into_iter().next() {
                return outcome;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("autosave worker did not report its completed write within {AUTOSAVE_PATIENCE:?}");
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

fn adopt_key(store: &mut RecoveryStore, dir: &std::path::Path, id: u64, key: &str) {
    let entry = list_recovery(dir).into_iter().find(|entry| entry.info.key == key).expect("listed recovery snapshot");
    store.adopt(id, &entry).unwrap();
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
            adopt_key(&mut launch, &dir, 10 + i as u64, key);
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
        adopt_key(&mut launch, &dir, 20, &keys[0]);
        adopt_key(&mut launch, &dir, 21, &keys[1]);
        launch.autosave(&Arc::new(edited.clone()), 9, None);
        assert_eq!(launch.flush(), vec![(20, 9, Ok(()))]);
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
    adopt_key(&mut launch, &dir, 30, &keys[0]);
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

/// Repeated saves for a new document keep the worker's recovery lease instead of
/// superseding it with a fresh generation on each enqueue.
#[test]
fn recovery_store_repeated_autosaves_reuse_one_generation() {
    let dir = temp_dir("store-repeat-generation");
    let first = Arc::new(version(31, 2, ColorMode::Rgb));
    let latest = Arc::new(version(31, 5, ColorMode::Grayscale));
    let mut store = RecoveryStore::new(&dir);

    store.autosave_checked(&first, 1, None).unwrap();
    store.autosave_checked(&latest, 2, None).unwrap();
    let done = store.flush();
    assert!(!done.is_empty(), "the worker reports at least the coalesced latest save");
    assert!(done.iter().all(|(_, _, result)| result.is_ok()), "all completed writes retain the active lease: {done:?}");

    let entries = list_recovery(&dir);
    assert_eq!(entries.len(), 1, "one document keeps one recovery entry");
    assert_eq!(entries[0].info.revision, 2, "the latest revision is persisted");
    assert_eq!(recover(&entries[0]).unwrap(), *latest);
    store.discard(31).unwrap();
    assert!(list_recovery(&dir).is_empty());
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

/// A cleanup held by one app store must not remove the newer snapshot another store adopted from
/// the same recovery folder while that cleanup was waiting for its own writer to finish.
#[test]
fn stale_store_cleanup_preserves_a_newer_adopted_generation() {
    if let Some(dir) = std::env::var_os("PHOTOCRAFT_TEST_CROSS_PROCESS_RECOVERY") {
        let dir = std::path::PathBuf::from(dir);
        let mut later = RecoveryStore::new(&dir);
        adopt_key(&mut later, &dir, 20, "shared");
        let newest = Arc::new(load_path(&dir.join("expected-input")).unwrap());
        later.autosave(&newest, 9, None);
        assert_eq!(later.flush(), vec![(20, 9, Ok(()))]);
        return;
    }

    let dir = temp_dir("cross-store-generation");
    let original = Arc::new(version(1, 2, ColorMode::Rgb));
    save_once(&dir, "shared", (*original).clone());

    let mut earlier = RecoveryStore::new(&dir);
    adopt_key(&mut earlier, &dir, 10, "shared");
    let first = Arc::new(version(10, 3, ColorMode::Rgb));
    earlier.autosave(&first, 4, None);
    earlier.flush();
    let stale_entry = list_recovery(&dir).pop().expect("first store wrote the adopted key");

    // Pass the exact fixture to the child. Building two rich documents separately
    // also allocates different layer and other object IDs.
    let expected = version(20, 5, ColorMode::Grayscale);
    PcraftWriter::new().save_dir(&expected, &dir.join("expected-input"), &SaveOptions::default()).unwrap();
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("--exact")
        .arg("autosave::stale_store_cleanup_preserves_a_newer_adopted_generation")
        .env("PHOTOCRAFT_TEST_CROSS_PROCESS_RECOVERY", &dir)
        .output()
        .unwrap();
    assert!(child.status.success(), "second process failed: {}", String::from_utf8_lossy(&child.stderr));

    discard_recovery(&dir, &stale_entry).unwrap();
    // The old store's delayed close/discard has no authority over the generation adopted later.
    earlier.discard(10).unwrap();
    let entries = list_recovery(&dir);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].info.key, "shared");
    assert_eq!(entries[0].info.revision, 9);
    assert_eq!(recover(&entries[0]).unwrap(), expected);

    // The process-written entry can still be deliberately removed by a fresh adoption.
    let mut current = RecoveryStore::new(&dir);
    current.adopt(20, &entries[0]).unwrap();
    current.discard(20).unwrap();
    assert!(list_recovery(&dir).is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn legacy_recovery_without_owner_marker_remains_readable_and_discardable() {
    let dir = temp_dir("legacy-recovery-owner");
    let doc = version(1, 3, ColorMode::Rgb);
    PcraftWriter::new().save_dir(&doc, &dir.join("legacy.pcraft"), &SaveOptions::default()).unwrap();
    let sidecar = serde_json::json!({
        "key": "legacy", "document_name": doc.name, "original_path": "/old/file.pcraft", "saved_at": 1, "revision": 3
    });
    std::fs::write(dir.join("legacy.json"), serde_json::to_vec(&sidecar).unwrap()).unwrap();

    let entry = list_recovery(&dir).pop().expect("legacy entry is still listed");
    assert_eq!(recover(&entry).unwrap(), doc);
    assert_eq!(entry.info.original_path.as_deref(), Some("/old/file.pcraft"));
    let updated = photocraft_format::autosave::list_updated_recovery(&dir).pop().expect("the updated profile can still read the legacy bundle");
    assert_eq!(recover(&updated).unwrap(), doc);
    assert_eq!(updated.info.original_path, None);
    assert_eq!(updated.info.update_file, Some(photocraft_format::autosave::UpdateRecoveryFile::Detached));
    discard_recovery(&dir, &entry).unwrap();
    assert!(list_recovery(&dir).is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn stale_adoption_neither_revokes_a_writer_nor_overwrites_its_snapshot() {
    let dir = temp_dir("stale-recovery-adoption");
    let initial = Arc::new(version(1, 1, ColorMode::Rgb));
    let writer = Autosaver::new(&dir, "shared");
    writer.request(initial, 1, None, SaveOptions::default());
    let deadline = std::time::Instant::now() + AUTOSAVE_PATIENCE;
    while writer.take_completed().is_empty() {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let old = list_recovery(&dir).pop().unwrap();
    let old_doc = recover(&old).unwrap();
    let latest = Arc::new(version(1, 3, ColorMode::Rgb));
    let mut adopter = RecoveryStore::new(&dir);
    adopter.adopt(old_doc.id.0, &old).unwrap();
    writer.request(latest.clone(), 2, None, SaveOptions::default());
    assert!(writer.flush().unwrap().is_ok(), "adoption alone does not revoke the writer");

    let recovered_edit = Arc::new(version(old_doc.id.0, 7, ColorMode::Grayscale));
    adopter.autosave_checked(&recovered_edit, 5, None).unwrap();
    assert_eq!(adopter.flush(), vec![(old_doc.id.0, 5, Ok(()))]);
    let entries = list_recovery(&dir);
    assert_eq!(entries.len(), 2);
    let current = entries.iter().find(|entry| entry.info.key == "shared").unwrap();
    assert_eq!(same(recover(current).unwrap()), same((*latest).clone()));
    let copy = entries.iter().find(|entry| entry.info.key != "shared").unwrap();
    assert_eq!(same(recover(copy).unwrap()), same((*recovered_edit).clone()));

    discard_recovery(&dir, &old).unwrap();
    adopter.discard(old_doc.id.0).unwrap();
    assert_eq!(list_recovery(&dir), vec![current.clone()]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn failed_discard_retries_its_snapshot_and_retains_previous_session_key() {
    let dir = temp_dir("recovery-discard-retry");
    let doc = Arc::new(version(1, 2, ColorMode::Rgb));
    save_once(&dir, "previous", (*doc).clone());
    let mut store = RecoveryStore::new(&dir);
    store.autosave(&doc, 2, None);
    assert_eq!(store.flush(), vec![(1, 2, Ok(()))]);
    let entries = list_recovery(&dir);
    let previous = entries.iter().find(|entry| entry.info.key == "previous").unwrap();
    let session = entries.iter().find(|entry| entry.info.key != "previous").unwrap();
    store.adopt(1, previous).unwrap();

    let sidecar = dir.join(format!("{}.json", session.info.key));
    std::fs::remove_file(&sidecar).unwrap();
    std::fs::create_dir(&sidecar).unwrap();
    assert!(store.discard(1).is_err());
    assert_eq!(list_recovery(&dir), vec![session.clone()], "other cleanup succeeds and a directory blocks only its own cleanup");
    std::fs::remove_dir(sidecar).unwrap();
    store.discard(1).unwrap();
    assert!(list_recovery(&dir).is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn long_recovery_key_does_not_extend_lock_or_retirement_filenames() {
    let dir = temp_dir("long-recovery-key");
    let key = "k".repeat(245);
    let doc = version(1, 2, ColorMode::Rgb);
    save_once(&dir, &key, doc.clone());
    let entries = list_recovery(&dir);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].info.key, key);
    assert_eq!(recover(&entries[0]).unwrap(), doc);
    discard_recovery(&dir, &entries[0]).unwrap();
    assert!(list_recovery(&dir).is_empty());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "only the bounded lock bucket remains");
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
        adopt_key(&mut launch, &dir, 5, "doc-1");
        launch.autosave(&Arc::new(fresh.clone()), 3, None);
    }
    let docs = recovered(&RecoveryStore::new(&dir));
    assert_eq!(docs.len(), 3, "the new document got an entry of its own");
    assert_eq!(docs.get("doc-1"), Some(&same(old)), "the adopted entry is untouched");
    assert!(docs.values().any(|d| *d == same(other.clone())));
    assert!(docs.values().any(|d| *d == same(fresh.clone())));
    // Closing the new document removes only its own entry.
    let mut launch = RecoveryStore::new(&dir);
    adopt_key(&mut launch, &dir, 5, "doc-1");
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
