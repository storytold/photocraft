//! #31570: a built-in pattern deleted from the Patterns panel (its trash button or right-click
//! menu, `pattern.delete`, or with its group) stays deleted after a restart, and the remaining
//! groups come back as they were, with no trailing "Patterns" group.
//!
//! A "restart" here is what the desktop app does at start: a new session loads the settings file's
//! presets (`load_saved_presets_json`) and attaches the preset store (`attach_preset_store`).

use serde_json::{Value, json};

use crate::Session;
use crate::preset_store::{MemBackend, PATTERNS_FILE, PresetBackend, PresetStoreExt, open};
use crate::presets::PresetsExt;

/// A session with `store` attached and nothing else loaded (a first start).
fn first_start(store: &MemBackend) -> Session {
    let mut s = crate::session();
    let w = s.attach_preset_store(open(Box::new(store.clone())));
    assert!(w.is_empty(), "{w:?}");
    s
}

/// What the settings file keeps of `s`'s presets.
fn settings(s: &Session) -> Value {
    s.presets().to_saved_json(s)
}

/// Start again from `settings` and `store`: the settings load first and the store attaches after
/// (the desktop app loads the store in the background), or the other way round.
fn restart(settings: &Value, store: &MemBackend, store_first: bool) -> Session {
    let mut s = crate::session();
    if store_first {
        let w = s.attach_preset_store(open(Box::new(store.clone())));
        assert!(w.is_empty(), "{w:?}");
        s.load_saved_presets_json(settings.clone());
    } else {
        s.load_saved_presets_json(settings.clone());
        let w = s.attach_preset_store(open(Box::new(store.clone())));
        assert!(w.is_empty(), "{w:?}");
    }
    s
}

/// The Patterns panel's groups and pattern names, as `pattern.presets.list` gives them.
fn panel(s: &mut Session) -> Vec<(String, Vec<String>)> {
    let v = s.execute("pattern.presets.list", json!({})).unwrap();
    v["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| {
            let names = g["patterns"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap().to_string()).collect();
            (g["name"].as_str().unwrap().to_string(), names)
        })
        .collect()
}

fn group(name: &str, items: &[&str]) -> (String, Vec<String>) {
    (name.to_string(), items.iter().map(|n| n.to_string()).collect())
}

fn library_names(s: &Session) -> Vec<String> {
    s.patterns.items.iter().map(|p| p.name.clone()).collect()
}

fn index(store: &MemBackend) -> Value {
    serde_json::from_slice(store.files.lock().unwrap().get(PATTERNS_FILE).expect("patterns.json written")).unwrap()
}

fn define_pattern(s: &mut Session, name: &str, color: &str) {
    s.execute("file.new", json!({"width": 8, "height": 6})).unwrap();
    crate::tests::fill_active(s, None, color);
    s.execute("edit.definePattern", json!({"name": name})).unwrap();
}

/// The issue's case: `Diagonal Lines` deleted with the trash button and the group `Textures` with
/// Delete Group. After a restart both stay gone and Geometric holds the rest in its order.
#[test]
fn deleted_builtin_patterns_and_groups_stay_deleted_after_a_restart() {
    for store_first in [false, true] {
        let store = MemBackend::default();
        let mut s = first_start(&store);
        s.execute("pattern.presets.edit", json!({"action": "delete", "preset": "Diagonal Lines"})).unwrap();
        s.execute("pattern.presets.edit", json!({"action": "deleteGroup", "group": "Textures"})).unwrap();
        let before = panel(&mut s);
        assert_eq!(before, [group("Geometric", &["Checkerboard", "Dots", "Grid"])]);

        let mut t = restart(&settings(&s), &store, store_first);
        assert_eq!(panel(&mut t), before, "store attached first: {store_first}");
        for gone in ["Diagonal Lines", "Bricks", "Weave", "Paper Noise"] {
            assert!(!library_names(&t).iter().any(|n| n == gone), "{gone} came back (store first: {store_first})");
        }
    }
}

/// `pattern.delete` (the library command) and a multi-pattern panel delete stay deleted too.
#[test]
fn builtins_deleted_by_the_library_command_stay_deleted() {
    let store = MemBackend::default();
    let mut s = first_start(&store);
    s.execute("pattern.delete", json!({"pattern": "Grid"})).unwrap();
    s.execute("pattern.presets.edit", json!({"action": "delete", "preset": ["Bricks", "Weave"]})).unwrap();
    let before = panel(&mut s);
    assert_eq!(before, [group("Geometric", &["Checkerboard", "Diagonal Lines", "Dots"]), group("Textures", &["Paper Noise"])]);

    let mut t = restart(&settings(&s), &store, false);
    assert_eq!(panel(&mut t), before);
}

/// Save and load round trip: the deleted built-ins are named in `patterns.json` next to the user's
/// own patterns, a second restart (whose attach writes the store again) keeps them deleted, and the
/// user's patterns and groups come back unchanged.
#[test]
fn deleted_builtins_round_trip_through_save_and_load() {
    let store = MemBackend::default();
    let mut s = first_start(&store);
    define_pattern(&mut s, "Grit", "#202020");
    s.execute("pattern.presets.edit", json!({"action": "delete", "preset": "Dots"})).unwrap();
    s.execute("pattern.presets.edit", json!({"action": "deleteGroup", "group": "Textures"})).unwrap();
    let before = panel(&mut s);
    assert_eq!(before, [group("Geometric", &["Checkerboard", "Diagonal Lines", "Grid"]), group("Patterns", &["Grit"])]);

    let saved = index(&store);
    let builtin_id = |name: &str| crate::pattern_cmds::builtin().into_iter().find(|p| p.name == name).unwrap().id;
    let mut hidden: Vec<String> =
        saved["hidden_builtins"].as_array().expect("patterns.json names the deleted built-ins").iter().map(|v| v.as_str().unwrap().to_string()).collect();
    hidden.sort();
    let mut want: Vec<String> = ["Dots", "Bricks", "Weave", "Paper Noise"].iter().map(|n| builtin_id(n)).collect();
    want.sort();
    assert_eq!(hidden, want, "patterns.json names the deleted built-ins by id");
    assert_eq!(saved["patterns"].as_array().unwrap().len(), 1, "only the user's pattern is stored");

    let mut t = restart(&settings(&s), &store, false);
    assert_eq!(panel(&mut t), before);
    let mut u = restart(&settings(&t), &store, false);
    assert_eq!(panel(&mut u), before, "a second restart keeps them deleted");
    assert_eq!(index(&store), saved, "loading writes nothing new");
}

/// A built-in renamed (so stored as the user's) and then deleted stays deleted.
#[test]
fn a_renamed_then_deleted_builtin_stays_deleted() {
    let store = MemBackend::default();
    let mut s = first_start(&store);
    s.execute("pattern.rename", json!({"pattern": "Grid", "name": "My Grid"})).unwrap();
    s.execute("pattern.presets.edit", json!({"action": "delete", "preset": "My Grid"})).unwrap();
    let mut t = restart(&settings(&s), &store, false);
    assert_eq!(panel(&mut t), [group("Geometric", &["Checkerboard", "Diagonal Lines", "Dots"]), group("Textures", &["Bricks", "Weave", "Paper Noise"])]);
}

/// Settings saved by an older version: a `patterns.json` without the deleted built-ins loads as
/// before (every built-in, the user's pattern in a trailing "Patterns" group). Passes before and
/// after the fix.
#[test]
fn an_older_patterns_index_loads_as_before() {
    let store = MemBackend::default();
    let mut s = first_start(&store);
    define_pattern(&mut s, "Grit", "#202020");
    let saved = index(&store);
    assert!(saved.get("hidden_builtins").is_none(), "nothing deleted: the index is written as before");
    let older = json!({"version": 1, "patterns": saved["patterns"].clone()});
    store.files.lock().unwrap().insert(PATTERNS_FILE.into(), serde_json::to_vec_pretty(&older).unwrap());

    let mut t = restart(&settings(&s), &store, false);
    assert_eq!(
        panel(&mut t),
        [
            group("Geometric", &["Checkerboard", "Diagonal Lines", "Dots", "Grid"]),
            group("Textures", &["Bricks", "Weave", "Paper Noise"]),
            group("Patterns", &["Grit"])
        ]
    );
    assert_eq!(library_names(&t).len(), crate::pattern_cmds::builtin().len() + 1);
}

/// An edited index that lists unknown ids, or a stored pattern's own id, as deleted built-ins:
/// unknown ids are ignored and the stored pattern still loads.
#[test]
fn bad_deleted_builtin_ids_are_ignored() {
    let store = MemBackend::default();
    let mut s = first_start(&store);
    define_pattern(&mut s, "Grit", "#202020");
    let grit = s.patterns.items.iter().find(|p| p.name == "Grit").unwrap().id.clone();
    let mut edited = index(&store);
    edited["hidden_builtins"] = json!(["no-such-pattern", grit, ""]);
    store.files.lock().unwrap().insert(PATTERNS_FILE.into(), serde_json::to_vec_pretty(&edited).unwrap());

    let t = restart(&settings(&s), &store, false);
    assert_eq!(library_names(&t).len(), crate::pattern_cmds::builtin().len() + 1);
    assert!(library_names(&t).iter().any(|n| n == "Grit"));
}

/// Not measured (#31088 adds the command that appends the defaults): today a deleted built-in comes
/// back into the library only by importing it again. That keeps working, and it is still there
/// after a restart. Passes before and after the fix.
#[test]
fn a_reimported_builtin_is_back_after_a_restart() {
    let store = MemBackend::default();
    let mut s = first_start(&store);
    let dir = std::env::temp_dir().join(format!("pc-31570-reimport-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("dots.pat");
    s.execute("pattern.export", json!({"path": file.to_string_lossy(), "patterns": ["Dots"]})).unwrap();
    s.execute("pattern.presets.edit", json!({"action": "delete", "preset": "Dots"})).unwrap();
    s.execute("pattern.import", json!({"path": file.to_string_lossy()})).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(library_names(&s).iter().any(|n| n == "Dots"));

    let t = restart(&settings(&s), &store, false);
    assert!(library_names(&t).iter().any(|n| n == "Dots"), "{:?}", library_names(&t));
}

/// An import made while the store is still loading is the user's choice of today: attaching the
/// store, which names the built-in as deleted, must not remove it.
#[test]
fn a_builtin_imported_before_the_store_attaches_is_kept() {
    let store = MemBackend::default();
    let mut s = first_start(&store);
    let dir = std::env::temp_dir().join(format!("pc-31570-early-import-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("dots.pat");
    s.execute("pattern.export", json!({"path": file.to_string_lossy(), "patterns": ["Dots"]})).unwrap();
    s.execute("pattern.presets.edit", json!({"action": "delete", "preset": "Dots"})).unwrap();
    assert!(!library_names(&s).iter().any(|n| n == "Dots"));

    let mut t = crate::session();
    t.load_saved_presets_json(settings(&s));
    t.execute("pattern.import", json!({"path": file.to_string_lossy()})).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let w = t.attach_preset_store(open(Box::new(store.clone())));
    assert!(w.is_empty(), "{w:?}");
    assert!(library_names(&t).iter().any(|n| n == "Dots"), "{:?}", library_names(&t));
    // Still there once the store has saved (its index no longer names it as deleted).
    let u = restart(&settings(&t), &store, false);
    assert!(library_names(&u).iter().any(|n| n == "Dots"), "{:?}", library_names(&u));
}

/// A [`MemBackend`] that refuses to write pattern files (`.pat`), as the web build's storage does.
#[derive(Clone, Default)]
struct NoPatFiles(MemBackend);

impl PresetBackend for NoPatFiles {
    fn list(&self) -> Result<Vec<(String, u64)>, String> {
        self.0.list()
    }
    fn read(&self, name: &str, max: u64) -> Result<Vec<u8>, String> {
        self.0.read(name, max)
    }
    fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        if name.ends_with(".pat") {
            return Err(format!("{name}: not allowed"));
        }
        self.0.write(name, bytes)
    }
    fn remove(&self, name: &str) -> Result<(), String> {
        self.0.remove(name)
    }
}

/// A pattern file that can't be written must not keep the deletion out of `patterns.json`: the
/// built-in stays deleted after a restart, and the user's other patterns are not dropped.
#[test]
fn a_failed_pattern_file_write_does_not_lose_a_deleted_builtin() {
    let store = NoPatFiles::default();
    let mut s = crate::session();
    let w = s.attach_preset_store(open(Box::new(store.clone())));
    assert!(w.is_empty(), "{w:?}");
    define_pattern(&mut s, "Grit", "#202020");
    s.execute("pattern.presets.edit", json!({"action": "delete", "preset": "Dots"})).unwrap();
    s.execute("pattern.presets.edit", json!({"action": "delete", "preset": "Grid"})).unwrap();
    let saved = index(&store.0);
    assert_eq!(saved["hidden_builtins"].as_array().map(Vec::len), Some(2), "{saved}");
    assert_eq!(saved["patterns"].as_array().map(Vec::len), Some(0), "the unwritten pattern is not indexed");

    let t = restart(&settings(&s), &store.0, false);
    for gone in ["Dots", "Grid"] {
        assert!(!library_names(&t).iter().any(|n| n == gone), "{gone} came back: {:?}", library_names(&t));
    }
}

/// Damage to `hidden_builtins` alone (a value of the wrong type) must not make the stored
/// patterns unreadable.
#[test]
fn a_damaged_deleted_builtins_field_keeps_the_stored_patterns() {
    for bad in [json!("oops"), json!(5), json!({"a": 1}), json!(null), json!(["Dots", 3, null])] {
        let store = MemBackend::default();
        let mut s = first_start(&store);
        define_pattern(&mut s, "Grit", "#202020");
        let mut edited = index(&store);
        edited["hidden_builtins"] = bad.clone();
        store.files.lock().unwrap().insert(PATTERNS_FILE.into(), serde_json::to_vec_pretty(&edited).unwrap());

        let t = restart(&settings(&s), &store, false);
        assert!(library_names(&t).iter().any(|n| n == "Grit"), "{bad}: {:?}", library_names(&t));
    }
}

/// A [`MemBackend`] whose pattern file writes and file removals can be refused, counting the
/// pattern file write attempts and the `patterns.json` writes.
#[derive(Clone, Default)]
struct Flaky {
    mem: MemBackend,
    refuse_pat: std::sync::Arc<std::sync::atomic::AtomicBool>,
    refuse_remove: std::sync::Arc<std::sync::atomic::AtomicBool>,
    refuse_preview_remove: std::sync::Arc<std::sync::atomic::AtomicBool>,
    refuse_full: std::sync::Arc<std::sync::atomic::AtomicBool>,
    refuse_index: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pat_writes: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    index_writes: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl Flaky {
    fn refusing_pat(on: bool) -> Self {
        let f = Flaky::default();
        f.refuse_pat(on);
        f
    }
    fn refuse_pat(&self, on: bool) {
        self.refuse_pat.store(on, std::sync::atomic::Ordering::SeqCst);
    }
    fn refuse_remove(&self, on: bool) {
        self.refuse_remove.store(on, std::sync::atomic::Ordering::SeqCst);
    }
    fn refuse_preview_remove(&self, on: bool) {
        self.refuse_preview_remove.store(on, std::sync::atomic::Ordering::SeqCst);
    }
    /// Refuse the full pattern files, not their previews.
    fn refuse_full(&self, on: bool) {
        self.refuse_full.store(on, std::sync::atomic::Ordering::SeqCst);
    }
    fn refuse_index(&self, on: bool) {
        self.refuse_index.store(on, std::sync::atomic::Ordering::SeqCst);
    }
    fn pat_writes(&self) -> usize {
        self.pat_writes.load(std::sync::atomic::Ordering::SeqCst)
    }
    fn index_writes(&self) -> usize {
        self.index_writes.load(std::sync::atomic::Ordering::SeqCst)
    }
    fn attach(&self) -> Session {
        let mut s = crate::session();
        let w = s.attach_preset_store(open(Box::new(self.clone())));
        assert!(w.is_empty(), "{w:?}");
        s
    }
}

impl PresetBackend for Flaky {
    fn list(&self) -> Result<Vec<(String, u64)>, String> {
        self.mem.list()
    }
    fn read(&self, name: &str, max: u64) -> Result<Vec<u8>, String> {
        self.mem.read(name, max)
    }
    fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        use std::sync::atomic::Ordering::SeqCst;
        if name.ends_with(".pat") {
            self.pat_writes.fetch_add(1, SeqCst);
            if self.refuse_pat.load(SeqCst) || (!name.ends_with(".preview.pat") && self.refuse_full.load(SeqCst)) {
                return Err(format!("{name}: not allowed"));
            }
        } else if name == PATTERNS_FILE {
            self.index_writes.fetch_add(1, SeqCst);
            if self.refuse_index.load(SeqCst) {
                return Err(format!("{name}: not allowed"));
            }
        }
        self.mem.write(name, bytes)
    }
    fn remove(&self, name: &str) -> Result<(), String> {
        use std::sync::atomic::Ordering::SeqCst;
        if self.refuse_remove.load(SeqCst) || (name.ends_with(".preview.pat") && self.refuse_preview_remove.load(SeqCst)) {
            return Err(format!("{name}: busy"));
        }
        self.mem.remove(name)
    }
}

/// Pattern files the storage refuses (always so in the web build) are tried once each, not on
/// every command, and `patterns.json` is written only when what it holds changes: here once, for
/// the deleted built-in.
#[test]
fn a_refused_pattern_file_is_tried_once_and_the_index_is_not_rewritten() {
    let store = Flaky::refusing_pat(true);
    let mut s = store.attach();
    for (name, color) in [("Grit", "#202020"), ("Sand", "#c0a060"), ("Moss", "#406020")] {
        define_pattern(&mut s, name, color);
    }
    s.execute("pattern.presets.edit", json!({"action": "delete", "preset": "Dots"})).unwrap();
    for _ in 0..5 {
        s.execute("pattern.list", json!({})).unwrap();
    }
    assert_eq!(store.pat_writes(), 3, "one attempt per pattern");
    assert_eq!(store.index_writes(), 1, "patterns.json written once, for the deletion");
    assert_eq!(index(&store.mem)["hidden_builtins"].as_array().map(Vec::len), Some(1));
}

/// An indexed pattern whose new pixels can't be written keeps its old entry and file, and the
/// deleted built-ins are still saved; the failed write is not retried in this session.
#[test]
fn an_indexed_pattern_whose_new_pixels_fail_keeps_its_entry() {
    let store = Flaky::default();
    let mut s = store.attach();
    define_pattern(&mut s, "Grit", "#202020");
    let grit = s.patterns.items.iter().find(|p| p.name == "Grit").unwrap().clone();
    let file = super::file_name_for_test(&grit.id);
    let old_bytes = store.mem.files.lock().unwrap().get(&file).cloned().expect("Grit's file written");

    store.refuse_pat(true);
    let mut changed = grit.clone();
    changed.surface = photocraft_raster::Surface::new(grit.surface.format());
    s.patterns.upsert(changed);
    s.execute("pattern.presets.edit", json!({"action": "delete", "preset": "Grid"})).unwrap();
    let attempts = store.pat_writes();
    for _ in 0..3 {
        s.execute("pattern.list", json!({})).unwrap();
    }
    assert_eq!(store.pat_writes(), attempts, "not retried this session");
    let saved = index(&store.mem);
    assert_eq!(saved["patterns"].as_array().map(Vec::len), Some(1), "Grit keeps its entry: {saved}");
    assert_eq!(saved["hidden_builtins"].as_array().map(Vec::len), Some(1), "{saved}");
    assert_eq!(store.mem.files.lock().unwrap().get(&file), Some(&old_bytes), "Grit's old file is kept");

    store.refuse_pat(false);
    let t = restart(&settings(&s), &store.mem, false);
    assert!(library_names(&t).iter().any(|n| n == "Grit"), "{:?}", library_names(&t));
    assert!(!library_names(&t).iter().any(|n| n == "Grid"), "{:?}", library_names(&t));
}

/// A deleted built-in replaced by a changed pattern under its id that can't be saved stays deleted
/// on disk: a restart doesn't bring the factory pattern back.
#[test]
fn a_deleted_builtin_stays_deleted_when_its_unsaved_replacement_fails() {
    let store = Flaky::default();
    let mut s = store.attach();
    let dots = s.patterns.items.iter().find(|p| p.name == "Dots").unwrap().clone();
    s.execute("pattern.presets.edit", json!({"action": "delete", "preset": "Dots"})).unwrap();
    store.refuse_pat(true);
    s.patterns.upsert(photocraft_doc::Pattern { name: "My Dots".into(), ..dots });
    s.execute("pattern.list", json!({})).unwrap();
    assert!(library_names(&s).iter().any(|n| n == "My Dots"));

    store.refuse_pat(false);
    let t = restart(&settings(&s), &store.mem, false);
    assert!(!library_names(&t).iter().any(|n| n == "Dots"), "the factory Dots came back: {:?}", library_names(&t));
}

/// A pattern deleted while its file couldn't be removed, then brought back under the same id:
/// the queued removal must not delete the file the index names again.
#[test]
fn a_queued_file_removal_spares_a_pattern_that_came_back() {
    let store = Flaky::default();
    let mut s = store.attach();
    define_pattern(&mut s, "Grit", "#202020");
    let grit = s.patterns.items.iter().find(|p| p.name == "Grit").unwrap().clone();
    let file = super::file_name_for_test(&grit.id);

    store.refuse_remove(true);
    s.execute("pattern.presets.edit", json!({"action": "delete", "preset": "Grit"})).unwrap();
    s.patterns.upsert(grit);
    s.execute("pattern.list", json!({})).unwrap();
    store.refuse_remove(false);
    s.execute("pattern.list", json!({})).unwrap();
    assert!(store.mem.files.lock().unwrap().contains_key(&file), "Grit's file was deleted");

    let t = restart(&settings(&s), &store.mem, false);
    assert!(library_names(&t).iter().any(|n| n == "Grit"), "{:?}", library_names(&t));
}

/// `p` with other pixels and another size (12 × 10, opaque white), under the same id and name.
fn resized(p: &photocraft_doc::Pattern) -> photocraft_doc::Pattern {
    sized(p, 12, 10, 1.0)
}

/// `p` as a `w` × `h` pattern filled with `value` in every channel, under the same id and name.
fn sized(p: &photocraft_doc::Pattern, w: u32, h: u32, value: f32) -> photocraft_doc::Pattern {
    let fmt = p.surface.format();
    let mut surface = photocraft_raster::Surface::new(fmt);
    let px = vec![value; w as usize * h as usize * fmt.channels()];
    surface.write_region(photocraft_geom::Rect::new(0, 0, w as i32, h as i32), &px);
    photocraft_doc::Pattern { width: w, height: h, surface, ..p.clone() }
}

/// After a replacement's pixels fail to write, later syncs keep the saved entry (its old size),
/// since the files still hold the old pixels.
#[test]
fn a_failed_replacement_keeps_the_saved_size_on_later_syncs() {
    let store = Flaky::default();
    let mut s = store.attach();
    define_pattern(&mut s, "Grit", "#202020");
    let grit = s.patterns.items.iter().find(|p| p.name == "Grit").unwrap().clone();
    store.refuse_pat(true);
    s.patterns.upsert(resized(&grit));
    for _ in 0..3 {
        s.execute("pattern.list", json!({})).unwrap();
    }
    let saved = index(&store.mem);
    let entry = &saved["patterns"][0];
    assert_eq!((entry["width"].as_u64(), entry["height"].as_u64()), (Some(8), Some(6)), "{saved}");
}

/// A pattern deleted while its file couldn't be removed, then brought back with other pixels
/// once removals work: its new pixels are written over the store's own old file.
#[test]
fn a_pattern_back_with_new_pixels_overwrites_its_queued_file() {
    let store = Flaky::default();
    let mut s = store.attach();
    define_pattern(&mut s, "Grit", "#202020");
    let grit = s.patterns.items.iter().find(|p| p.name == "Grit").unwrap().clone();
    let file = super::file_name_for_test(&grit.id);
    let old_bytes = store.mem.files.lock().unwrap().get(&file).cloned().expect("Grit's file written");

    store.refuse_remove(true);
    s.execute("pattern.presets.edit", json!({"action": "delete", "preset": "Grit"})).unwrap();
    store.refuse_remove(false);
    s.patterns.upsert(resized(&grit));
    s.execute("pattern.list", json!({})).unwrap();
    let new_bytes = store.mem.files.lock().unwrap().get(&file).cloned();
    assert!(new_bytes.is_some_and(|b| b != old_bytes), "the new pixels were not written");
    assert_eq!(index(&store.mem)["patterns"].as_array().map(Vec::len), Some(1));

    let t = restart(&settings(&s), &store.mem, false);
    let back = t.patterns.items.iter().find(|p| p.name == "Grit").expect("Grit loads");
    assert_eq!((back.width, back.height), (12, 10));
}

/// A large pattern deleted while only its preview file couldn't be removed, then brought back with
/// other pixels: the queued preview is the store's own, so the new preview is written over it and
/// the pattern is saved.
#[test]
fn a_pattern_back_after_only_its_preview_removal_failed_is_saved() {
    let store = Flaky::default();
    let mut s = store.attach();
    define_pattern(&mut s, "Grit", "#202020");
    let grit = s.patterns.items.iter().find(|p| p.name == "Grit").unwrap().clone();
    s.patterns.upsert(sized(&grit, 200, 150, 1.0));
    s.execute("pattern.list", json!({})).unwrap();
    assert_eq!(index(&store.mem)["patterns"][0]["width"].as_u64(), Some(200));

    store.refuse_preview_remove(true);
    s.execute("pattern.presets.edit", json!({"action": "delete", "preset": "Grit"})).unwrap();
    store.refuse_preview_remove(false);
    s.patterns.upsert(sized(&grit, 200, 150, 0.5));
    s.execute("pattern.list", json!({})).unwrap();
    let saved = index(&store.mem);
    assert_eq!(saved["patterns"].as_array().map(Vec::len), Some(1), "Grit was left out: {saved}");

    let t = restart(&settings(&s), &store.mem, false);
    assert!(library_names(&t).iter().any(|n| n == "Grit"), "{:?}", library_names(&t));
}

/// A pattern whose write failed is tried again once the user replaces its pixels: the replacement
/// is saved when the storage takes it.
#[test]
fn a_failed_pattern_is_written_again_when_its_pixels_are_replaced() {
    let store = Flaky::default();
    let mut s = store.attach();
    define_pattern(&mut s, "Grit", "#202020");
    let grit = s.patterns.items.iter().find(|p| p.name == "Grit").unwrap().clone();
    store.refuse_pat(true);
    s.patterns.upsert(resized(&grit));
    s.execute("pattern.list", json!({})).unwrap();

    store.refuse_pat(false);
    s.patterns.upsert(sized(&grit, 14, 9, 0.5));
    s.execute("pattern.list", json!({})).unwrap();
    let saved = index(&store.mem);
    let entry = &saved["patterns"][0];
    assert_eq!((entry["width"].as_u64(), entry["height"].as_u64()), (Some(14), Some(9)), "{saved}");

    let t = restart(&settings(&s), &store.mem, false);
    let back = t.patterns.items.iter().find(|p| p.name == "Grit").expect("Grit loads");
    assert_eq!((back.width, back.height), (14, 9));
}

/// A pattern whose write failed, then deleted and imported again under its id: the import is
/// written, not skipped as already failed.
#[test]
fn a_failed_pattern_deleted_and_imported_again_is_written() {
    let store = Flaky::default();
    let mut s = store.attach();
    define_pattern(&mut s, "Grit", "#202020");
    let grit = s.patterns.items.iter().find(|p| p.name == "Grit").unwrap().clone();
    store.refuse_pat(true);
    s.patterns.upsert(resized(&grit));
    s.execute("pattern.list", json!({})).unwrap();

    store.refuse_pat(false);
    s.execute("pattern.presets.edit", json!({"action": "delete", "preset": "Grit"})).unwrap();
    s.patterns.upsert(resized(&grit));
    s.execute("pattern.list", json!({})).unwrap();
    let saved = index(&store.mem);
    assert_eq!(saved["patterns"].as_array().map(Vec::len), Some(1), "the import was not saved: {saved}");

    let t = restart(&settings(&s), &store.mem, false);
    let back = t.patterns.items.iter().find(|p| p.name == "Grit").expect("Grit loads");
    assert_eq!((back.width, back.height), (12, 10));
}

/// A pattern deleted while its file couldn't be removed, brought back with pixels that can't be
/// written, then replaced again once writes work: the queued file is still the store's own, so
/// the second replacement overwrites it.
#[test]
fn a_reclaimed_file_stays_the_stores_own_after_a_failed_write() {
    let store = Flaky::default();
    let mut s = store.attach();
    define_pattern(&mut s, "Grit", "#202020");
    let grit = s.patterns.items.iter().find(|p| p.name == "Grit").unwrap().clone();

    store.refuse_remove(true);
    s.execute("pattern.presets.edit", json!({"action": "delete", "preset": "Grit"})).unwrap();
    store.refuse_remove(false);
    store.refuse_pat(true);
    s.patterns.upsert(resized(&grit));
    s.execute("pattern.list", json!({})).unwrap();

    store.refuse_pat(false);
    s.patterns.upsert(sized(&grit, 14, 9, 0.5));
    s.execute("pattern.list", json!({})).unwrap();
    let saved = index(&store.mem);
    assert_eq!(saved["patterns"].as_array().map(Vec::len), Some(1), "the replacement was not saved: {saved}");

    let t = restart(&settings(&s), &store.mem, false);
    let back = t.patterns.items.iter().find(|p| p.name == "Grit").expect("Grit loads");
    assert_eq!((back.width, back.height), (14, 9));
}

/// A pattern back under its id while its file is queued for removal, in a library over the
/// count limit (nothing is written): once the library is small enough again, its new pixels
/// overwrite the store's own file.
#[test]
fn a_reclaimed_file_survives_a_library_over_the_limit() {
    let store = Flaky::default();
    let mut s = store.attach();
    define_pattern(&mut s, "Grit", "#202020");
    let grit = s.patterns.items.iter().find(|p| p.name == "Grit").unwrap().clone();

    store.refuse_remove(true);
    s.execute("pattern.presets.edit", json!({"action": "delete", "preset": "Grit"})).unwrap();
    store.refuse_remove(false);
    s.patterns.upsert(resized(&grit));
    let extra = super::MAX_PATTERNS;
    for i in 0..extra {
        s.patterns.items.push(photocraft_doc::Pattern { id: format!("extra-{i}"), name: format!("Extra {i}"), ..grit.clone() });
    }
    s.execute("pattern.list", json!({})).unwrap();
    s.patterns.items.retain(|p| !p.id.starts_with("extra-"));
    s.execute("pattern.list", json!({})).unwrap();
    let saved = index(&store.mem);
    assert_eq!(saved["patterns"].as_array().map(Vec::len), Some(1), "Grit was not saved: {saved}");

    let t = restart(&settings(&s), &store.mem, false);
    let back = t.patterns.items.iter().find(|p| p.name == "Grit").expect("Grit loads");
    assert_eq!((back.width, back.height), (12, 10));
}

/// A pattern whose new pixels couldn't be written, then renamed: the saved entry keeps the old
/// pixels' size but takes the new name, which a restart shows.
#[test]
fn a_rename_after_a_failed_write_is_saved() {
    let store = Flaky::default();
    let mut s = store.attach();
    define_pattern(&mut s, "Grit", "#202020");
    let grit = s.patterns.items.iter().find(|p| p.name == "Grit").unwrap().clone();
    store.refuse_pat(true);
    s.patterns.upsert(resized(&grit));
    s.execute("pattern.list", json!({})).unwrap();
    s.patterns.items.iter_mut().find(|p| p.id == grit.id).unwrap().name = "Coarse Grit".into();
    s.execute("pattern.list", json!({})).unwrap();
    let saved = index(&store.mem);
    let entry = &saved["patterns"][0];
    assert_eq!(entry["name"].as_str(), Some("Coarse Grit"), "{saved}");
    assert_eq!((entry["width"].as_u64(), entry["height"].as_u64()), (Some(8), Some(6)), "{saved}");

    store.refuse_pat(false);
    let t = restart(&settings(&s), &store.mem, false);
    assert!(library_names(&t).iter().any(|n| n == "Coarse Grit"), "{:?}", library_names(&t));
}

/// Review of #33834: a pattern deleted while `patterns.json` couldn't be saved (its entry stays in the saved index),
/// then imported again under its id with other pixels: the new pixels are written, not only the entry.
#[test]
fn a_pattern_back_after_its_deletion_was_not_saved_writes_its_new_pixels() {
    let store = Flaky::default();
    let mut s = store.attach();
    define_pattern(&mut s, "Grit", "#202020");
    let grit = s.patterns.items.iter().find(|p| p.name == "Grit").unwrap().clone();

    store.refuse_index(true);
    s.execute("pattern.presets.edit", json!({"action": "delete", "preset": "Grit"})).unwrap();
    store.refuse_index(false);
    s.patterns.upsert(sized(&grit, 14, 9, 0.5));
    s.execute("pattern.list", json!({})).unwrap();
    let saved = index(&store.mem);
    assert_eq!(saved["patterns"][0]["width"].as_u64(), Some(14), "{saved}");

    let t = restart(&settings(&s), &store.mem, false);
    let back = t.patterns.items.iter().find(|p| p.name == "Grit").expect("Grit loads");
    assert_eq!((back.width, back.height), (14, 9), "the file holds the new pixels");
}

/// Review of #33834: a new large pattern whose preview was written but whose full file failed, then replaced with
/// other pixels once writes work: the store's own preview is overwritten and the replacement survives a restart.
#[test]
fn a_preview_written_before_its_full_file_failed_is_overwritten_by_the_next_pixels() {
    let store = Flaky::default();
    let mut s = store.attach();
    define_pattern(&mut s, "Grit", "#202020");
    let grit = s.patterns.items.iter().find(|p| p.name == "Grit").unwrap().clone();
    let mut big = sized(&grit, 200, 150, 1.0);
    big.id = "review-33834-big".into();
    big.name = "Big".into();

    store.refuse_full(true);
    s.patterns.upsert(big.clone());
    s.execute("pattern.list", json!({})).unwrap();
    store.refuse_full(false);
    let mut replaced = sized(&big, 200, 150, 0.5);
    replaced.name = "Big".into();
    s.patterns.upsert(replaced);
    s.execute("pattern.list", json!({})).unwrap();
    let saved = index(&store.mem);
    assert!(saved["patterns"].as_array().unwrap().iter().any(|e| e["name"] == "Big"), "Big was left out: {saved}");

    let t = restart(&settings(&s), &store.mem, false);
    assert!(library_names(&t).iter().any(|n| n == "Big"), "{:?}", library_names(&t));
}
