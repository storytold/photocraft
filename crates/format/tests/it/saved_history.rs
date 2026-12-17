//! Undo history saved in the bundle (#6053): round trips, the size budget, and every way a history
//! can be unusable without the document failing to open.

use std::sync::Arc;

use crate::common;
use common::*;
use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::{Document, Layer, LayerId, SavedHistory, SavedState, Size};
use photocraft_format::*;

/// A document after three steps, and its history: Open → Brush Tool → New Layer.
fn edited() -> (Document, SavedHistory) {
    let mut open = Document::with_background("h.pcraft", Size::new(600, 300), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    scribble(open.layers[0].surface_mut().unwrap(), 3, false);
    let bg = open.layers[0].id;
    let mut brushed = open.clone();
    scribble(brushed.layers[0].surface_mut().unwrap(), 7, false);
    let mut layered = brushed.clone();
    let mut top = Layer::raster("Layer 1", layered.pixel_format());
    scribble(top.surface_mut().unwrap(), 9, false);
    let top_id = top.id;
    layered.layers.push(top);
    let state = |label: &str, doc: &Document, id: LayerId, visibility: Vec<LayerId>| SavedState {
        label: label.into(),
        doc: Arc::new(doc.clone()),
        active: Some(id),
        selected: vec![id],
        visibility,
    };
    let history = SavedHistory {
        states: vec![state("Open", &open, bg, Vec::new()), state("Brush Tool", &brushed, bg, vec![bg])],
        current_label: "New Layer".into(),
        current_active: Some(top_id),
        current_selected: vec![top_id],
        current_visibility: vec![top_id],
        max_bytes: u64::MAX,
    };
    (layered, history)
}

fn with_history(doc: &Document, history: SavedHistory) -> Document {
    let mut d = doc.clone();
    d.saved_history = Some(Arc::new(history));
    d
}

/// `doc` without the history it carries, for comparing documents.
fn bare(doc: &Document) -> Document {
    let mut d = doc.clone();
    d.saved_history = None;
    d
}

fn assert_same_history(back: &SavedHistory, saved: &SavedHistory) {
    assert_eq!(back.current_label, saved.current_label);
    assert_eq!(back.current_active, saved.current_active);
    assert_eq!(back.current_selected, saved.current_selected);
    assert_eq!(back.current_visibility, saved.current_visibility);
    assert_eq!(back.states.len(), saved.states.len());
    for (b, s) in back.states.iter().zip(&saved.states) {
        assert_eq!(b.label, s.label);
        assert_eq!(b.active, s.active);
        assert_eq!(b.selected, s.selected);
        assert_eq!(b.visibility, s.visibility);
        assert_eq!(*b.doc, *s.doc, "state `{}`", s.label);
        assert!(b.doc.saved_history.is_none());
    }
}

fn manifest_of(zip: &[u8]) -> serde_json::Value {
    let raw = zip::ZipReader::new(zip).unwrap().read_by_name("manifest.json", 1 << 30).unwrap();
    craft_pcraft_format::parse_manifest(&raw, &craft_pcraft_format::Limits::default()).unwrap()
}

fn has_history(zip: &[u8]) -> bool {
    let named = manifest_of(zip).get("history").is_some();
    assert_eq!(saved_history::is_in(zip), named);
    named
}

#[test]
fn zip_round_trip_keeps_the_history() {
    let (doc, history) = edited();
    let bytes = save_to_bytes(&with_history(&doc, history.clone()), &SaveOptions::default()).unwrap();
    let back = load_from_bytes(&bytes).unwrap();
    assert_eq!(bare(&back), doc);
    assert_same_history(back.saved_history.as_deref().expect("history restored"), &history);
}

#[test]
fn directory_round_trip_keeps_the_history() {
    let (doc, history) = edited();
    let dir = temp_dir("history-dir").join("h.pcraft");
    PcraftWriter::new().save_dir(&with_history(&doc, history.clone()), &dir, &SaveOptions::default()).unwrap();
    let back = load_path(&dir).unwrap();
    assert_eq!(bare(&back), doc);
    assert_same_history(back.saved_history.as_deref().expect("history restored"), &history);
}

#[test]
fn reopened_states_share_unchanged_tiles_with_the_document() {
    let (doc, history) = edited();
    let back = load_from_bytes(&save_to_bytes(&with_history(&doc, history), &SaveOptions::default()).unwrap()).unwrap();
    let h = back.saved_history.clone().unwrap();
    // The background was not touched by New Layer: its tiles are the same copy-on-write tiles.
    let current = back.layers[0].surface().unwrap();
    let before = h.states[1].doc.layers[0].surface().unwrap();
    let shared = current.tiles().filter(|(at, t)| before.tiles().any(|(b, u)| b == *at && Arc::ptr_eq(t, u))).count();
    assert!(shared > 0 && shared == current.tiles().count(), "unchanged tiles load once and are shared");
}

#[test]
fn a_history_only_adds_its_member_to_the_manifest() {
    // Older versions skip the member and read the rest: they open the same document.
    let (doc, history) = edited();
    let with = save_to_bytes(&with_history(&doc, history), &SaveOptions::default()).unwrap();
    let without = save_to_bytes(&doc, &SaveOptions::default()).unwrap();
    assert!(has_history(&with) && !has_history(&without));
    let mut manifest = manifest_of(&with);
    manifest.as_object_mut().unwrap().remove("history").unwrap();
    assert_eq!(manifest, manifest_of(&without));
    assert_eq!(read_manifest(&with).unwrap(), read_manifest(&without).unwrap());
}

#[test]
fn no_history_writes_no_history() {
    let (doc, _) = edited();
    let bytes = save_to_bytes(&doc, &SaveOptions::default()).unwrap();
    assert!(!has_history(&bytes));
    assert!(load_from_bytes(&bytes).unwrap().saved_history.is_none());
}

#[test]
fn a_document_as_deeply_nested_as_a_save_allows_keeps_its_history() {
    let (mut doc, mut history) = edited();
    for _ in 0..MAX_GROUP_DEPTH {
        let group = Layer::group("g", std::mem::take(&mut doc.layers).into_iter().collect());
        doc.layers.push(group);
    }
    history.states[1].doc = Arc::new(doc.clone());
    let back = load_from_bytes(&save_to_bytes(&with_history(&doc, history.clone()), &SaveOptions::default()).unwrap()).unwrap();
    assert_same_history(back.saved_history.as_deref().expect("history restored"), &history);
}

#[test]
fn states_saved_under_another_document_id_follow_the_document() {
    // The states of a tab whose document got another identity since still lead to it.
    let (mut doc, history) = edited();
    doc.id = photocraft_doc::DocId::fresh();
    let back = load_from_bytes(&save_to_bytes(&with_history(&doc, history), &SaveOptions::default()).unwrap()).unwrap();
    assert!(back.saved_history.unwrap().states.iter().all(|s| s.doc.id == doc.id));
}

#[test]
fn the_budget_keeps_the_newest_states_that_fit() {
    let (doc, mut history) = edited();
    // Brush Tool repainted Open's background tiles: those are the only pixels no later state
    // holds. Brush Tool's background is the document's own, so a budget below one tile keeps
    // Brush Tool and drops Open. It also pays for that state's own manifest.
    history.max_bytes = 256 * 256;
    let back = load_from_bytes(&save_to_bytes(&with_history(&doc, history.clone()), &SaveOptions::default()).unwrap()).unwrap();
    let h = back.saved_history.expect("the newest state fits");
    assert_eq!(h.states.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(), ["Brush Tool"]);
    assert_eq!(*h.states[0].doc, *history.states[1].doc);
    assert_eq!(h.current_label, "New Layer");

    // A budget of 0 writes no states, so no history at all.
    history.max_bytes = 0;
    let bytes = save_to_bytes(&with_history(&doc, history), &SaveOptions::default()).unwrap();
    assert!(!has_history(&bytes));
    assert_eq!(load_from_bytes(&bytes).unwrap(), doc);
}

/// Saves `doc` with `history` as a directory bundle, lets `damage` change it, and reopens it.
fn reopen_damaged(damage: impl FnOnce(&std::path::Path)) -> Document {
    let (doc, history) = edited();
    let dir = temp_dir("history-damage").join("h.pcraft");
    PcraftWriter::new().save_dir(&with_history(&doc, history), &dir, &SaveOptions::default()).unwrap();
    damage(&dir);
    let back = load_path(&dir).expect("the document opens whatever happened to its history");
    assert_eq!(bare(&back), doc);
    back
}

fn read_blob(dir: &std::path::Path, hash: &str) -> serde_json::Value {
    let path = craft_pcraft_format::blob_path(hash).unwrap();
    let data = std::fs::read(dir.join(&path)).unwrap();
    serde_json::from_slice(&craft_pcraft_bundle::decode_object(&path, &data, 1 << 30).unwrap()).unwrap()
}

/// Stores `bytes` as a blob of the bundle and returns its hash.
fn write_blob(dir: &std::path::Path, bytes: &[u8]) -> String {
    let object = craft_pcraft_bundle::encode_object(craft_pcraft_bundle::ObjectKind::Blob, bytes);
    std::fs::write(dir.join(&object.path), &object.compressed).unwrap();
    object.hash
}

fn edit_manifest(dir: &std::path::Path, f: impl FnOnce(&mut serde_json::Value)) {
    let path = dir.join("manifest.json");
    let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    f(&mut v);
    std::fs::write(&path, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
}

/// Changes the blob that lists the states, stored again under its new hash.
fn edit_history(dir: &std::path::Path, f: impl FnOnce(&mut serde_json::Value)) {
    edit_manifest(dir, |m| {
        let mut list = read_blob(dir, m["history"].as_str().unwrap());
        f(&mut list);
        m["history"] = write_blob(dir, &serde_json::to_vec(&list).unwrap()).into();
    });
}

/// Changes the manifest of the oldest state, stored again under its new hash.
fn edit_first_state(dir: &std::path::Path, f: impl FnOnce(&mut serde_json::Value)) {
    edit_history(dir, |list| {
        let mut state = read_blob(dir, list["states"][0]["manifest"].as_str().unwrap());
        f(&mut state);
        list["states"][0]["manifest"] = write_blob(dir, &serde_json::to_vec(&state).unwrap()).into();
    });
}

#[test]
fn an_edited_history_still_reads() {
    // The helpers above write a bundle the loader accepts, so the refusals below are the damage's.
    let back = reopen_damaged(|dir| edit_history(dir, |v| v["states"][0]["label"] = "Renamed".into()));
    assert_eq!(back.saved_history.unwrap().states[0].label, "Renamed");
    let back = reopen_damaged(|dir| edit_first_state(dir, |v| v["document"]["name"] = "Renamed".into()));
    assert_eq!(back.saved_history.unwrap().states[0].doc.name, "Renamed");
}

#[test]
fn garbage_history_opens_without_history() {
    let back = reopen_damaged(|dir| edit_manifest(dir, |m| m["history"] = write_blob(dir, b"{ not json").into()));
    assert!(back.saved_history.is_none());
}

#[test]
fn a_history_member_that_names_no_blob_opens_without_history() {
    for name in [serde_json::json!("../manifest.json"), serde_json::json!("a".repeat(64)), serde_json::json!(7), serde_json::json!(null)] {
        let back = reopen_damaged(|dir| edit_manifest(dir, |m| m["history"] = name.clone()));
        assert!(back.saved_history.is_none(), "{name}");
    }
}

#[test]
fn missing_history_tiles_open_without_history() {
    let back = reopen_damaged(|dir| {
        // Open's background tiles are held by the history alone: delete every tile the manifest
        // does not name.
        let manifest = std::fs::read_to_string(dir.join("manifest.json")).unwrap();
        for e in std::fs::read_dir(dir.join("tiles")).unwrap() {
            let e = e.unwrap();
            let hash = e.file_name().to_string_lossy().trim_end_matches(".zst").to_string();
            if !manifest.contains(&hash) {
                std::fs::remove_file(e.path()).unwrap();
            }
        }
    });
    assert!(back.saved_history.is_none());
}

#[test]
fn a_manifest_written_by_an_older_version_leaves_no_history_behind() {
    // An older version skips the member, so the manifest it writes back does not name the history
    // any more: nothing stale can come back with the document.
    let back = reopen_damaged(|dir| edit_manifest(dir, |m| drop(m.as_object_mut().unwrap().remove("history").unwrap())));
    assert!(back.saved_history.is_none());
}

#[test]
fn a_newer_history_version_is_ignored() {
    let back = reopen_damaged(|dir| edit_history(dir, |v| v["history_version"] = 99.into()));
    assert!(back.saved_history.is_none());
}

#[test]
fn a_state_that_does_not_decode_drops_the_history() {
    let back = reopen_damaged(|dir| edit_first_state(dir, |v| v["document"]["size"] = "huge".into()));
    assert!(back.saved_history.is_none());
}

/// A past state with a number beyond f32's range would load as infinity that no later save can
/// write back (#6862), so it drops the history like any state that doesn't decode.
#[test]
fn a_state_with_an_out_of_range_number_drops_the_history() {
    let back = reopen_damaged(|dir| edit_first_state(dir, |v| v["document"]["layers"][0]["opacity"] = serde_json::json!(1e39)));
    assert!(back.saved_history.is_none());
}

/// The smallest `max_total_bytes` the bundle `bytes` loads in with `states` states of history.
fn smallest_load_budget(bytes: &[u8], states: usize) -> u64 {
    let loads = |budget: u64| {
        load_from_bytes_with(bytes, &LoadOptions { max_total_bytes: budget, ..Default::default() })
            .is_ok_and(|d| d.saved_history.as_ref().map_or(0, |h| h.states.len()) == states)
    };
    let mut budget = 1u64;
    while !loads(budget) {
        budget *= 2;
        assert!(budget < 1 << 40);
    }
    let mut lo = budget / 2;
    while lo + 1 < budget {
        let mid = (lo + budget) / 2;
        if loads(mid) {
            budget = mid;
        } else {
            lo = mid;
        }
    }
    budget
}

#[test]
fn history_beyond_the_load_budget_opens_without_history() {
    let (doc, history) = edited();
    let with = save_to_bytes(&with_history(&doc, history), &SaveOptions::default()).unwrap();
    // The smallest budget the document alone loads in: the history can't fit beside it.
    let budget = smallest_load_budget(&save_to_bytes(&doc, &SaveOptions::default()).unwrap(), 0);
    let back = load_from_bytes_with(&with, &LoadOptions { max_total_bytes: budget, ..Default::default() }).unwrap();
    assert_eq!(bare(&back), doc);
    assert!(back.saved_history.is_none());
}

#[test]
fn a_history_saved_at_the_load_budget_reopens_with_it() {
    // The history preference allows more than the loader reads back (64 GiB against 16 GiB, and
    // the document's own pixels count too): the save keeps only the states a loader with that
    // budget can reopen, so the newest ones survive instead of the whole history being dropped.
    let (doc, history) = edited();
    let doc_bytes = smallest_load_budget(&save_to_bytes(&doc, &SaveOptions::default()).unwrap(), 0);
    let with_all = save_to_bytes(&with_history(&doc, history.clone()), &SaveOptions::default()).unwrap();
    let all_bytes = smallest_load_budget(&with_all, history.states.len());
    // Room beside the document for Brush Tool's pixels (none: they are the document's own) but
    // not for Open's repainted background.
    let budget = all_bytes - 1;
    assert!(budget > doc_bytes);
    let save_at = |budget: u64| {
        let mut w = PcraftWriter::new();
        w.set_history_load_budget(budget);
        w.save_zip(&with_history(&doc, history.clone()), &SaveOptions::default()).unwrap().0
    };
    let bytes = save_at(budget);
    let back = load_from_bytes_with(&bytes, &LoadOptions { max_total_bytes: budget, ..Default::default() }).unwrap();
    assert_eq!(bare(&back), doc);
    let h = back.saved_history.expect("the states that fit the load budget reopen");
    assert_eq!(h.states.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(), ["Brush Tool"]);

    // A budget the history fits in keeps all of it; one the document alone fills keeps none.
    let back = load_from_bytes_with(&save_at(all_bytes), &LoadOptions { max_total_bytes: all_bytes, ..Default::default() }).unwrap();
    assert_same_history(back.saved_history.as_deref().expect("the whole history fits"), &history);
    let bytes = save_at(doc_bytes);
    assert!(!has_history(&bytes));
}

#[test]
fn remapped_ids_open_without_history() {
    // Targets and states are matched to the document by id: without the file's ids they can't be.
    let (doc, history) = edited();
    let bytes = save_to_bytes(&with_history(&doc, history), &SaveOptions::default()).unwrap();
    let back = load_from_bytes_with(&bytes, &LoadOptions { preserve_ids: false, ..Default::default() }).unwrap();
    assert!(back.saved_history.is_none());
}

#[test]
fn a_directory_save_without_history_removes_the_old_one() {
    let (doc, history) = edited();
    let dir = temp_dir("history-stale").join("h.pcraft");
    let mut w = PcraftWriter::new();
    // A bundle without blobs has no folder for them.
    let files = |kind: &str| std::fs::read_dir(dir.join(kind)).map_or(0, |d| d.count());
    w.save_dir(&doc, &dir, &SaveOptions::default()).unwrap();
    let plain = (files("tiles"), files("blobs"));
    assert!(plain.0 > 0);
    w.save_dir(&with_history(&doc, history), &dir, &SaveOptions::default()).unwrap();
    assert!(load_path(&dir).unwrap().saved_history.is_some());
    assert!(files("tiles") > plain.0 && files("blobs") > plain.1);
    w.save_dir(&doc, &dir, &SaveOptions::default()).unwrap();
    assert_eq!((files("tiles"), files("blobs")), plain, "the earlier pixel states are gone from the bundle");
    let back = load_path(&dir).unwrap();
    assert_eq!(back, doc);
}

#[test]
fn incremental_zip_saves_keep_and_drop_the_history() {
    let (doc, history) = edited();
    let mut w = PcraftWriter::new();
    let (first, _) = w.save_zip(&with_history(&doc, history.clone()), &SaveOptions::default()).unwrap();
    let (second, _) = w.save_zip(&doc, &SaveOptions::default()).unwrap();
    let (third, _) = w.save_zip(&with_history(&doc, history.clone()), &SaveOptions::default()).unwrap();
    assert!(load_from_bytes(&first).unwrap().saved_history.is_some());
    assert!(load_from_bytes(&second).unwrap().saved_history.is_none());
    assert_same_history(load_from_bytes(&third).unwrap().saved_history.as_deref().unwrap(), &history);
}
