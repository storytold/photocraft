use super::*;
use crate::actions_cmds::ActionsExt;
use crate::preset_store::PresetStoreExt;
use serde_json::json;
use std::path::PathBuf;

/// A fresh, empty directory under the system temp dir (tests never write anywhere else).
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!("pc-preset-store-{}-{tag}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        TempDir(d)
    }
    fn files(&self) -> Vec<String> {
        let mut v: Vec<String> = DirBackend::new(&self.0).list().unwrap().into_iter().map(|(n, _)| n).collect();
        v.sort();
        v
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A session with the store in `dir` attached.
fn session(dir: &TempDir) -> (Session, Vec<String>) {
    let mut s = crate::session();
    let w = s.attach_preset_store(open_dir(&dir.0));
    (s, w)
}

/// A session with the in-memory store `mem` attached: for tests about what is stored, not about
/// the disk (a file write is flushed to the disk, which takes long on Windows).
fn mem_session(mem: &MemBackend) -> (Session, Vec<String>) {
    let mut s = crate::session();
    let w = s.attach_preset_store(open(Box::new(mem.clone())));
    (s, w)
}

fn tip8(w: u32, h: u32, seed: u32) -> GrayTile {
    GrayTile::from_fn(w, h, |x, y| ((x * 7 + y * 13 + seed) % 256) as f32 / 255.0)
}

fn tip16(w: u32, h: u32, seed: u32) -> GrayTile {
    let data = (0..w * h).map(|i| (i.wrapping_mul(2654435761).wrapping_add(seed) >> 16) as u16).collect();
    GrayTile { width: w, height: h, data }
}

fn sampled(name: &str, group: &str, tip: GrayTile) -> BrushPreset {
    let brush = BrushSettings { size: 42.0, spacing: 0.1, tip: TipShape::Sampled(tip).into(), ..Default::default() };
    BrushPreset { name: name.into(), brush, builtin: false, group: group.into(), folder: Vec::new(), captures: Default::default() }
}

fn user(s: &Session) -> Vec<BrushPreset> {
    s.tools.presets.iter().filter(|p| !p.builtin).cloned().collect()
}

#[test]
fn tip_codec_round_trips_8_and_16_bit() {
    let t8 = tip8(37, 21, 3);
    let t16 = tip16(40, 33, 9);
    let e8 = encode_tip(&t8);
    let e16 = encode_tip(&t16);
    assert_eq!(e8[6], 8, "8-bit sourced tips are stored at 8 bits");
    assert_eq!(e16[6], 16);
    assert_eq!(decode_tip(&e8).unwrap(), t8);
    assert_eq!(decode_tip(&e16).unwrap(), t16);
}

#[test]
fn tip_decoder_rejects_garbage() {
    let good = encode_tip(&tip16(16, 16, 1));
    for n in 0..good.len() {
        assert!(decode_tip(&good[..n]).is_err(), "truncated at {n}");
    }
    let mut bad = good.clone();
    bad[6] = 12;
    assert!(decode_tip(&bad).is_err());
    // A header claiming a huge bitmap is refused before allocating.
    let mut huge = good.clone();
    huge[7..11].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(decode_tip(&huge).is_err());
    let mut big = good.clone();
    big[7..11].copy_from_slice(&MAX_TIP_SIDE.to_le_bytes());
    big[11..15].copy_from_slice(&MAX_TIP_SIDE.to_le_bytes());
    assert!(decode_tip(&big).is_err());
    let mut rng = 0x1234_5678u32;
    for _ in 0..200 {
        let len = (rng % 64) as usize;
        let v: Vec<u8> = (0..len)
            .map(|_| {
                rng ^= rng << 13;
                rng ^= rng >> 17;
                rng ^= rng << 5;
                rng as u8
            })
            .collect();
        let _ = decode_tip(&v);
        let mut w = b"PCTIP1".to_vec();
        w.extend_from_slice(&v);
        let _ = decode_tip(&w);
    }
}

#[test]
fn duplicate_names_keep_their_factory_entry_and_panel_order_after_restart() {
    let dir = TempDir::new("duplicate-order");
    let (mut s, _) = session(&dir);
    let name = s.tools.presets[0].name.clone();
    let library = Arc::make_mut(&mut *s.tools.presets);
    library.push(sampled("Marker", "G1", tip8(2, 2, 1)));
    library.push(sampled(&name, "G2", tip8(2, 2, 2)));
    library.push(sampled(&name, "G1", tip8(2, 2, 3)));
    library.push(sampled(&name, "G2", tip8(2, 2, 4)));
    s.brush_presets_changed();
    s.sync_preset_store();
    let (reopened, warnings) = session(&dir);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(reopened.tools.presets.as_slice(), s.tools.presets.as_slice());
}

#[test]
fn oversize_panel_order_preserves_the_previous_library() {
    let mem = MemBackend::default();
    let mut s = crate::session();
    s.attach_preset_store(open(Box::new(mem.clone())));
    Arc::make_mut(&mut *s.tools.presets).push(sampled("Original", "G", tip8(2, 2, 1)));
    s.brush_presets_changed();
    s.sync_preset_store();
    let files_before = mem.list().unwrap();
    let oversized = "D".repeat(MAX_INDEX_BYTES as usize / 2);
    Arc::make_mut(&mut *s.tools.presets).extend(["G", "Other"].map(|group| sampled(&oversized, group, tip8(2, 2, 2))));
    s.brush_presets_changed();
    s.sync_preset_store();
    assert!(!s.preset_store_mut().unwrap().take_warnings().is_empty());
    assert_eq!(mem.list().unwrap(), files_before);
    assert_eq!(open(Box::new(mem)).presets.len(), 1);
}

#[test]
fn attaching_the_library_keeps_the_live_or_remembered_duplicate_selected() {
    let mem = MemBackend::default();
    let (first, second, third) = ("one", "two", "three");
    let mut saved = crate::session();
    saved.attach_preset_store(open(Box::new(mem.clone())));
    Arc::make_mut(&mut *saved.tools.presets).extend([first, second, third].map(|group| sampled("D", group, tip8(2, 2, 1))));
    let default = &mut Arc::make_mut(&mut *saved.tools.presets)[0];
    default.brush.spacing = 0.9;
    default.builtin = false;
    saved.brush_presets_changed();
    saved.sync_preset_store();

    let mut live = crate::session();
    Arc::make_mut(&mut *live.tools.presets).push(sampled("D", "", tip8(2, 2, 2)));
    Arc::make_mut(&mut *live.tools.presets).push(sampled("D", first, tip8(2, 2, 3)));
    live.tools.current_preset = Some("D".into());
    let builtin = live.tools.presets[0].name.clone();
    let mut on_default = crate::session();
    on_default.tools.current_preset = Some(builtin.clone());
    on_default.attach_preset_store(open(Box::new(mem.clone())));
    assert_eq!(on_default.tools.current_preset.as_ref(), Some(&builtin), "its saved version took the default brush's place");
    live.tools.tool_presets = vec![("Eraser".into(), "D".into(), 1), ("Pencil".into(), builtin.clone(), 0)];
    live.tools.followed_presets = vec![crate::FollowedPreset { noted: ("D".into(), 0), now: Some(("D".into(), 0)) }];
    live.attach_preset_store(open(Box::new(mem.clone())));
    assert_eq!(live.tools.tool_presets, [("Eraser".into(), "D".into(), 4), ("Pencil".into(), builtin, 0)], "the other tools' presets");
    assert_eq!(live.tools.followed_presets[0].now, Some(("D".into(), 3)), "a recent brush");
    assert_eq!(live.tools.remembered_preset_entry(), Some((Some(String::new()), 0)));
    let groups: Vec<_> = live.tools.presets.iter().filter(|p| p.name == "D").map(|p| p.group.as_str()).collect();
    assert_eq!(groups, [first, second, third, "", first]);

    mem.remove(&group_file_name(first)).unwrap();
    for group in [second, first] {
        let mut restored = crate::session();
        restored.tools.current_preset = Some("D".into());
        restored.tools.pending_preset_entry = Some((Some(group.into()), 0));
        Arc::make_mut(&mut *restored.tools.presets).push(sampled("D", "", tip8(2, 2, 2)));
        assert_eq!(restored.tools.current_preset_index(), None, "not the namesake listed before the library loads");
        Arc::make_mut(&mut *restored.tools.presets).pop();
        restored.attach_preset_store(open(Box::new(mem.clone())));
        if group == second {
            assert_eq!(restored.tools.remembered_preset_entry(), Some((Some(second.into()), 0)));
        } else {
            assert!(restored.tools.current_preset.is_none());
        }
    }
}

#[test]
fn attaching_the_library_keeps_every_live_preset_followed_by_name_and_occurrence() {
    let mem = MemBackend::default();
    let mut saved = crate::session();
    saved.attach_preset_store(open(Box::new(mem.clone())));
    // The stored library keeps the panel order of names that several presets share.
    Arc::make_mut(&mut *saved.tools.presets).extend(["one", "two"].map(|group| sampled("Solo", group, tip8(2, 2, 1))));
    saved.brush_presets_changed();
    saved.sync_preset_store();

    // A preset only the session has, which a view selected by its name: no one noted it.
    let mut live = crate::session();
    Arc::make_mut(&mut *live.tools.presets).push(sampled("Solo", "live", tip8(2, 2, 2)));
    live.attach_preset_store(open(Box::new(mem)));
    let groups: Vec<_> = live.tools.presets.iter().filter(|p| p.name == "Solo").map(|p| p.group.as_str()).collect();
    assert_eq!(groups, ["one", "two", "live"], "the stored namesakes come first");
    let solo = live.tools.followed_presets.iter().find(|f| f.noted == ("Solo".to_string(), 0)).expect("the live preset is followed");
    assert_eq!(solo.now, Some(("Solo".into(), 2)), "its key moved to the live preset");
    let moved = live.tools.followed_presets.iter().filter(|f| f.now.as_ref() != Some(&f.noted)).count();
    assert_eq!(moved, 1, "the factory presets stay where they were");
}

#[test]
fn attaching_the_library_ends_the_key_of_a_factory_preset_it_hides() {
    let mem = MemBackend::default();
    let mut saved = crate::session();
    saved.attach_preset_store(open(Box::new(mem.clone())));
    let hidden = saved.tools.presets[0].name.clone();
    Arc::make_mut(&mut *saved.tools.presets).remove(0);
    saved.brush_presets_changed();
    saved.sync_preset_store();

    // A view selected the factory preset before the store came; a preset saved later under its name is another one.
    let mut live = crate::session();
    live.attach_preset_store(open(Box::new(mem)));
    assert!(live.tools.presets.iter().all(|p| p.name != hidden));
    let gone = live.tools.followed_presets.iter().find(|f| f.noted == (hidden.clone(), 0)).expect("the hidden preset is followed");
    assert_eq!(gone.now, None);
}

#[test]
fn group_with_sampled_8_and_16_bit_tips_round_trips() {
    let dir = TempDir::new("roundtrip");
    let (mut s, w) = session(&dir);
    assert!(w.is_empty(), "{w:?}");
    assert!(dir.files().is_empty(), "attaching an empty store writes nothing");
    let mut a = sampled("Eight", "Inks", tip8(64, 48, 1));
    a.brush.dual_brush.tip = TipShape::Sampled(tip8(12, 12, 5));
    a.brush.texture.pattern = Pattern::Tile(tip16(32, 32, 7));
    let b = sampled("Sixteen", "Inks", tip16(50, 70, 2));
    let mut c = sampled("Shared tip", "Other", tip8(64, 48, 1));
    c.brush.size = 9.0;
    std::sync::Arc::make_mut(&mut *s.tools.presets).extend([a, b, c]);
    s.brush_presets_changed();
    s.sync_preset_store();
    let files = dir.files();
    assert_eq!(files.iter().filter(|f| f.ends_with(".pcbrushes")).count(), 2, "{files:?}");
    // Four distinct bitmaps (the 64×48 tip is shared by two presets) plus the previews of the two
    // 16-bit ones: an 8-bit tip this small is its own preview.
    assert_eq!(files.iter().filter(|f| f.starts_with("tips/")).count(), 6, "{files:?}");
    // The session keeps previews, not the bitmaps (#1843).
    assert!(user(&s).iter().all(|p| matches!(&*p.brush.tip, TipShape::Stored(r) if !r.is_loaded())));
    assert!(files.contains(&INDEX_FILE.to_string()));

    let (t, w) = session(&dir);
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(user(&t), user(&s));
    let order: Vec<String> = user(&t).into_iter().map(|p| p.name).collect();
    assert_eq!(order, ["Eight", "Sixteen", "Shared tip"]);
    // Nothing changed: reloading rewrote nothing.
    let before: Vec<_> = DirBackend::new(&dir.0).list().unwrap();
    let mut t = t;
    t.brush_presets_changed();
    t.sync_preset_store();
    assert_eq!(DirBackend::new(&dir.0).list().unwrap(), before);
}

#[test]
fn startup_with_many_groups_loads_them_all() {
    let mem = MemBackend::default();
    let (mut s, _) = mem_session(&mem);
    for g in 0..25 {
        std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled(&format!("P{g}"), &format!("Group {g}"), tip8(16, 16, g)));
    }
    s.brush_presets_changed();
    s.sync_preset_store();
    let (t, w) = mem_session(&mem);
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(user(&t).len(), 25);
    let groups: Vec<String> = user(&t).iter().map(|p| p.group.clone()).fold(Vec::new(), |mut v, g| {
        if !v.contains(&g) {
            v.push(g);
        }
        v
    });
    assert_eq!(groups, (0..25).map(|g| format!("Group {g}")).collect::<Vec<_>>(), "group order survives");
}

/// Make every group file in `dir` look written before the built-in groups were renamed (#17654).
fn as_written_before_the_rename(dir: &TempDir) {
    for f in dir.files().into_iter().filter(|f| f.ends_with(".pcbrushes")) {
        let path = dir.0.join(&f);
        let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        v.as_object_mut().unwrap().remove("currentNames");
        std::fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();
    }
}

fn groups(s: &Session) -> Vec<(String, String)> {
    user(s).into_iter().map(|p| (p.name, p.group)).collect()
}

#[test]
fn presets_saved_in_an_old_built_in_group_name_load_into_the_renamed_group() {
    // #17654: "General" became "General Brushes"; an edited built-in or a user preset saved in the
    // old name must not show up as a second group beside the renamed one.
    let dir = TempDir::new("renamed-group");
    let (mut s, _) = session(&dir);
    std::sync::Arc::make_mut(&mut *s.tools.presets).extend([sampled("Hard Round", "General", tip8(16, 16, 1)), sampled("Mine", "Dry Media", tip8(20, 16, 2))]);
    s.brush_presets_changed();
    s.sync_preset_store();
    as_written_before_the_rename(&dir);
    assert!(dir.files().contains(&group_file_name("General")));

    let (t, w) = session(&dir);
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(groups(&t), [("Hard Round".to_string(), "General Brushes".to_string()), ("Mine".to_string(), "Dry Media Brushes".to_string())]);
    assert!(t.tools.presets.iter().all(|p| p.group != "General" && p.group != "Dry Media"), "no group keeps an old name");
    // Attaching synced: the groups are saved under the new names and the old files are gone.
    let files = dir.files();
    assert!(files.contains(&group_file_name("General Brushes")) && !files.contains(&group_file_name("General")), "{files:?}");
    let (u, w) = session(&dir);
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(groups(&u), groups(&t), "the renamed groups survive another restart");
}

#[test]
fn an_old_group_file_and_its_tips_stay_until_the_renamed_group_is_saved() {
    let dir = TempDir::new("renamed-group-unsaved");
    let (mut s, _) = session(&dir);
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("Mine", "General", tip8(24, 16, 3)));
    s.brush_presets_changed();
    s.sync_preset_store();
    as_written_before_the_rename(&dir);
    let before = dir.files();
    // A directory where the renamed group's file goes: writing it fails.
    let blocker = dir.0.join(group_file_name("General Brushes"));
    std::fs::create_dir_all(&blocker).unwrap();

    let (_, w) = session(&dir);
    assert!(w.iter().any(|w| w.contains("General Brushes")), "the failed save is reported: {w:?}");
    let after = dir.files();
    assert!(before.iter().all(|f| after.contains(f)), "the old file and its tips stay: {before:?} -> {after:?}");

    std::fs::remove_dir(&blocker).unwrap();
    let (t, w) = session(&dir);
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(groups(&t), [("Mine".to_string(), "General Brushes".to_string())], "the preset is intact");
    let files = dir.files();
    assert!(files.contains(&group_file_name("General Brushes")) && !files.contains(&group_file_name("General")), "the retry moves it: {files:?}");
}

#[test]
fn a_user_group_named_like_an_old_built_in_group_keeps_its_name() {
    // The built-ins no longer use "General", so a user may name a group that; only files written
    // before the rename are moved (#17654).
    let dir = TempDir::new("user-general");
    let (mut s, _) = session(&dir);
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("Mine", "General", tip8(16, 20, 4)));
    s.brush_presets_changed();
    s.sync_preset_store();
    let (t, w) = session(&dir);
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(groups(&t), [("Mine".to_string(), "General".to_string())]);
}

#[test]
fn reordering_only_built_in_presets_persists() {
    let names = |s: &Session| s.tools.presets.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
    let dir = TempDir::new("reorder-builtin");
    let (mut s, _) = session(&dir);
    let group = s.tools.presets[0].group.clone();
    let last = s.tools.presets.iter().rfind(|p| p.builtin && p.group == group).unwrap().name.clone();
    let first = s.tools.presets[0].name.clone();
    assert_ne!(last, first);
    s.execute("brush.presets.move", json!({"name": last, "before": first})).unwrap();
    assert_eq!(s.tools.presets[0].name, last);
    let (t, w) = session(&dir);
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(names(&t), names(&s), "the new built-in order survives a restart");
}

#[test]
fn a_group_file_with_an_overlong_group_name_is_skipped() {
    let mem = MemBackend::default();
    let long = "g".repeat(MAX_GROUP_NAME_BYTES + 1);
    let body = format!(r#"{{"format":"{GROUP_FORMAT}","version":1,"group":"{long}","presets":[]}}"#);
    mem.files.lock().unwrap().insert("long-00000000.pcbrushes".into(), body.into_bytes());
    let o = open(Box::new(mem));
    assert!(o.presets.is_empty());
    assert!(o.warnings.iter().any(|w| w.contains("group name")), "{:?}", o.warnings);
}

#[test]
fn a_group_name_over_the_limit_is_not_written() {
    let dir = TempDir::new("long-group");
    let (mut s, _) = session(&dir);
    let long = "g".repeat(MAX_GROUP_NAME_BYTES + 1);
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("Long", &long, tip8(8, 8, 1)));
    s.brush_presets_changed();
    s.sync_preset_store();
    let w = s.preset_store_mut().unwrap().take_warnings();
    assert!(w.iter().any(|w| w.contains("group name")), "{w:?}");
    let (t, _) = session(&dir);
    assert!(photocraft_paint::presets::find(&t.tools.presets, "Long").is_none());
}

#[test]
fn corrupt_and_oversized_files_are_skipped_with_a_warning() {
    let dir = TempDir::new("corrupt");
    let (mut s, _) = session(&dir);
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("Good", "Fine", tip8(8, 8, 1)));
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("Lost", "Broken tip", tip16(9, 9, 2)));
    s.brush_presets_changed();
    s.sync_preset_store();
    let be = DirBackend::new(&dir.0);
    be.write("junk-00000000.pcbrushes", b"{not json").unwrap();
    be.write("wrong-00000000.pcbrushes", br#"{"format":"other","version":1,"group":"x","presets":[]}"#).unwrap();
    // Corrupt the 16-bit tip of "Broken tip".
    let h = tip_hash(&tip16(9, 9, 2));
    be.write(&tip_file(&h), b"PCTIP1\x10garbage").unwrap();
    let (mut t, w) = session(&dir);
    assert_eq!(w.len(), 2, "{w:?}");
    assert!(photocraft_paint::presets::find(&t.tools.presets, "Good").is_some());
    // Full tips load when a brush is used (#1843): the broken one fails then, not at start.
    assert!(photocraft_paint::presets::find(&t.tools.presets, "Lost").is_some());
    let mut lost = photocraft_paint::presets::find(&t.tools.presets, "Lost").unwrap().brush.clone();
    let e = t.load_brush_tips(&mut lost).unwrap_err();
    assert!(e.contains(&h), "{e}");
    let mut good = photocraft_paint::presets::find(&t.tools.presets, "Good").unwrap().brush.clone();
    t.load_brush_tips(&mut good).unwrap();
    // The broken files are left alone for the user (never deleted by a sync).
    std::sync::Arc::make_mut(&mut *t.tools.presets).push(sampled("Another", "Fine", tip8(8, 8, 3)));
    t.brush_presets_changed();
    t.sync_preset_store();
    let files = dir.files();
    assert!(files.contains(&"junk-00000000.pcbrushes".to_string()) && files.contains(&tip_file(&h)), "{files:?}");

    // Oversized files are refused without reading them whole.
    let mem = MemBackend::default();
    mem.files.lock().unwrap().insert("big-00000000.pcbrushes".into(), vec![b' '; MAX_GROUP_BYTES as usize + 1]);
    mem.files.lock().unwrap().insert(INDEX_FILE.into(), b"[1,2".to_vec());
    let o = open(Box::new(mem));
    assert!(o.presets.is_empty());
    assert_eq!(o.warnings.len(), 2, "{:?}", o.warnings);
}

#[test]
fn backends_refuse_paths_outside_the_store() {
    let mem = MemBackend::default();
    for n in ["../x.pcbrushes", "a/b.pcbrushes", "tips/../x", ".hidden", "", "tips/"] {
        assert!(mem.write(n, b"x").is_err(), "{n}");
    }
    assert!(group_file_name("../../etc/passwd").ends_with(".pcbrushes"));
    assert!(valid_name(&group_file_name("../../etc/passwd")));
    assert!(valid_name(&group_file_name("")));
    assert!(valid_name(&group_file_name("日本語 ブラシ")));
    assert_ne!(group_file_name("a/b"), group_file_name("a_b"));
}

/// `cargo test --release -p photocraft-engine --lib preset_store::tests::bench_load_500 -- --ignored --nocapture`
#[test]
#[ignore]
fn bench_load_500_sampled_presets() {
    let dir = TempDir::new("bench");
    let (mut s, _) = session(&dir);
    for i in 0..500u32 {
        // A mix of 8-bit (most .abr tips) and 16-bit tips, 64..319 px.
        let side = 64 + (i * 37) % 256;
        let t = if i % 4 == 0 { tip16(side, side, i) } else { tip8(side, side, i) };
        std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled(&format!("Brush {i}"), &format!("Set {}", i / 50), t));
    }
    s.brush_presets_changed();
    let t0 = std::time::Instant::now();
    s.sync_preset_store();
    let write = t0.elapsed();
    let bytes = s.preset_store().unwrap().bytes();
    let t0 = std::time::Instant::now();
    let o = open_dir(&dir.0);
    let load = t0.elapsed();
    assert_eq!(o.presets.len(), 500);
    let t0 = std::time::Instant::now();
    s.execute("edit.presets.presetManager", json!({"action": "rename", "kind": "brushes", "name": "Brush 3", "newName": "Renamed"})).unwrap();
    let rename = t0.elapsed();
    eprintln!("500 sampled presets: {:.1} MB on disk; write {write:?}, load {load:?}, rename {rename:?}", bytes as f64 / 1e6);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_store_directory_that_does_not_exist_yet_opens_without_warnings() {
    // Windows reports a file under a missing directory as "path not found" (os error 3), not
    // "file not found"; both mean an empty store, as on a first launch.
    let parent = TempDir::new("missing-store");
    let dir = parent.0.join("not-created-yet");
    assert!(!dir.exists());
    let opened = open_dir(&dir);
    assert!(opened.warnings.is_empty(), "{:?}", opened.warnings);
    assert!(opened.actions.actions().is_empty());
    let err = DirBackend::new(&dir).read(ACTIONS_FILE, MAX_ACTIONS_BYTES).unwrap_err();
    assert!(missing_file(&err), "{err}");
}

fn cache(s: &Session) -> TipCacheStats {
    s.preset_store().unwrap().tip_cache()
}

#[test]
fn a_store_without_previews_makes_them_once_and_then_loads_lazily() {
    // A store written before #1843: group files without tip sizes, no preview files.
    let mem = MemBackend::default();
    let tips = [tip16(300, 200, 1), tip8(40, 40, 2)];
    let hashes: Vec<String> = tips.iter().map(tip_hash).collect();
    for (t, h) in tips.iter().zip(&hashes) {
        mem.write(&tip_file(h), &encode_tip(t)).unwrap();
    }
    let group = json!({"format": GROUP_FORMAT, "version": 1, "group": "Old", "presets": [
        {"name": "Old A", "brush": {"size": 30}, "tips": {"tip": hashes[0], "texture": hashes[1]}},
        {"name": "Old B", "brush": {"size": 12}, "tips": {"tip": hashes[1]}},
    ]});
    let file = group_file_name("Old");
    mem.write(&file, &serde_json::to_vec(&group).unwrap()).unwrap();

    let mut s = crate::session();
    let w = s.attach_preset_store(open(Box::new(mem.clone())));
    assert!(w.is_empty(), "{w:?}");
    let a = photocraft_paint::presets::find(&s.tools.presets, "Old A").unwrap().clone();
    assert!(matches!(&*a.brush.tip, TipShape::Stored(r) if (r.width, r.height) == (300, 200) && !r.is_loaded()));
    assert!(matches!(&a.brush.texture.pattern, Pattern::Stored(r) if r.key == hashes[1]));
    // Attaching rewrote the group with sizes and previews.
    let rewritten: serde_json::Value = serde_json::from_slice(&mem.read(&file, MAX_GROUP_BYTES).unwrap()).unwrap();
    assert_eq!(rewritten["tips"][&hashes[0]]["width"], 300);
    assert_eq!(rewritten["presets"][0]["brush"]["size"], 30.0);
    // The next start reads previews only and changes nothing.
    let files = mem.list().unwrap();
    let mut t = crate::session();
    assert!(t.attach_preset_store(open(Box::new(mem.clone()))).is_empty());
    assert_eq!(mem.list().unwrap(), files);
    assert_eq!(user(&t), user(&s));
    let mut old_a = photocraft_paint::presets::find(&t.tools.presets, "Old A").unwrap().brush.clone();
    t.load_brush_tips(&mut old_a).unwrap();
    assert_eq!(old_a.tip.bitmap(), Some(&tips[0]));
    assert_eq!(old_a.texture.pattern.bitmap(), Some(&tips[1]));
    assert_eq!(cache(&t).decodes, 2);
    // Exported presets embed the full bitmaps, as before.
    let out = t.execute("edit.presets.exportImportPresets", json!({"action": "export"})).unwrap();
    let back: Vec<BrushPreset> = serde_json::from_value(out["data"]["brushes"].clone()).unwrap();
    let a = back.iter().find(|p| p.name == "Old A").unwrap();
    assert_eq!(a.brush.tip, TipShape::Sampled(tips[0].clone()).into());
    assert_eq!(a.brush.texture.pattern, Pattern::Tile(tips[1].clone()));
}

/// A v6 `.abr` whose presets sit in Photoshop folders (`phry`).
fn abr_with_folders(presets: &[(&str, &[&str])]) -> Vec<u8> {
    use craft_psd::descriptor::{Descriptor, UnicodeString, Value};
    let descs: Vec<Descriptor> = presets.iter().map(|(n, _)| Descriptor::new("brushPreset").with("Nm  ", Value::Text(UnicodeString::new_nul(n)))).collect();
    let folders: Vec<Vec<String>> = presets.iter().map(|(_, f)| f.iter().map(|x| x.to_string()).collect()).collect();
    craft_psd::abr::write_v6_folders(2, &[], &[], &descs, &folders, true).unwrap()
}

#[test]
fn imported_abr_folders_persist_and_old_stores_load_flat() {
    let dir = TempDir::new("abr-folders");
    let (mut s, _) = session(&dir);
    let abr = abr_with_folders(&[("Loose", &[]), ("Pen", &["Inks"]), ("Nib", &["Inks", "Fine"]), ("Kit Chalk", &["Dry"])]);
    let r = s.execute("brush.presets.importAbr", json!({"data": photocraft_paint::tile::b64_encode(&abr), "group": "Kit"})).unwrap();
    assert_eq!((r["count"].as_u64(), r["folders"].as_u64()), (Some(4), Some(3)));
    let folder = |s: &Session, n: &str| photocraft_paint::presets::find(&s.tools.presets, n).unwrap().folder.join("/");
    assert_eq!((folder(&s, "Loose"), folder(&s, "Nib"), folder(&s, "Kit Chalk")), ("".into(), "Inks/Fine".into(), "Dry".into()));
    // One group file still holds the whole imported set, folders included.
    let groups: Vec<String> = dir.files().into_iter().filter(|f| f.ends_with(".pcbrushes")).collect();
    assert_eq!(groups, [group_file_name("Kit")]);
    let (t, w) = session(&dir);
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(user(&t), user(&s));
    // Renaming a nested folder rewrites the group; the next start sees the new name.
    s.execute("brush.presets.renameGroup", json!({"group": "Kit", "folder": ["Inks"], "newName": "Ink"})).unwrap();
    let (t, _) = session(&dir);
    assert_eq!(folder(&t, "Nib"), "Ink/Fine");
    // Exported preset files keep the folders.
    let out = s.execute("edit.presets.exportImportPresets", json!({"action": "export"})).unwrap();
    assert_eq!(out["data"]["brushes"].as_array().unwrap().iter().find(|b| b["name"] == "Nib").unwrap()["folder"], json!(["Ink", "Fine"]));

    // A group file written before #1851 has no `folder`: every preset loads directly in its group,
    // without a warning and without rewriting the file.
    let mem = MemBackend::default();
    let old = json!({"format": GROUP_FORMAT, "version": 1, "group": "Old", "presets": [{"name": "Plain", "brush": {"size": 5}}]});
    let file = group_file_name("Old");
    mem.write(&file, &serde_json::to_vec(&old).unwrap()).unwrap();
    let before = mem.read(&file, MAX_GROUP_BYTES).unwrap();
    let mut o = crate::session();
    assert!(o.attach_preset_store(open(Box::new(mem.clone()))).is_empty());
    let p = photocraft_paint::presets::find(&o.tools.presets, "Plain").unwrap();
    assert!(p.group == "Old" && p.folder.is_empty());
    assert_eq!(mem.read(&file, MAX_GROUP_BYTES).unwrap(), before);
    // A hand-edited folder path is bounded.
    let deep = json!({"format": GROUP_FORMAT, "version": 1, "group": "Deep", "presets": [
        {"name": "Deep", "brush": {}, "folder": vec!["x"; 1000]},
        {"name": "Blank", "brush": {}, "folder": ["", "  "]},
    ]});
    mem.write(&group_file_name("Deep"), &serde_json::to_vec(&deep).unwrap()).unwrap();
    let mut d = crate::session();
    d.attach_preset_store(open(Box::new(mem.clone())));
    assert_eq!(photocraft_paint::presets::find(&d.tools.presets, "Deep").unwrap().folder.len(), crate::brush_preset_cmds::MAX_FOLDER_DEPTH);
    assert!(photocraft_paint::presets::find(&d.tools.presets, "Blank").unwrap().folder.is_empty());
}

/// Moving a group into another group's folder rewrites the target group's file and removes the
/// moved group's; moving a folder out to the top level makes a group file for it (#2014).
#[test]
fn folders_moved_into_other_folders_persist() {
    let dir = TempDir::new("folder-into");
    let (mut s, _) = session(&dir);
    let set = abr_with_folders(&[("Kit Loose", &[]), ("Kit Pen", &["Inks"]), ("Kit Nib", &["Inks", "Fine"])]);
    let other = abr_with_folders(&[("Pack Chalk", &["Dry"])]);
    s.execute("brush.presets.importAbr", json!({"data": photocraft_paint::tile::b64_encode(&set), "group": "Kit"})).unwrap();
    s.execute("brush.presets.importAbr", json!({"data": photocraft_paint::tile::b64_encode(&other), "group": "Pack"})).unwrap();
    let group_files = |d: &TempDir| -> Vec<String> { d.files().into_iter().filter(|f| f.ends_with(".pcbrushes")).collect() };
    let mut both = vec![group_file_name("Kit"), group_file_name("Pack")];
    both.sort();
    assert_eq!(group_files(&dir), both);
    s.execute("brush.presets.moveGroup", json!({"group": "Pack", "into": {"group": "Kit", "folder": ["Inks"]}})).unwrap();
    assert_eq!(group_files(&dir), [group_file_name("Kit")]);
    let (t, w) = session(&dir);
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(user(&t), user(&s));
    let folder = |s: &Session, n: &str| {
        let p = photocraft_paint::presets::find(&s.tools.presets, n).unwrap();
        format!("{}:{}", p.group, p.folder.join("/"))
    };
    assert_eq!(folder(&t, "Pack Chalk"), "Kit:Inks/Pack/Dry");
    // Out to the top level: a group (and file) of its own.
    s.execute("brush.presets.moveGroup", json!({"group": "Kit", "folder": ["Inks", "Pack"], "into": {}})).unwrap();
    let mut both = vec![group_file_name("Kit"), group_file_name("Pack")];
    both.sort();
    assert_eq!(group_files(&dir), both);
    let (t, _) = session(&dir);
    assert_eq!(folder(&t, "Pack Chalk"), "Pack:Dry");
    assert_eq!(folder(&t, "Kit Nib"), "Kit:Inks/Fine");
}

/// #10585: the remembered folder state of a set the loaded library doesn't have is dropped at attach; the sets of
/// the stored actions and the session's own sets keep theirs.
#[test]
fn action_folder_preferences_of_missing_sets_are_dropped_at_attach() {
    let mem = MemBackend::default();
    let file = r#"{"version":1,"actions":[{"name":"Sharpen","steps":[],"set":"Kept.Set"}]}"#;
    mem.files.lock().unwrap().insert(ACTIONS_FILE.into(), file.as_bytes().to_vec());
    let mut s = crate::session();
    s.edit_prefs(|prefs| {
        for name in ["Kept.Set", "Empty.Set", "Gone.Set"] {
            prefs.collapsed_action_sets.insert(name.into(), true);
        }
    });
    s.execute("actions.newSet", json!({"name": "Empty.Set"})).unwrap();
    s.attach_preset_store(open(Box::new(mem)));
    let kept: Vec<&str> = s.prefs().collapsed_action_sets.keys().map(String::as_str).collect();
    assert_eq!(kept, ["Empty.Set", "Kept.Set"]);
}

#[test]
fn an_actions_file_that_failed_to_load_is_not_overwritten() {
    // e.g. written by a newer PhotoCraft: skipped on load, so recording an action must not replace it.
    let mem = MemBackend::default();
    let newer = br#"{"version":2,"actions":[{"name":"Keep","steps":[]}]}"#.to_vec();
    mem.files.lock().unwrap().insert(ACTIONS_FILE.into(), newer.clone());
    let mut s = crate::session();
    s.edit_prefs(|prefs| {
        prefs.collapsed_action_sets.insert("Unread.Set".into(), true);
    });
    s.attach_preset_store(open(Box::new(mem.clone())));
    assert_eq!(s.prefs().collapsed_action_sets.get("Unread.Set"), Some(&true));
    s.execute("actions.record", json!({"name": "New"})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    s.sync_preset_store();
    assert_eq!(mem.files.lock().unwrap().get(ACTIONS_FILE), Some(&newer), "an actions file the store could not read was overwritten");
    assert!(!s.preset_store_mut().unwrap().take_warnings().is_empty());
}

// A PhotoCraft actions file that keyed calls and shortcuts by stored action id loads without them:
// the calls and the `actions.playById:<id>` keys move to the actions loading gave the ids, and the
// file is written back once without them.
#[test]
fn stored_action_ids_move_to_names_on_load() {
    let id = "0123456789abcdef0123456789abcdef";
    let mem = MemBackend::default();
    let file = format!(
        r#"{{"version":1,"actions":[
            {{"name":"Same","steps":[],"legacy_shortcut_owner":true}},
            {{"name":"Same","steps":[],"action_id":"{id}"}},
            {{"name":"Caller","steps":[["actions.play",{{"action":"Same","actionId":"{id}"}}]]}}]}}"#
    );
    mem.files.lock().unwrap().insert(ACTIONS_FILE.into(), file.into_bytes());
    let mut s = crate::session();
    s.edit_prefs(|prefs| {
        prefs.shortcuts.insert(format!("actions.playById:{id}"), "F6".into());
    });
    s.attach_preset_store(open(Box::new(mem.clone())));
    let names: Vec<&str> = s.actions().list.actions().iter().map(|action| action.name.as_str()).collect();
    assert_eq!(names, ["Same", "Same", "Caller"], "loading keeps both names (#26172)");
    assert_eq!(s.actions().list.actions()[2].steps[0].params, json!({"action": 1}), "the call reaches the second Same by its row");
    let key = crate::actions_cmds::play_shortcut_id(s.actions().list.actions(), 1).unwrap();
    assert_eq!(s.prefs().shortcuts.get(&key).map(String::as_str), Some("F6"), "the key is the second Same's own");
    assert!(!s.prefs().shortcuts.keys().any(|key| key.starts_with("actions.playById:")));
    let saved = String::from_utf8(mem.files.lock().unwrap()[ACTIONS_FILE].clone()).unwrap();
    assert!(!saved.contains(id), "{saved}");
}

#[test]
fn startup_attachment_keeps_numeric_calls_in_their_source_list() {
    use crate::actions_cmds::{Action, ActionStep};

    let mem = MemBackend::default();
    let store = json!({"version": 1, "actions": [
        {"name": "Target", "steps": [["layer.new.layer", {"name": "From saved target"}]]},
        {"name": "Clash", "steps": []},
        {"name": "Caller", "steps": [["actions.play", {"action": 0}]]},
        {"name": "Other", "steps": [
            ["actions.play", {"action": 1}],
            ["file.automate.batch", {"action": 0}],
            ["file.automate.createDroplet", {"action": 0}],
            ["file.automate.batch", {"steps": [["actions.play", {"action": 0}]]}],
            ["file.automate.batch", {"steps": [["actions.play", {"action": 0}]], "calledActions": []}],
            ["actions.play", {"action": 4}]
        ]}
    ]});
    mem.write(ACTIONS_FILE, &serde_json::to_vec(&store).unwrap()).unwrap();
    let mut s = crate::session();
    s.actions_mut().list.push(Action::new("Clash", Vec::new())).unwrap();
    let early = vec![ActionStep::new("actions.play", json!({"action": 0})), ActionStep::new("actions.play", json!({"action": 2}))];
    s.actions_mut().list.push(Action::new("Early", early)).unwrap();
    assert!(s.attach_preset_store(open(Box::new(mem.clone()))).is_empty());

    s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    let played = s.execute("actions.play", json!({"action": "Caller"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert_eq!(s.active().unwrap().doc.layers.last().unwrap().name, "From saved target");

    let mut reopened = crate::session();
    assert!(reopened.attach_preset_store(open(Box::new(mem))).is_empty());
    let effective_steps = |name| {
        let action = reopened.actions().list.actions().iter().find(|action| action.name == name).unwrap();
        action
            .steps
            .iter()
            .map(|step| (&step.command, crate::actions_cmds::playback_params(&reopened, &step.command, &step.params).unwrap()))
            .collect::<Vec<_>>()
    };
    assert_eq!(json!(effective_steps("Early")), json!([["actions.play", {"action": 0}], ["actions.play", {"action": -1}]]));
    assert_eq!(
        json!(effective_steps("Other")),
        json!([
            ["actions.play", {"action": -1}],
            ["file.automate.batch", {"action": 2}],
            ["file.automate.createDroplet", {"action": 2}],
            ["file.automate.batch", {"steps": [["actions.play", {"action": 2}]]}],
            ["file.automate.batch", {"steps": [["actions.play", {"action": 0}]], "calledActions": []}],
            ["actions.play", {"action": -1}]
        ])
    );

    let scoped_batch = json!({
        "source": "open",
        "action": "Caller",
        "calledActions": [{"name": "Embedded", "steps": [["layer.new.layer", {"name": "From embedded target"}]]}],
    });
    for session in [&mut s, &mut reopened] {
        if session.active().is_none() {
            session.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
        }
        let played = session.execute("file.automate.batch", scoped_batch.clone()).unwrap();
        assert_eq!(played["errors"], json!([]), "{played}");
        assert_eq!(session.active().unwrap().doc.layers.last().unwrap().name, "From embedded target");
    }

    let mut steps = [("file.automate.batch".into(), scoped_batch)];
    let captured = crate::actions_cmds::called_actions(reopened.actions().list.actions(), &mut steps);
    let mut droplet_session = crate::session();
    droplet_session.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    droplet_session.actions_mut().list = ActionList::from_file(ActionsFile::new(captured, Vec::new()));
    let [(command, params)] = steps;
    let played = droplet_session.execute(&command, params).unwrap();
    assert_eq!(played["errors"], json!([]), "{played}");
    assert_eq!(droplet_session.active().unwrap().doc.layers.last().unwrap().name, "From embedded target");
}

#[test]
fn duplicating_startup_rows_keeps_live_and_embedded_action_targets() {
    use crate::actions_cmds::Action;

    for duplicate in [json!({"action": "Early A"}), json!({"set": "Startup"})] {
        let mem = MemBackend::default();
        let stored = json!({"version": 1, "actions": [
            {"name": "Saved Target", "steps": [["layer.new.layer", {"name": "Live target"}]]},
            {"name": "Caller", "steps": [["actions.play", {"action": 0}]]},
        ]});
        mem.write(ACTIONS_FILE, &serde_json::to_vec(&stored).unwrap()).unwrap();
        let mut s = crate::session();
        for name in ["Early A", "Early B"] {
            let mut action = Action::new(name, Vec::new());
            action.set = Some("Startup".into());
            s.actions_mut().list.push(action).unwrap();
        }
        assert!(s.attach_preset_store(open(Box::new(mem.clone()))).is_empty());

        let duplicate_row = s.execute("actions.duplicate", duplicate.clone()).unwrap()["index"].as_u64().unwrap() as usize;
        let target_row = s.actions().list.actions().iter().position(|action| action.name == "Saved Target").unwrap();
        assert!(duplicate_row < target_row && target_row > 2, "the live target shifted after {duplicate}");
        s.sync_preset_store();

        let mut reopened = crate::session();
        assert!(reopened.attach_preset_store(open(Box::new(mem))).is_empty());
        for session in [&mut s, &mut reopened] {
            session.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
            let played = session.execute("actions.play", json!({"action": "Caller"})).unwrap();
            assert!(played.get("failed").is_none(), "{duplicate}: {played}");
            assert_eq!(session.active().unwrap().doc.layers.last().unwrap().name, "Live target");

            let run = session
                .execute(
                    "file.automate.batch",
                    json!({
                "source": "open",
                "action": "Caller",
                "calledActions": [{"name": "Embedded", "steps": [["layer.new.layer", {"name": "Embedded target"}]]}],
            } ),
                )
                .unwrap();
            assert_eq!(run["errors"], json!([]), "{duplicate}: {run}");
            assert_eq!(session.active().unwrap().doc.layers.last().unwrap().name, "Embedded target");
        }
    }
}

#[test]
fn explicitly_edited_steps_keep_their_choice_when_returned_to_a_relocated_index() {
    use crate::actions_cmds::{Action, restore_embedded_indices};

    let mem = MemBackend::default();
    let stored = json!({"version": 1, "actions": [
        {"name": "First", "steps": []},
        {"name": "Second", "steps": []},
        {"name": "Caller", "steps": [
            ["file.automate.batch", {"source": "open", "action": 1}],
            ["actions.play", {"action": 1}],
        ]},
    ]});
    mem.write(ACTIONS_FILE, &serde_json::to_vec(&stored).unwrap()).unwrap();
    let mut s = crate::session();
    s.actions_mut().list.push(Action::new("Early", Vec::new())).unwrap();
    assert!(s.attach_preset_store(open(Box::new(mem.clone()))).is_empty());
    s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();

    let mut before_edit: Vec<_> = s.actions().list.actions()[3].steps.iter().map(|step| (step.command.clone(), step.params.clone())).collect();
    assert!(before_edit.iter().all(|(_, p)| p["action"] == 2));
    let old_settings = before_edit.clone();
    restore_embedded_indices(&mut before_edit);
    assert!(before_edit.iter().all(|(_, p)| p["action"] == 1));
    let get = s.execute("actions.get", json!({"action": "Caller"})).unwrap();
    assert_eq!(get["steps"], json!([["file.automate.batch", {"source": "open", "action": 2}], ["actions.play", {"action": 2}]]));

    for index in [1, 2] {
        let mut batch = old_settings[0].1.clone();
        batch["action"] = json!(index);
        let edited = s.execute("actions.recordAgain", json!({"action": "Caller", "step": 0, "params": batch})).unwrap();
        assert_eq!(edited["result"]["errors"], json!([]), "{edited}");
        let mut play = old_settings[1].1.clone();
        play["action"] = json!(index);
        s.execute("actions.delete", json!({"action": "Caller", "step": 1})).unwrap();
        s.execute("actions.insert", json!({"action": "Caller", "id": "actions.play", "params": play})).unwrap();
    }
    s.sync_preset_store();

    let mut reopened = crate::session();
    assert!(reopened.attach_preset_store(open(Box::new(mem))).is_empty());
    let mut changed: Vec<_> = reopened.actions().list.actions()[3].steps.iter().map(|step| (step.command.clone(), step.params.clone())).collect();
    restore_embedded_indices(&mut changed);
    assert!(changed.iter().all(|(_, p)| p["action"] == 2), "the explicit selection survives: {changed:?}");
}

/// A large pattern opens as a small preview (texture libraries run to gigabytes) and is read at
/// full size when it is used; its preview file goes with it on delete.
#[test]
fn large_patterns_load_on_use() {
    let dir = TempDir::new("patterns-large");
    let (mut s, _) = session(&dir);
    s.execute("file.new", json!({"width": 300, "height": 200})).unwrap();
    crate::tests::fill_active(&mut s, None, "#ffffff");
    crate::tests::fill_active(&mut s, Some(photocraft_geom::Rect::new(250, 150, 300, 200)), "#ff0000");
    s.execute("edit.definePattern", json!({"name": "Big"})).unwrap();
    assert_eq!(dir.files().iter().filter(|f| f.ends_with(".preview.pat")).count(), 1);

    let (mut t, w) = session(&dir);
    assert!(w.is_empty(), "{w:?}");
    let held = t.patterns.items.iter().find(|p| p.name == "Big").unwrap();
    assert!(held.width <= PATTERN_PREVIEW_SIDE && held.height <= PATTERN_PREVIEW_SIDE, "held as a preview: {}x{}", held.width, held.height);
    let listed = t.execute("pattern.list", json!({})).unwrap();
    let big = listed.as_array().unwrap().iter().find(|p| p["name"] == "Big").unwrap();
    assert_eq!((big["width"].as_u64(), big["height"].as_u64()), (Some(300), Some(200)), "the list reports the full size");
    // Checks that only need the pattern's id (Pattern Stamp's enabled state) don't read its file.
    let id = t.patterns.items.iter().find(|p| p.name == "Big").unwrap().id.clone();
    let file = dir.0.join(patterns::file_name_for_test(&id));
    let moved = file.with_extension("moved");
    std::fs::rename(&file, &moved).unwrap();
    assert_eq!(crate::pattern_cmds::resolve_id(&t, "Big"), Some(id.clone()));
    assert!(crate::pattern_cmds::resolve(&t, "Big").is_none(), "the full pixels come from the file");
    std::fs::rename(&moved, &file).unwrap();
    let full = crate::pattern_cmds::resolve(&t, "Big").unwrap();
    assert_eq!((full.width, full.height), (300, 200));
    assert!(full.surface.pixel(280, 180)[1] < 0.01 && full.surface.pixel(10, 10)[1] > 0.99, "full pixels");
    // Once read, it is kept: using it again doesn't read the file.
    std::fs::rename(&file, &moved).unwrap();
    assert_eq!(crate::pattern_cmds::resolve(&t, "Big").map(|p| p.width), Some(300));
    std::fs::rename(&moved, &file).unwrap();
    // A Pattern Fill layer gets the full pattern into the document.
    t.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
    t.execute("layer.newFillLayer.pattern", json!({"pattern": "Big"})).unwrap();
    let doc_pat = &t.active().unwrap().doc.patterns[0];
    assert_eq!((doc_pat.width, doc_pat.height), (300, 200));
    // Exporting the library writes full pixels too.
    let out = dir.0.join("export.pat");
    t.execute("pattern.export", json!({"path": out.to_string_lossy()})).unwrap();
    let back = photocraft_io::pattern_map::read_pat(&std::fs::read(&out).unwrap()).unwrap();
    assert!(back.iter().any(|p| p.name == "Big" && p.width == 300));
    std::fs::remove_file(&out).unwrap();

    t.execute("pattern.delete", json!({"pattern": "Big"})).unwrap();
    assert!(!dir.files().iter().any(|f| f.starts_with("pattern-")), "{:?}", dir.files());
}

/// A corrupt pattern file is skipped with a warning and left on disk; the others load, and later
/// saves never delete or overwrite it. A corrupt index is never overwritten.
#[test]
fn corrupt_pattern_files_are_skipped_and_kept() {
    let dir = TempDir::new("patterns-corrupt");
    let (mut s, _) = session(&dir);
    define_pattern(&mut s, "Grit", "#202020", 8);
    define_pattern(&mut s, "Paper", "#f0e0c0", 12);
    let grit = s.patterns.items.iter().find(|p| p.name == "Grit").unwrap().id.clone();
    let file = dir.0.join(patterns::file_name_for_test(&grit));
    std::fs::write(&file, b"not a pattern").unwrap();

    let (mut t, w) = session(&dir);
    assert!(w.iter().any(|w| w.contains("Grit")), "{w:?}");
    assert_eq!(user_patterns(&t), [("Paper".to_string(), 12)]);
    define_pattern(&mut t, "Ink", "#000000", 4);
    assert_eq!(std::fs::read(&file).unwrap(), b"not a pattern", "the unreadable file is left alone");
    let index = std::fs::read_to_string(dir.0.join(PATTERNS_FILE)).unwrap();
    assert!(index.contains("Grit") && index.contains("Ink"), "{index}");

    std::fs::write(dir.0.join(PATTERNS_FILE), b"{").unwrap();
    let (mut u, w) = session(&dir);
    assert!(w.iter().any(|w| w.contains(PATTERNS_FILE)), "{w:?}");
    assert!(user_patterns(&u).is_empty());
    define_pattern(&mut u, "Late", "#808080", 4);
    assert_eq!(std::fs::read(dir.0.join(PATTERNS_FILE)).unwrap(), b"{", "an unreadable index is never overwritten");
}

/// Imported and defined patterns survive a restart: one file each, written once, plus the index;
/// a rename rewrites only the index, a delete removes the file.
#[test]
fn patterns_survive_a_restart() {
    let dir = TempDir::new("patterns");
    let (mut s, w) = session(&dir);
    assert!(w.is_empty(), "{w:?}");
    define_pattern(&mut s, "Grit", "#202020", 8);
    define_pattern(&mut s, "Paper", "#f0e0c0", 12);
    let pattern_files = |d: &TempDir| d.files().into_iter().filter(|f| f.starts_with("pattern-")).collect::<Vec<_>>();
    assert_eq!(pattern_files(&dir).len(), 2);
    assert!(dir.files().contains(&PATTERNS_FILE.to_string()));
    assert!(!dir.files().iter().any(|f| f.contains("Checkerboard")), "built-ins are never written");

    let (mut t, w) = session(&dir);
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(user_patterns(&t), [("Grit".to_string(), 8), ("Paper".to_string(), 12)]);
    // The pixels come back too.
    let paper = t.patterns.items.iter().find(|p| p.name == "Paper").unwrap();
    let px = paper.surface.pixel(3, 3);
    assert!((px[0] - 240.0 / 255.0).abs() < 0.01, "{px:?}");
    // So does the mode it was defined from: the `.pat` file names its pixels, and the index
    // (#13071) names the source, so a tool that cares about one still sees it after a restart.
    assert_eq!(paper.source_mode, Some(photocraft_color::ColorMode::Rgb), "defined from an RGB document");

    let before = std::fs::metadata(dir.0.join(&pattern_files(&dir)[0])).unwrap().modified().unwrap();
    t.execute("pattern.rename", json!({"pattern": "Grit", "name": "Toner"})).unwrap();
    assert_eq!(std::fs::metadata(dir.0.join(&pattern_files(&dir)[0])).unwrap().modified().unwrap(), before, "a rename rewrites only the index");
    t.execute("pattern.delete", json!({"pattern": "Paper"})).unwrap();
    assert_eq!(pattern_files(&dir).len(), 1, "the deleted pattern's file is gone");

    let (u, _) = session(&dir);
    assert_eq!(user_patterns(&u), [("Toner".to_string(), 8)]);

    // An index written before the source member: the pattern still loads, whole but with no
    // source recorded, so nothing written by the older build is lost or refused differently.
    let index = dir.0.join(PATTERNS_FILE);
    let mut manifest: serde_json::Value = serde_json::from_slice(&std::fs::read(&index).unwrap()).unwrap();
    for entry in manifest["patterns"].as_array_mut().unwrap() {
        assert!(entry.as_object_mut().unwrap().remove("source_mode").is_some(), "the writer named the member");
    }
    std::fs::write(&index, serde_json::to_vec_pretty(&manifest).unwrap()).unwrap();
    let (older, w) = session(&dir);
    assert!(w.iter().all(|w| !w.contains("Toner")), "{w:?}");
    let toner = older.patterns.items.iter().find(|p| p.name == "Toner").cloned().unwrap();
    assert_eq!(toner.source_mode, None, "an older index records no source");
    assert_eq!((toner.width, toner.height), (8, 6), "its pixels and size still load");
}

/// The colour table of the Indexed document a pattern was defined from (#16726) survives a
/// restart, and an index written before that member loads the pattern with no table.
#[test]
fn an_indexed_patterns_colour_table_survives_a_restart() {
    let dir = TempDir::new("pattern-table");
    let (mut s, w) = session(&dir);
    assert!(w.is_empty(), "{w:?}");
    define_pattern(&mut s, "Ink", "#c02040", 8);
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();
    s.execute("edit.definePattern", json!({"name": "Indexed ink", "rect": [0, 0, 4, 4]})).unwrap();
    let table = s.active().unwrap().doc.color_table.clone();
    assert!(table.is_some());

    let (t, _) = session(&dir);
    let ink = t.patterns.items.iter().find(|p| p.name == "Indexed ink").unwrap();
    assert_eq!(ink.source_mode, Some(photocraft_color::ColorMode::Indexed));
    assert_eq!(ink.source_table, table, "the table comes back with the pattern");
    let rgb = t.patterns.items.iter().find(|p| p.name == "Ink").unwrap();
    assert_eq!(rgb.source_table, None, "an RGB source has no table");

    let index = dir.0.join(PATTERNS_FILE);
    let mut manifest: serde_json::Value = serde_json::from_slice(&std::fs::read(&index).unwrap()).unwrap();
    let mut removed = 0;
    for entry in manifest["patterns"].as_array_mut().unwrap() {
        removed += usize::from(entry.as_object_mut().unwrap().remove("source_table").is_some());
    }
    assert_eq!(removed, 1, "the writer names the member only where there is a table");
    std::fs::write(&index, serde_json::to_vec_pretty(&manifest).unwrap()).unwrap();
    let (older, w) = session(&dir);
    assert!(w.is_empty(), "{w:?}");
    let ink = older.patterns.items.iter().find(|p| p.name == "Indexed ink").unwrap();
    assert_eq!((ink.source_mode, ink.source_table.clone()), (Some(photocraft_color::ColorMode::Indexed), None), "an older index records no table");
}

/// A small pattern defined from an Indexed document with a full 256-colour table unique to `n`.
fn indexed_pattern(name: String, n: u32) -> photocraft_doc::Pattern {
    let fmt = photocraft_color::PixelFormat::new(photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8, true);
    let mut surface = photocraft_raster::Surface::new(fmt);
    surface.write_region(photocraft_geom::Rect::new(0, 0, 2, 2), &[(n % 251) as f32 / 250.0; 16]);
    let mut p = photocraft_doc::Pattern::new(name, surface, 2, 2);
    p.source_mode = Some(photocraft_color::ColorMode::Indexed);
    let colors = (0..256u32).map(|i| [(i ^ n) as u8, (n >> 8) as u8, (i + n) as u8]).collect();
    p.source_table = Some(photocraft_doc::ColorTable { colors, transparent: Some((n % 256) as u8) });
    p
}

/// #18716 review: a full library ([`patterns::MAX_PATTERNS`] Indexed patterns with 256-colour
/// tables and 64-character names) fits the index byte limit.
#[test]
fn a_full_library_of_indexed_patterns_fits_the_index_limit() {
    // Every entry takes the same room (the names, ids and tables have fixed lengths), so two
    // sizes give the size of any number of them.
    let size = |count: u32| {
        let entries: Vec<patterns::Entry> = (0..count)
            .map(|n| {
                // Seed 255 has the longest transparent index, three digits.
                let p = indexed_pattern(format!("{n:0>64}"), n * 256 + 255);
                patterns::Entry {
                    file: format!("pattern-{}.pat", p.id),
                    id: p.id,
                    name: p.name,
                    width: 30_000,
                    height: 30_000,
                    source_mode: p.source_mode,
                    source_table: p.source_table,
                }
            })
            .collect();
        serde_json::to_vec_pretty(&json!({"version": 1, "patterns": entries})).unwrap().len() as u64
    };
    let (one, entry) = (size(1), size(2) - size(1));
    assert_eq!(size(4), one + 3 * entry, "every entry takes the same room");
    let bytes = one + (patterns::MAX_PATTERNS as u64 - 1) * entry;
    assert!(bytes <= patterns::MAX_PATTERN_INDEX_BYTES, "{bytes} bytes");
}

/// Several Indexed patterns, each with its own 256-colour table, go through the real writer and
/// loader: all come back, in library order, each with its own id, source mode and table.
#[test]
fn several_indexed_patterns_keep_their_own_tables_and_order_through_sync_and_load() {
    let mem = MemBackend::default();
    // Only the stored patterns: the default library's built-ins are never written.
    let mut library =
        crate::pattern_cmds::PatternLibrary { items: (0..16).map(|n| indexed_pattern(format!("Indexed {n}"), n)).collect(), ..Default::default() };
    let mut files = patterns::PatternFiles::default();
    let mut warnings = Vec::new();
    patterns::sync(&mem, &mut files, &mut library, &mut warnings);
    assert!(warnings.is_empty(), "{warnings:?}");

    let (loaded, _) = patterns::load(&mem, &mut warnings);
    assert!(warnings.is_empty(), "{warnings:?}");
    let key = |p: &photocraft_doc::Pattern| (p.id.clone(), p.source_mode, p.source_table.clone());
    let got: Vec<_> = loaded.iter().map(|l| key(&l.pattern)).collect();
    let want: Vec<_> = library.items.iter().map(key).collect();
    assert_eq!(got.len(), 16);
    assert_eq!(got, want);
}

/// #18716 review: when the index would be over its byte limit, nothing is written: no pattern
/// file is left on disk that the index doesn't name.
#[test]
fn an_index_over_the_byte_limit_writes_no_pattern_files() {
    let mem = MemBackend::default();
    let mut library = crate::pattern_cmds::PatternLibrary::default();
    // `.pat` names stop at 65,535 UTF-16 units, so it takes several long names.
    let n = patterns::MAX_PATTERN_INDEX_BYTES as u32 / 60_000 + 1;
    library.items.extend((0..n).map(|i| indexed_pattern(format!("{i}{}", "x".repeat(60_000)), i)));
    let mut files = patterns::PatternFiles::default();
    let mut warnings = Vec::new();
    patterns::sync(&mem, &mut files, &mut library, &mut warnings);
    assert_eq!(warnings, ["patterns: index byte limit exceeded"]);
    assert!(mem.files.lock().unwrap().is_empty(), "no asset written without its index entry");
}

/// A stored source table that isn't whole six-digit hex colours (at most 256) is an error, not
/// a panic or a wrong table.
#[test]
fn a_malformed_stored_colour_table_is_refused() {
    let entry = |colors: &str| json!({"id": "a", "name": "a", "file": "pattern-a.pat", "source_table": {"colors": colors}});
    let ok: patterns::Entry = serde_json::from_value(entry("C02040ffffff")).unwrap();
    assert_eq!(ok.source_table.unwrap().colors, [[0xc0, 0x20, 0x40], [0xff, 0xff, 0xff]]);
    for bad in ["c0204", "zz2040", "+12040", "c0204é", "ééé", &"000000".repeat(257)] {
        assert!(serde_json::from_value::<patterns::Entry>(entry(bad)).is_err(), "{bad}");
    }
}

fn define_pattern(s: &mut Session, name: &str, color: &str, width: u32) {
    s.execute("file.new", json!({"width": width, "height": 6})).unwrap();
    crate::tests::fill_active(s, None, color);
    s.execute("edit.definePattern", json!({"name": name})).unwrap();
}

fn user_patterns(s: &Session) -> Vec<(String, u32)> {
    let builtins: Vec<String> = crate::pattern_cmds::builtin().into_iter().map(|p| p.id).collect();
    s.patterns.items.iter().filter(|p| !builtins.contains(&p.id)).map(|p| (p.name.clone(), p.width)).collect()
}

#[test]
fn a_patterns_file_that_failed_to_load_is_not_overwritten() {
    let mem = MemBackend::default();
    let unreadable = b"not a pattern file".to_vec();
    mem.files.lock().unwrap().insert(PATTERNS_FILE.into(), unreadable.clone());
    let mut s = crate::session();
    let w = s.attach_preset_store(open(Box::new(mem.clone())));
    assert!(w.iter().any(|w| w.contains(PATTERNS_FILE)), "{w:?}");
    s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    s.execute("edit.definePattern", json!({"name": "New"})).unwrap();
    s.sync_preset_store();
    assert_eq!(mem.files.lock().unwrap().get(PATTERNS_FILE), Some(&unreadable), "a patterns file the store could not read was overwritten");
    assert!(!s.preset_store_mut().unwrap().take_warnings().is_empty());
}

/// A `.pat` of one 4×4 pattern with id `id`, filled with `rgba`.
fn pat_bytes(id: &str, rgba: [f32; 4]) -> String {
    use photocraft_geom::Rect;
    use photocraft_raster::Surface;
    let mut surface = Surface::new(photocraft_color::PixelFormat::RGBA8);
    surface.fill_rect(Rect::new(0, 0, 4, 4), &rgba);
    let mut p = photocraft_doc::Pattern::new("Same", surface, 4, 4);
    p.id = id.into();
    photocraft_paint::tile::b64_encode(&photocraft_io::pattern_map::write_pat(&[p]).unwrap())
}

/// #9318 review: re-importing a pattern under the same id, name and size but with other pixels
/// (an edited `.pat`) is written, so a restart doesn't bring the old pixels back.
#[test]
fn a_same_id_pattern_replacement_survives_a_restart() {
    let mem = MemBackend::default();
    let mut s = crate::session();
    s.attach_preset_store(open(Box::new(mem.clone())));
    let id = "6f1c2c1e-0000-4000-8000-000000009318";
    s.execute("pattern.import", json!({"data": pat_bytes(id, [1.0, 0.0, 0.0, 1.0])})).unwrap();
    s.sync_preset_store();
    s.execute("pattern.import", json!({"data": pat_bytes(id, [0.0, 0.0, 1.0, 1.0])})).unwrap();
    s.sync_preset_store();
    let mut t = crate::session();
    t.attach_preset_store(open(Box::new(mem.clone())));
    let back = t.patterns.items.iter().find(|p| p.id == id).expect("the pattern is back");
    let want = s.patterns.items.iter().find(|p| p.id == id).unwrap();
    assert_eq!(back.surface, want.surface, "with the replacement's pixels, not the first import's");
}

/// A [`MemBackend`] whose removals fail while `fail` is set.
#[derive(Clone, Default)]
struct FlakyRemove {
    mem: MemBackend,
    fail: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl PresetBackend for FlakyRemove {
    fn list(&self) -> Result<Vec<(String, u64)>, String> {
        self.mem.list()
    }
    fn read(&self, name: &str, max: u64) -> Result<Vec<u8>, String> {
        self.mem.read(name, max)
    }
    fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.mem.write(name, bytes)
    }
    fn remove(&self, name: &str) -> Result<(), String> {
        if self.fail.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(format!("{name}: busy"));
        }
        self.mem.remove(name)
    }
}

/// #9318 review: deleting the last user pattern while `patterns.pat` can't be removed is
/// warned and retried, so the deleted pattern doesn't come back after a restart.
#[test]
fn a_failed_patterns_removal_is_retried() {
    let backend = FlakyRemove::default();
    let mut s = crate::session();
    s.attach_preset_store(open(Box::new(backend.clone())));
    s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    let id = s.execute("edit.definePattern", json!({"name": "Gone"})).unwrap()["pattern"].as_str().unwrap().to_string();
    s.sync_preset_store();
    assert!(backend.mem.files.lock().unwrap().contains_key(PATTERNS_FILE));
    backend.fail.store(true, std::sync::atomic::Ordering::SeqCst);
    s.execute("pattern.delete", json!({"pattern": id})).unwrap();
    s.sync_preset_store();
    assert!(!s.preset_store_mut().unwrap().take_warnings().is_empty(), "the failure is warned");
    backend.fail.store(false, std::sync::atomic::Ordering::SeqCst);
    s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    s.sync_preset_store();
    assert!(!backend.mem.files.lock().unwrap().keys().any(|f| f.starts_with("pattern-")), "owned asset removal is retried");
    assert!(
        serde_json::from_slice::<serde_json::Value>(backend.mem.files.lock().unwrap().get(PATTERNS_FILE).unwrap()).unwrap()["patterns"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

/// #9318 review: an imported `.pat` that replaces a built-in pattern's pixels (same id) is saved
/// and replaces the built-in after a restart, once; untouched built-ins are still never written.
#[test]
fn an_imported_builtin_replacement_survives_a_restart() {
    let mem = MemBackend::default();
    let mut s = crate::session();
    s.attach_preset_store(open(Box::new(mem.clone())));
    let builtin = s.patterns.items[0].id.clone();
    s.execute("pattern.import", json!({"data": pat_bytes(&builtin, [0.9, 0.1, 0.4, 1.0])})).unwrap();
    s.sync_preset_store();
    let index: serde_json::Value = serde_json::from_slice(mem.files.lock().unwrap().get(PATTERNS_FILE).expect("written")).unwrap();
    let saved: Vec<photocraft_doc::Pattern> = index["patterns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| photocraft_io::pattern_map::read_pat(mem.files.lock().unwrap().get(e["file"].as_str().unwrap()).unwrap()).unwrap().remove(0))
        .collect();
    assert_eq!(saved.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), [builtin.as_str()], "only the replaced built-in");
    let mut t = crate::session();
    t.attach_preset_store(open(Box::new(mem.clone())));
    let back: Vec<_> = t.patterns.items.iter().filter(|p| p.id == builtin).collect();
    assert_eq!(back.len(), 1, "once");
    let want = s.patterns.items.iter().find(|p| p.id == builtin).unwrap();
    assert_eq!(back[0].surface, want.surface, "with the imported pixels");
}

/// #9318 review: a pattern imported before the store finished loading, with the id, name and
/// size of a saved one but other pixels, wins the merge and is written, so a restart keeps it.
#[test]
fn an_early_same_id_import_wins_and_is_saved() {
    let mem = MemBackend::default();
    let id = "6f1c2c1e-0000-4000-8000-00000000e4a1";
    let mut s = crate::session();
    s.attach_preset_store(open(Box::new(mem.clone())));
    s.execute("pattern.import", json!({"data": pat_bytes(id, [1.0, 0.0, 0.0, 1.0])})).unwrap();
    s.sync_preset_store();
    // Next start: the same pattern with other pixels arrives before the store is attached.
    let mut t = crate::session();
    t.execute("pattern.import", json!({"data": pat_bytes(id, [0.0, 1.0, 0.0, 1.0])})).unwrap();
    let early = t.patterns.items.iter().find(|p| p.id == id).unwrap().surface.clone();
    t.attach_preset_store(open(Box::new(mem.clone())));
    t.sync_preset_store();
    let mut u = crate::session();
    u.attach_preset_store(open(Box::new(mem.clone())));
    assert_eq!(u.patterns.items.iter().find(|p| p.id == id).unwrap().surface, early, "the early import's pixels were saved");
}
#[derive(Clone)]
struct MigrationFail {
    mem: MemBackend,
    fail_name: String,
}
impl PresetBackend for MigrationFail {
    fn list(&self) -> Result<Vec<(String, u64)>, String> {
        self.mem.list()
    }
    fn read(&self, n: &str, m: u64) -> Result<Vec<u8>, String> {
        self.mem.read(n, m)
    }
    fn write(&self, n: &str, b: &[u8]) -> Result<(), String> {
        if n == self.fail_name { Err("injected migration write failure".into()) } else { self.mem.write(n, b) }
    }
    fn remove(&self, n: &str) -> Result<(), String> {
        self.mem.remove(n)
    }
}
fn legacy_store() -> (MemBackend, Vec<u8>, String) {
    let mem = MemBackend::default();
    let id = "6f1c2c1e-0000-4000-8000-000000005176".to_string();
    let bytes = photocraft_paint::tile::b64_decode(&pat_bytes(&id, [0.2, 0.6, 0.8, 1.0])).unwrap();
    mem.write(LEGACY_PATTERNS_FILE, &bytes).unwrap();
    (mem, bytes, id)
}
#[test]
fn legacy_migration_commits_last_and_never_resurrects_renames_or_deletions() {
    let (mem, old, id) = legacy_store();
    let mut s = crate::session();
    assert!(s.attach_preset_store(open(Box::new(mem.clone()))).is_empty());
    assert!(mem.read(PATTERNS_FILE, 1 << 20).is_ok());
    assert_eq!(mem.read(LEGACY_PATTERNS_FILE, MAX_PATTERNS_BYTES).unwrap(), old);
    s.execute("pattern.rename", json!({"pattern":id,"name":"Migrated"})).unwrap();
    s.sync_preset_store();
    let mut t = crate::session();
    t.attach_preset_store(open(Box::new(mem.clone())));
    assert_eq!(t.patterns.items.iter().find(|p| p.id == id).unwrap().name, "Migrated");
    t.execute("pattern.delete", json!({"pattern":id})).unwrap();
    t.sync_preset_store();
    for _ in 0..2 {
        let mut u = crate::session();
        u.attach_preset_store(open(Box::new(mem.clone())));
        assert!(!u.patterns.items.iter().any(|p| p.id == id));
    }
    assert_eq!(mem.read(LEGACY_PATTERNS_FILE, MAX_PATTERNS_BYTES).unwrap(), old);
}
#[test]
fn interrupted_migration_preserves_legacy_and_reuses_only_identical_orphans() {
    for fail_index in [false, true] {
        let (mem, old, id) = legacy_store();
        let file = patterns::file_name_for_test(&id);
        let fail_name = if fail_index { PATTERNS_FILE.to_string() } else { file.clone() };
        let opened = open(Box::new(MigrationFail { mem: mem.clone(), fail_name }));
        assert!(!opened.warnings.is_empty());
        assert!(opened.patterns.iter().any(|p| p.pattern.id == id), "legacy remains usable");
        assert!(mem.read(PATTERNS_FILE, 1 << 20).is_err(), "no commit marker on failure");
        assert_eq!(mem.read(LEGACY_PATTERNS_FILE, MAX_PATTERNS_BYTES).unwrap(), old);
        let retry = open(Box::new(mem.clone()));
        assert!(retry.warnings.is_empty(), "{:?}", retry.warnings);
        assert!(retry.patterns.iter().any(|p| p.pattern.id == id));
    }
    let (mem, old, id) = legacy_store();
    let file = patterns::file_name_for_test(&id);
    mem.write(&file, b"unknown content").unwrap();
    let opened = open(Box::new(mem.clone()));
    assert!(!opened.warnings.is_empty());
    assert_eq!(mem.read(&file, 100).unwrap(), b"unknown content");
    assert!(mem.read(PATTERNS_FILE, 1 << 20).is_err());
    assert_eq!(mem.read(LEGACY_PATTERNS_FILE, MAX_PATTERNS_BYTES).unwrap(), old);
}
#[test]
fn malformed_authoritative_index_never_falls_back_to_stale_legacy() {
    let (mem, _, id) = legacy_store();
    drop(open(Box::new(mem.clone())));
    for bytes in [b"{".as_slice(), b"{\"version\":1,\"patterns\":[{\"id\":\"x\",\"name\":\"bad\",\"file\":\"../secret\"}]}".as_slice()] {
        mem.write(PATTERNS_FILE, bytes).unwrap();
        let opened = open(Box::new(mem.clone()));
        assert!(!opened.warnings.is_empty());
        assert!(opened.patterns.is_empty());
        assert_eq!(mem.read(PATTERNS_FILE, 1 << 20).unwrap(), bytes);
        assert!(!opened.patterns.iter().any(|p| p.pattern.id == id));
    }
    let mem = MemBackend::default();
    mem.write(LEGACY_PATTERNS_FILE, b"broken PAT").unwrap();
    let opened = open(Box::new(mem.clone()));
    assert!(!opened.warnings.is_empty());
    assert!(mem.read(PATTERNS_FILE, 1 << 20).is_err());
    assert_eq!(mem.read(LEGACY_PATTERNS_FILE, 20).unwrap(), b"broken PAT");
}
#[test]
fn migration_preserves_duplicate_names_but_refuses_duplicate_ids() {
    let (mem, _, id) = legacy_store();
    let bytes = mem.read(LEGACY_PATTERNS_FILE, MAX_PATTERNS_BYTES).unwrap();
    let mut pats = photocraft_io::pattern_map::read_pat(&bytes).unwrap();
    let mut other = pats[0].clone();
    other.id = "6f1c2c1e-0000-4000-8000-000000005177".into();
    pats.push(other);
    mem.write(LEGACY_PATTERNS_FILE, &photocraft_io::pattern_map::write_pat(&pats).unwrap()).unwrap();
    let opened = open(Box::new(mem.clone()));
    assert!(opened.warnings.is_empty());
    assert_eq!(opened.patterns.len(), 2);
    let mem = MemBackend::default();
    pats[1].id = id;
    let old = photocraft_io::pattern_map::write_pat(&pats).unwrap();
    mem.write(LEGACY_PATTERNS_FILE, &old).unwrap();
    let opened = open(Box::new(mem.clone()));
    assert!(!opened.warnings.is_empty());
    assert!(mem.read(PATTERNS_FILE, 1 << 20).is_err());
    assert_eq!(mem.read(LEGACY_PATTERNS_FILE, MAX_PATTERNS_BYTES).unwrap(), old);
}

#[test]
fn a_group_that_cannot_be_saved_keeps_the_old_group_file_and_tips() {
    let dir = TempDir::new("keep-old");
    let (mut s, _) = session(&dir);
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("Keep", "Old", tip8(8, 8, 1)));
    s.brush_presets_changed();
    s.sync_preset_store();
    let before = dir.files();
    assert!(before.iter().any(|f| f.starts_with("tips/")), "{before:?}");
    for p in std::sync::Arc::make_mut(&mut *s.tools.presets).iter_mut().filter(|p| p.name == "Keep") {
        p.group = "g".repeat(MAX_GROUP_NAME_BYTES + 1);
    }
    s.brush_presets_changed();
    s.sync_preset_store();
    let after = dir.files();
    assert!(before.iter().all(|f| after.contains(f)), "{before:?} -> {after:?}");
    // The names the commands accept (255 characters, multi-byte) are saved.
    let name = "\u{754c}".repeat(255);
    for p in std::sync::Arc::make_mut(&mut *s.tools.presets).iter_mut().filter(|p| p.name == "Keep") {
        p.group = name.clone();
    }
    s.brush_presets_changed();
    s.sync_preset_store();
    let (t, w) = session(&dir);
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(photocraft_paint::presets::find(&t.tools.presets, "Keep").map(|p| p.group.clone()), Some(name));
}

#[test]
fn a_failed_group_write_changes_nothing_else_until_the_next_sync() {
    let dir = TempDir::new("fail-fast");
    let (mut s, _) = session(&dir);
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("Keep", "Old", tip8(8, 8, 1)));
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("Stay", "Old", tip8(8, 8, 3)));
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("Drop", "Gone", tip8(8, 8, 2)));
    s.brush_presets_changed();
    s.sync_preset_store();
    // "Keep" moves to a group that cannot be written, "Drop" is deleted. The group that gains
    // "Keep" fails; the source group is not rewritten without it, the deletion of "Drop" is saved.
    std::sync::Arc::make_mut(&mut *s.tools.presets).retain(|p| p.name != "Drop");
    for p in std::sync::Arc::make_mut(&mut *s.tools.presets).iter_mut().filter(|p| p.name == "Keep") {
        p.group = "g".repeat(MAX_GROUP_NAME_BYTES + 1);
    }
    s.brush_presets_changed();
    s.sync_preset_store();
    assert_ne!(s.preset_store().unwrap().synced_rev, Some(s.tools.presets_rev), "the failed write leaves the revision pending");
    let (t, _) = session(&dir);
    for name in ["Keep", "Stay"] {
        assert!(photocraft_paint::presets::find(&t.tools.presets, name).is_some(), "{name}: the old files are still there");
    }
    assert!(photocraft_paint::presets::find(&t.tools.presets, "Drop").is_none(), "the deletion doesn't wait for the failing group");
    // Once the move can be written, the next sync finishes everything.
    for p in std::sync::Arc::make_mut(&mut *s.tools.presets).iter_mut().filter(|p| p.name == "Keep") {
        p.group = "New".into();
    }
    s.brush_presets_changed();
    s.sync_preset_store();
    let (t, w) = session(&dir);
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(photocraft_paint::presets::find(&t.tools.presets, "Keep").map(|p| p.group.clone()), Some("New".into()));
    assert!(photocraft_paint::presets::find(&t.tools.presets, "Stay").is_some());
    assert!(photocraft_paint::presets::find(&t.tools.presets, "Drop").is_none());
}

/// A [`MemBackend`] that refuses group files while `fail` is set and counts the tip files it
/// writes and removes.
#[derive(Clone, Default)]
struct FlakyGroups {
    mem: MemBackend,
    fail: std::sync::Arc<std::sync::atomic::AtomicBool>,
    tip_writes: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    tip_removes: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl PresetBackend for FlakyGroups {
    fn list(&self) -> Result<Vec<(String, u64)>, String> {
        self.mem.list()
    }
    fn read(&self, name: &str, max: u64) -> Result<Vec<u8>, String> {
        self.mem.read(name, max)
    }
    fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        if name.ends_with(GROUP_EXT) && self.fail.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(format!("{name}: disk error"));
        }
        if name.starts_with("tips/") {
            self.tip_writes.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        self.mem.write(name, bytes)
    }
    fn remove(&self, name: &str) -> Result<(), String> {
        if name.starts_with("tips/") {
            self.tip_removes.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        self.mem.remove(name)
    }
    fn remove_tips_if_groups_unchanged(
        &self,
        expected_groups: &HashMap<String, RecordHash>,
        tip_files: &[String],
    ) -> Result<Option<Vec<Result<(), String>>>, String> {
        let res = self.mem.remove_tips_if_groups_unchanged(expected_groups, tip_files)?;
        if let Some(outcomes) = &res {
            for (name, outcome) in tip_files.iter().zip(outcomes) {
                if outcome.is_ok() && name.starts_with("tips/") {
                    self.tip_removes.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
            }
        }
        Ok(res)
    }
}

/// A group write that can never succeed (a group name over the limit) is not tried again after
/// every command; one a disk error caused is, and the next preset change tries the first again.
#[test]
fn a_group_write_that_cannot_succeed_is_not_retried_until_the_presets_change() {
    use std::sync::atomic::Ordering::SeqCst;
    let backend = FlakyGroups::default();
    let mut s = crate::session();
    s.attach_preset_store(open(Box::new(backend.clone())));
    backend.fail.store(true, SeqCst);
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("Disk", "Fine", tip8(8, 8, 1)));
    s.brush_presets_changed();
    s.sync_preset_store();
    assert!(s.preset_store().unwrap().retry_wanted, "a disk error may clear up");
    assert_eq!(s.preset_store().unwrap().stuck_rev, None, "so the next command tries again");
    backend.fail.store(false, SeqCst);
    s.sync_preset_store();
    assert_eq!(s.preset_store().unwrap().synced_rev, Some(s.tools.presets_rev));

    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("Long", &"g".repeat(MAX_GROUP_NAME_BYTES + 1), tip8(8, 8, 2)));
    s.brush_presets_changed();
    s.sync_preset_store();
    assert_eq!(s.preset_store().unwrap().stuck_rev, Some(s.tools.presets_rev), "the same presets fail the same way");
    // Later commands skip the sync: a group file the store would now accept stays unwritten.
    for p in std::sync::Arc::make_mut(&mut *s.tools.presets).iter_mut().filter(|p| p.name == "Long") {
        p.group = "Short".into();
    }
    s.sync_preset_store();
    assert!(!s.preset_store().unwrap().groups.contains_key(&group_file_name("Short")), "no sync ran");
    // A preset change syncs again.
    s.brush_presets_changed();
    s.sync_preset_store();
    assert_eq!(s.preset_store().unwrap().synced_rev, Some(s.tools.presets_rev));
    assert!(s.preset_store().unwrap().groups.contains_key(&group_file_name("Short")));
}

/// A group write that keeps failing doesn't write and delete the group's new tips again after
/// every command; once it can be written, the tips are kept.
#[test]
fn a_failing_group_write_does_not_rewrite_its_tips_on_every_sync() {
    use std::sync::atomic::Ordering::SeqCst;
    let backend = FlakyGroups::default();
    let mut s = crate::session();
    s.attach_preset_store(open(Box::new(backend.clone())));
    backend.fail.store(true, SeqCst);
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("Big", "Imported", tip8(8, 8, 1)));
    s.brush_presets_changed();
    s.sync_preset_store();
    let (writes, removes) = (backend.tip_writes.load(SeqCst), backend.tip_removes.load(SeqCst));
    assert!(writes > 0, "the tips were written before the group failed");
    for _ in 0..5 {
        s.sync_preset_store();
    }
    assert_eq!(backend.tip_writes.load(SeqCst), writes, "no tip is encoded and written again");
    assert_eq!(backend.tip_removes.load(SeqCst), removes, "no tip is deleted and written again");
    backend.fail.store(false, SeqCst);
    s.sync_preset_store();
    assert_eq!(backend.tip_writes.load(SeqCst), writes, "the retry reuses the tips on disk");
    let mut t = crate::session();
    let w = t.attach_preset_store(open(Box::new(backend.clone())));
    assert!(w.is_empty(), "{w:?}");
    assert!(photocraft_paint::presets::find(&t.tools.presets, "Big").is_some());
}

/// The same when the group file is refused because the store is full: the tips fit, the group
/// file does not, and the retry needs the same tips.
#[test]
fn a_group_write_refused_for_a_full_store_does_not_rewrite_its_tips_on_every_sync() {
    use std::sync::atomic::Ordering::SeqCst;
    // How many bytes the new group's tips take.
    let mut r = crate::session();
    r.attach_preset_store(open(Box::new(FlakyGroups::default())));
    std::sync::Arc::make_mut(&mut *r.tools.presets).push(sampled("Fresh", "New", tip8(8, 8, 3)));
    r.brush_presets_changed();
    r.sync_preset_store();
    let new_tips: u64 = r.preset_store().unwrap().tips.values().sum();

    let backend = FlakyGroups::default();
    let mut s = crate::session();
    s.attach_preset_store(open(Box::new(backend.clone())));
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("Stay", "Old", tip8(8, 8, 2)));
    s.brush_presets_changed();
    s.sync_preset_store();
    let old = group_file_name("Old");
    let real_bytes = s.preset_store().unwrap().groups[&old].bytes;
    let old_tips: u64 = s.preset_store().unwrap().tips.values().sum();
    s.preset_store_mut().unwrap().groups.get_mut(&old).unwrap().bytes = MAX_STORE_BYTES - old_tips - new_tips;
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("Fresh", "New", tip8(8, 8, 3)));
    s.brush_presets_changed();
    s.sync_preset_store();
    assert!(!s.preset_store().unwrap().groups.contains_key(&group_file_name("New")), "the group file was refused");
    let (writes, removes) = (backend.tip_writes.load(SeqCst), backend.tip_removes.load(SeqCst));
    for _ in 0..5 {
        s.sync_preset_store();
    }
    assert_eq!(backend.tip_writes.load(SeqCst), writes, "no tip is encoded and written again");
    assert_eq!(backend.tip_removes.load(SeqCst), removes, "no tip is deleted");
    s.preset_store_mut().unwrap().groups.get_mut(&old).unwrap().bytes = real_bytes;
    // The sync freed nothing, so only a preset change syncs again.
    s.brush_presets_changed();
    s.sync_preset_store();
    assert_eq!(s.preset_store().unwrap().synced_rev, Some(s.tools.presets_rev), "the retry saves the group");
    assert_eq!(backend.tip_writes.load(SeqCst), writes, "the retry reuses the tips on disk");
}

/// A symlink planted among the presets must not carry a managed write to its target: the
/// document writer follows links on purpose, the store confines itself to its directory.
#[cfg(unix)]
#[test]
fn a_symlinked_preset_entry_is_refused_not_written_through() {
    let dir = TempDir::new("symlink");
    std::fs::create_dir_all(&dir.0).unwrap();
    let outside = dir.0.join("outside.txt");
    std::fs::write(&outside, b"victim").unwrap();
    std::os::unix::fs::symlink(&outside, dir.0.join("planted.json")).unwrap();
    let be = DirBackend::new(&dir.0);
    let e = be.write("planted.json", b"{}").unwrap_err();
    assert!(e.contains("symbolic link"), "{e}");
    assert_eq!(std::fs::read(&outside).unwrap(), b"victim");
    be.write("fresh.json", b"{}").unwrap();
    assert_eq!(be.read("fresh.json", 1024).unwrap(), b"{}");
}

#[test]
fn a_failed_group_write_is_warned_once_not_at_every_retry() {
    let mem = MemBackend::default();
    let (mut s, _) = mem_session(&mem);
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("Keep", "Old", tip8(8, 8, 1)));
    s.brush_presets_changed();
    s.sync_preset_store();
    let _ = s.preset_store_mut().unwrap().take_warnings();
    for p in std::sync::Arc::make_mut(&mut *s.tools.presets).iter_mut().filter(|p| p.name == "Keep") {
        p.group = "g".repeat(MAX_GROUP_NAME_BYTES + 1);
    }
    s.brush_presets_changed();
    s.sync_preset_store();
    assert_eq!(s.preset_store_mut().unwrap().take_warnings().len(), 1);
    // The next preset change tries the write again; the same failure is not reported again.
    s.brush_presets_changed();
    s.sync_preset_store();
    assert!(s.preset_store_mut().unwrap().take_warnings().is_empty());
    // Once a sync completes, a new failure is reported again.
    for p in std::sync::Arc::make_mut(&mut *s.tools.presets).iter_mut().filter(|p| p.name == "Keep") {
        p.group = "Old".into();
    }
    s.brush_presets_changed();
    s.sync_preset_store();
    for p in std::sync::Arc::make_mut(&mut *s.tools.presets).iter_mut().filter(|p| p.name == "Keep") {
        p.group = "g".repeat(MAX_GROUP_NAME_BYTES + 1);
    }
    s.brush_presets_changed();
    s.sync_preset_store();
    assert_eq!(s.preset_store_mut().unwrap().take_warnings().len(), 1);
}

#[test]
fn an_unreadable_group_file_does_not_stop_the_other_groups_from_being_saved() {
    let dir = TempDir::new("skipped-group");
    let (mut s, _) = session(&dir);
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("Other1", "Other", tip8(8, 8, 1)));
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("Gone", "Doomed", tip8(8, 8, 2)));
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("Skip1", "Skip", tip8(8, 8, 3)));
    s.brush_presets_changed();
    s.sync_preset_store();
    DirBackend::new(&dir.0).write(&group_file_name("Skip"), b"{not json").unwrap();
    let (mut s, w) = session(&dir);
    assert_eq!(w.len(), 1, "{w:?}");
    // A new preset goes to the unreadable group; the other groups change too.
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("New", "Skip", tip8(8, 8, 4)));
    std::sync::Arc::make_mut(&mut *s.tools.presets).retain(|p| p.name != "Gone");
    for p in std::sync::Arc::make_mut(&mut *s.tools.presets).iter_mut().filter(|p| p.name == "Other1") {
        p.brush.size = 77.0;
    }
    s.brush_presets_changed();
    s.sync_preset_store();
    assert_eq!(s.preset_store().unwrap().synced_rev, Some(s.tools.presets_rev), "nothing is left pending");
    let (t, _) = session(&dir);
    assert_eq!(photocraft_paint::presets::find(&t.tools.presets, "Other1").map(|p| p.brush.size), Some(77.0));
    assert!(photocraft_paint::presets::find(&t.tools.presets, "Gone").is_none(), "the deleted group is removed");
    assert!(dir.files().contains(&group_file_name("Skip")), "the unreadable file is left alone");
}

#[test]
fn a_group_that_cannot_be_saved_does_not_stop_edits_to_the_other_groups() {
    let dir = TempDir::new("failing-group-others");
    let (mut s, _) = session(&dir);
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("Y", "YG", tip8(8, 8, 1)));
    s.brush_presets_changed();
    s.sync_preset_store();
    let presets = std::sync::Arc::make_mut(&mut *s.tools.presets);
    presets.push(sampled("Z", &"g".repeat(MAX_GROUP_NAME_BYTES + 1), tip8(8, 8, 2)));
    presets.iter_mut().find(|p| p.name == "Y").unwrap().brush.size = 77.0;
    s.brush_presets_changed();
    s.sync_preset_store();
    assert_ne!(s.preset_store().unwrap().synced_rev, Some(s.tools.presets_rev));
    let (t, _) = session(&dir);
    assert_eq!(photocraft_paint::presets::find(&t.tools.presets, "Y").map(|p| p.brush.size), Some(77.0));
}

#[test]
fn a_group_that_gains_a_preset_keeps_the_one_moved_to_a_failing_group() {
    let dir = TempDir::new("gain-and-lose");
    let (mut s, _) = session(&dir);
    std::sync::Arc::make_mut(&mut *s.tools.presets).extend([sampled("Q", "A", tip8(8, 8, 1)), sampled("P", "A", tip8(8, 8, 2))]);
    s.brush_presets_changed();
    s.sync_preset_store();
    let presets = std::sync::Arc::make_mut(&mut *s.tools.presets);
    presets.iter_mut().find(|p| p.name == "P").unwrap().group = "g".repeat(MAX_GROUP_NAME_BYTES + 1);
    presets.push(sampled("R", "A", tip8(8, 8, 3)));
    s.brush_presets_changed();
    s.sync_preset_store();
    let (t, w) = session(&dir);
    assert!(w.is_empty(), "{w:?}");
    for name in ["Q", "P", "R"] {
        assert!(photocraft_paint::presets::find(&t.tools.presets, name).is_some(), "{name}");
    }
    // Once the move can be written, the old group lets go of the preset.
    std::sync::Arc::make_mut(&mut *s.tools.presets).iter_mut().find(|p| p.name == "P").unwrap().group = "B".into();
    s.brush_presets_changed();
    s.sync_preset_store();
    assert_eq!(s.preset_store().unwrap().synced_rev, Some(s.tools.presets_rev));
    let held = &s.preset_store().unwrap().groups[&group_file_name("A")].presets;
    assert!(held.iter().all(|p| p.name != "P"));
}

#[test]
fn groups_that_swap_presets_are_both_saved_in_one_sync() {
    let dir = TempDir::new("swap-groups");
    let (mut s, _) = session(&dir);
    std::sync::Arc::make_mut(&mut *s.tools.presets).extend([sampled("P", "A", tip8(8, 8, 1)), sampled("Q", "B", tip8(8, 8, 2))]);
    s.brush_presets_changed();
    s.sync_preset_store();
    for p in std::sync::Arc::make_mut(&mut *s.tools.presets).iter_mut().filter(|p| !p.builtin) {
        p.group = if p.name == "P" { "B".into() } else { "A".into() };
    }
    s.brush_presets_changed();
    s.sync_preset_store();
    assert_eq!(s.preset_store().unwrap().synced_rev, Some(s.tools.presets_rev));
    let held = |group: &str| s.preset_store().unwrap().groups[&group_file_name(group)].presets.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
    assert_eq!((held("A"), held("B")), (vec!["Q".to_string()], vec!["P".to_string()]));
}

#[test]
fn a_preset_moved_into_an_unreadable_group_keeps_its_old_file() {
    let dir = TempDir::new("move-into-skipped");
    let (mut s, _) = session(&dir);
    std::sync::Arc::make_mut(&mut *s.tools.presets).extend([sampled("P", "A", tip8(8, 8, 1)), sampled("S", "Skip", tip8(8, 8, 2))]);
    s.brush_presets_changed();
    s.sync_preset_store();
    DirBackend::new(&dir.0).write(&group_file_name("Skip"), b"{not json").unwrap();
    let (mut s, _) = session(&dir);
    std::sync::Arc::make_mut(&mut *s.tools.presets).iter_mut().find(|p| p.name == "P").unwrap().group = "Skip".into();
    s.brush_presets_changed();
    s.sync_preset_store();
    assert_ne!(s.preset_store().unwrap().synced_rev, Some(s.tools.presets_rev), "the move is still pending");
    let (t, _) = session(&dir);
    assert_eq!(photocraft_paint::presets::find(&t.tools.presets, "P").map(|p| p.group.clone()), Some("A".into()));
}

#[test]
fn stored_actions_merge_behind_the_sessions_own() {
    let mem = MemBackend::default();
    let file = br#"{"version":1,"actions":[{"name":"Both","steps":[["select.all",{}]]},{"name":"Disk","steps":[],"set":"Kept"}],"sets":["Empty"]}"#;
    mem.files.lock().unwrap().insert(ACTIONS_FILE.into(), file.to_vec());
    let mut s = crate::session();
    s.actions_mut().list.push(crate::actions_cmds::Action::new("Both", Vec::new())).unwrap();
    s.attach_preset_store(open(Box::new(mem)));
    let list = &s.actions().list;
    assert_eq!(list.actions().iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Both", "Disk"]);
    assert!(list.actions()[0].steps.is_empty(), "the session's action wins");
    assert_eq!(list.sets(), ["Kept", "Empty"]);
}

#[test]
fn import_brushes_shortens_a_group_name_the_store_cannot_save() {
    let dir = TempDir::new("long-import-group");
    let (mut s, _) = session(&dir);
    let abr = abr_with_folders(&[("Ink", &[])]);
    let group = "g".repeat(MAX_GROUP_NAME_BYTES + 1);
    let out = s.execute("brush.presets.importAbr", json!({"data": photocraft_paint::tile::b64_encode(&abr), "group": group})).unwrap();
    let saved = out["group"].as_str().unwrap().to_string();
    assert!(!saved.is_empty() && saved.len() <= MAX_GROUP_NAME_BYTES, "{} bytes", saved.len());
    assert!(group.starts_with(&saved));
    assert!(!user(&s).is_empty() && user(&s).iter().all(|p| p.group == saved));
    s.sync_preset_store();
    assert_eq!(s.preset_store().unwrap().synced_rev, Some(s.tools.presets_rev), "the shortened group is saved");
    assert!(dir.files().contains(&group_file_name(&saved)));
}

#[test]
fn deleting_presets_frees_the_space_a_full_store_needs() {
    let dir = TempDir::new("full-store");
    let (mut s, _) = session(&dir);
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("Big", "Old", tip8(8, 8, 1)));
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("Stay", "Kept", tip8(8, 8, 2)));
    s.brush_presets_changed();
    s.sync_preset_store();
    // The whole group "Old" is deleted; a preset in a new group does not fit while it exists.
    s.preset_store_mut().unwrap().groups.get_mut(&group_file_name("Old")).unwrap().bytes = MAX_STORE_BYTES;
    std::sync::Arc::make_mut(&mut *s.tools.presets).retain(|p| p.name != "Big");
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("Fresh", "New", tip8(8, 8, 3)));
    s.brush_presets_changed();
    s.sync_preset_store();
    assert!(!dir.files().contains(&group_file_name("Old")), "the deleted group is removed although the write failed");
    s.sync_preset_store();
    assert_eq!(s.preset_store().unwrap().synced_rev, Some(s.tools.presets_rev), "the next sync saves the new group");
    let (t, w) = session(&dir);
    assert!(w.is_empty(), "{w:?}");
    for name in ["Fresh", "Stay"] {
        assert!(photocraft_paint::presets::find(&t.tools.presets, name).is_some(), "{name}");
    }
    assert!(photocraft_paint::presets::find(&t.tools.presets, "Big").is_none());
}

/// A full store that the sync could free nothing in is not synced again after every command: only
/// a preset change (a deletion, say) can make room.
#[test]
fn a_full_store_nothing_was_freed_in_is_not_retried_until_the_presets_change() {
    let mem = MemBackend::default();
    let (mut s, _) = mem_session(&mem);
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("Big", "Old", tip8(8, 8, 1)));
    s.brush_presets_changed();
    s.sync_preset_store();
    s.preset_store_mut().unwrap().groups.get_mut(&group_file_name("Old")).unwrap().bytes = MAX_STORE_BYTES;
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("Fresh", "New", tip8(8, 8, 3)));
    s.brush_presets_changed();
    s.sync_preset_store();
    let st = s.preset_store().unwrap();
    assert_ne!(st.synced_rev, Some(s.tools.presets_rev));
    assert!(!st.retry_wanted, "nothing was freed");
    assert_eq!(st.stuck_rev, Some(s.tools.presets_rev), "later commands skip the sync");
    // Deleting the big group frees the space: that is a preset change, which syncs again.
    std::sync::Arc::make_mut(&mut *s.tools.presets).retain(|p| p.name != "Big");
    s.brush_presets_changed();
    s.sync_preset_store();
    s.sync_preset_store();
    assert_eq!(s.preset_store().unwrap().synced_rev, Some(s.tools.presets_rev));
}

#[test]
fn deleting_one_preset_from_a_retained_group_frees_space() {
    let dir = TempDir::new("full-store-partial-delete");
    let (mut s, _) = session(&dir);
    for (name, seed) in [("Delete me", 1), ("Keep me", 2)] {
        std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled(name, "Existing", tip8(8, 8, seed)));
    }
    s.brush_presets_changed();
    s.sync_preset_store();
    s.preset_store_mut().unwrap().groups.get_mut(&group_file_name("Existing")).unwrap().bytes = MAX_STORE_BYTES;
    std::sync::Arc::make_mut(&mut *s.tools.presets).retain(|p| p.name != "Delete me");
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("Fresh", "New", tip8(8, 8, 3)));
    s.brush_presets_changed();

    s.sync_preset_store();
    let (reopened, _) = session(&dir);
    assert!(photocraft_paint::presets::find(&reopened.tools.presets, "Delete me").is_none());
    assert!(photocraft_paint::presets::find(&reopened.tools.presets, "Keep me").is_some());
    assert!(photocraft_paint::presets::find(&reopened.tools.presets, "Fresh").is_none(), "the failed new group remains pending");

    s.sync_preset_store();
    assert_eq!(s.preset_store().unwrap().synced_rev, Some(s.tools.presets_rev));
    let (reopened, _) = session(&dir);
    assert!(photocraft_paint::presets::find(&reopened.tools.presets, "Fresh").is_some());
    assert!(photocraft_paint::presets::find(&reopened.tools.presets, "Delete me").is_none());
}

#[test]
fn a_skipped_group_warns_once_while_an_unrelated_write_is_pending() {
    let mem = MemBackend::default();
    let (mut s, _) = mem_session(&mem);
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("Previously saved", "Unreadable", tip8(8, 8, 1)));
    s.brush_presets_changed();
    s.sync_preset_store();
    mem.write(&group_file_name("Unreadable"), b"{not json").unwrap();
    let (mut s, _) = mem_session(&mem);
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("Unsaveable here", "Unreadable", tip8(8, 8, 2)));
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("Unsaveable later", &"g".repeat(MAX_GROUP_NAME_BYTES + 1), tip8(8, 8, 3)));
    s.brush_presets_changed();
    s.sync_preset_store();
    assert_eq!(s.preset_store_mut().unwrap().take_warnings().len(), 2);
    s.brush_presets_changed();
    s.sync_preset_store();
    assert!(s.preset_store_mut().unwrap().take_warnings().is_empty());
}

#[test]
fn a_full_store_keeps_the_tip_a_pending_preset_still_uses() {
    let dir = TempDir::new("full-store-pending-tip");
    let (mut s, _) = session(&dir);
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("Big", "Old", tip8(8, 8, 1)));
    s.brush_presets_changed();
    s.sync_preset_store();
    // A copy of the stored brush goes to a new group, whose write fails (the store is full) ...
    let mut copy = s.tools.presets.iter().find(|p| p.name == "Big").unwrap().clone();
    copy.name = "Copy".into();
    copy.group = "New".into();
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(copy);
    let old = group_file_name("Old");
    let real_bytes = s.preset_store().unwrap().groups[&old].bytes;
    s.preset_store_mut().unwrap().groups.get_mut(&old).unwrap().bytes = MAX_STORE_BYTES;
    s.brush_presets_changed();
    s.sync_preset_store();
    // ... and the original is deleted before the copy is written: its tip must survive.
    std::sync::Arc::make_mut(&mut *s.tools.presets).retain(|p| p.name != "Big");
    s.brush_presets_changed();
    s.sync_preset_store();
    assert!(dir.files().contains(&old), "the group holding the tip the pending preset uses is kept");
    s.preset_store_mut().unwrap().groups.get_mut(&old).unwrap().bytes = real_bytes;
    // The sync freed nothing, so only a preset change syncs again.
    s.brush_presets_changed();
    s.sync_preset_store();
    assert_eq!(s.preset_store().unwrap().synced_rev, Some(s.tools.presets_rev), "the copy is saved");
    let (t, w) = session(&dir);
    assert!(w.is_empty(), "{w:?}");
    assert!(photocraft_paint::presets::find(&t.tools.presets, "Copy").is_some());
    assert!(photocraft_paint::presets::find(&t.tools.presets, "Big").is_none());
}

#[test]
fn tip_adapter_matches_shared_codec_and_keeps_preview_limit() {
    for t in [tip8(37, 21, 3), tip16(40, 33, 9)] {
        let shared = craft_pcraft_tip::tip::encode(t.width, t.height, &t.data);
        assert_eq!(encode_tip(&t), shared);
        assert_eq!(decode_tip(&shared).unwrap(), t);
        assert!(decode_tip_max(&shared, t.width - 1).is_err());
        assert_eq!(decode_tip_max(&shared, t.width).unwrap(), t);
    }
}

#[test]
fn two_sessions_preserve_each_others_brush_index_and_group_changes() {
    let mem = MemBackend::default();
    let (mut seed, _) = mem_session(&mem);
    std::sync::Arc::make_mut(&mut *seed.tools.presets).push(sampled("Shared 1", "Shared", tip8(8, 8, 1)));
    std::sync::Arc::make_mut(&mut *seed.tools.presets).push(sampled("Shared 2", "Shared", tip8(8, 8, 2)));
    seed.brush_presets_changed();
    seed.sync_preset_store();
    drop(seed);

    let (mut tab_a, _) = mem_session(&mem);
    let (mut tab_b, _) = mem_session(&mem);

    // Tab A deletes a built-in brush and deletes "Shared 1" from the shared group, adding "From A".
    let builtin_a = tab_a.tools.presets.iter().find(|p| p.builtin).unwrap().name.clone();
    let builtin_b = tab_b.tools.presets.iter().filter(|p| p.builtin).nth(1).unwrap().name.clone();
    std::sync::Arc::make_mut(&mut *tab_a.tools.presets).retain(|p| p.name != builtin_a && p.name != "Shared 1");
    std::sync::Arc::make_mut(&mut *tab_a.tools.presets).push(sampled("From A", "Shared", tip8(8, 8, 3)));
    tab_a.brush_presets_changed();
    tab_a.sync_preset_store();

    // Tab B (without reloading) deletes a different built-in brush and adds "From B" to the same group.
    std::sync::Arc::make_mut(&mut *tab_b.tools.presets).retain(|p| p.name != builtin_b);
    std::sync::Arc::make_mut(&mut *tab_b.tools.presets).push(sampled("From B", "Shared", tip8(8, 8, 4)));
    tab_b.brush_presets_changed();
    tab_b.sync_preset_store();

    // A second edit+sync to the same group in Tab B must NOT overwrite Tab A's merged additions
    // or resurrect Tab A's deletions from a stale live preset list.
    std::sync::Arc::make_mut(&mut *tab_b.tools.presets).push(sampled("From B 2", "Shared", tip8(8, 8, 5)));
    tab_b.brush_presets_changed();
    tab_b.sync_preset_store();

    // Reopening from the shared backend must keep BOTH tabs' deletions and additions.
    let (reopened, warnings) = mem_session(&mem);
    assert!(warnings.is_empty(), "{warnings:?}");
    for lib in [&tab_b.tools.presets, &reopened.tools.presets] {
        assert!(photocraft_paint::presets::find(lib, &builtin_a).is_none(), "Tab A's deleted built-in must not come back");
        assert!(photocraft_paint::presets::find(lib, &builtin_b).is_none(), "Tab B's deleted built-in must stay deleted");
        assert!(photocraft_paint::presets::find(lib, "Shared 1").is_none(), "Tab A's deleted group preset must not come back");
        assert!(photocraft_paint::presets::find(lib, "Shared 2").is_some());
        assert!(photocraft_paint::presets::find(lib, "From A").is_some(), "Tab A's added preset must survive Tab B's subsequent saves");
        assert!(photocraft_paint::presets::find(lib, "From B").is_some(), "Tab B's first added preset must be saved");
        assert!(photocraft_paint::presets::find(lib, "From B 2").is_some(), "Tab B's second added preset must be saved");
    }
}

#[test]
fn two_sessions_preserve_each_others_pattern_deletions_and_additions() {
    let mem = MemBackend::default();
    let (mut seed, _) = mem_session(&mem);
    define_pattern(&mut seed, "Alpha", "#101010", 8);
    define_pattern(&mut seed, "Beta", "#202020", 8);
    drop(seed);

    let (mut tab_a, _) = mem_session(&mem);
    let (mut tab_b, _) = mem_session(&mem);

    // Tab A deletes "Alpha" and defines "Gamma".
    tab_a.execute("pattern.delete", json!({"pattern": "Alpha"})).unwrap();
    define_pattern(&mut tab_a, "Gamma", "#303030", 8);

    // Tab B (stale copy still has "Alpha") defines "Delta".
    define_pattern(&mut tab_b, "Delta", "#404040", 8);

    let (reopened, warnings) = mem_session(&mem);
    assert!(warnings.is_empty(), "{warnings:?}");
    let names: Vec<String> = user_patterns(&reopened).into_iter().map(|(n, _)| n).collect();
    assert!(!names.iter().any(|n| n == "Alpha"), "Tab A's deleted pattern must not come back: {names:?}");
    assert!(names.iter().any(|n| n == "Beta"), "untouched pattern must remain: {names:?}");
    assert!(names.iter().any(|n| n == "Gamma"), "Tab A's added pattern must survive: {names:?}");
    assert!(names.iter().any(|n| n == "Delta"), "Tab B's added pattern must be saved: {names:?}");
}

#[test]
fn two_sessions_preserve_each_others_action_deletions_and_additions() {
    let mem = MemBackend::default();
    let (mut seed, _) = mem_session(&mem);
    seed.actions_mut().list.push(crate::actions_cmds::Action::new("Keep", Vec::new())).unwrap();
    seed.actions_mut().list.push(crate::actions_cmds::Action::new("RemoveMe", Vec::new())).unwrap();
    seed.sync_preset_store();
    drop(seed);

    let (mut tab_a, _) = mem_session(&mem);
    let (mut tab_b, _) = mem_session(&mem);

    // Tab A removes "RemoveMe" and adds "From A".
    let idx = tab_a.actions().list.actions().iter().position(|a| a.name == "RemoveMe").unwrap();
    tab_a.actions_mut().list.delete_action(idx).unwrap();
    tab_a.actions_mut().list.push(crate::actions_cmds::Action::new("From A", Vec::new())).unwrap();
    tab_a.sync_preset_store();

    // Tab B (stale copy) adds "From B".
    tab_b.actions_mut().list.push(crate::actions_cmds::Action::new("From B", Vec::new())).unwrap();
    tab_b.sync_preset_store();

    let (reopened, warnings) = mem_session(&mem);
    assert!(warnings.is_empty(), "{warnings:?}");
    let names: Vec<&str> = reopened.actions().list.actions().iter().map(|a| a.name.as_str()).collect();
    assert!(!names.contains(&"RemoveMe"), "Tab A's deleted action must not come back: {names:?}");
    assert!(names.contains(&"Keep"), "{names:?}");
    assert!(names.contains(&"From A"), "Tab A's added action must survive: {names:?}");
    assert!(names.contains(&"From B"), "Tab B's added action must be saved: {names:?}");
}

#[test]
fn cas_retry_recomputes_from_original_local_without_resurrecting_deleted_remote_addition() {
    struct ScriptedCasBackend {
        inner: MemBackend,
        target: String,
        attempt: std::sync::atomic::AtomicUsize,
        remote_v1: Vec<u8>,
        remote_v1_tip: (String, Vec<u8>),
        remote_v2: Vec<u8>,
    }
    impl PresetBackend for ScriptedCasBackend {
        fn list(&self) -> Result<Vec<(String, u64)>, String> {
            self.inner.list()
        }
        fn read(&self, name: &str, max: u64) -> Result<Vec<u8>, String> {
            self.inner.read(name, max)
        }
        fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
            self.inner.write(name, bytes)
        }
        fn remove(&self, name: &str) -> Result<(), String> {
            self.inner.remove(name)
        }
        fn compare_and_swap(&self, name: &str, expected: Option<RecordHash>, max_read: u64, bytes: &[u8]) -> Result<(), CasError> {
            if name == self.target {
                let n = self.attempt.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if n == 0 {
                    let _ = self.inner.write(&self.remote_v1_tip.0, &self.remote_v1_tip.1);
                    let _ = self.inner.write(name, &self.remote_v1);
                    return Err(CasError::Stale(Some(self.remote_v1.clone())));
                }
                if n == 1 {
                    let _ = self.inner.write(name, &self.remote_v2);
                    return Err(CasError::Stale(Some(self.remote_v2.clone())));
                }
            }
            self.inner.compare_and_swap(name, expected, max_read, bytes)
        }
    }

    let mem = MemBackend::default();
    let (mut seed, _) = mem_session(&mem);
    std::sync::Arc::make_mut(&mut *seed.tools.presets).push(sampled("Base", "Shared", tip8(8, 8, 1)));
    seed.brush_presets_changed();
    seed.sync_preset_store();
    let group_file = group_file_name("Shared");
    let remote_v2 = mem.read(&group_file, MAX_GROUP_BYTES).unwrap();

    // Build remote_v1 = [Base, TempRemote] (remote adds TempRemote, then deletes it in remote_v2).
    let temp_tip = tip8(8, 8, 2);
    let temp_tip_path = tip_file(&tip_hash(&temp_tip));
    let (mut remote_s, _) = mem_session(&mem);
    std::sync::Arc::make_mut(&mut *remote_s.tools.presets).push(sampled("TempRemote", "Shared", temp_tip));
    remote_s.brush_presets_changed();
    remote_s.sync_preset_store();
    let remote_v1 = mem.read(&group_file, MAX_GROUP_BYTES).unwrap();
    let remote_v1_tip = (temp_tip_path.clone(), mem.read(&temp_tip_path, MAX_TIP_BYTES).unwrap());
    // Restore base on backend so our test session opens at [Base].
    mem.write(&group_file, &remote_v2).unwrap();

    let scripted = ScriptedCasBackend {
        inner: mem.clone(),
        target: group_file.clone(),
        attempt: std::sync::atomic::AtomicUsize::new(0),
        remote_v1,
        remote_v1_tip,
        remote_v2,
    };
    let mut s = crate::session();
    let attach_warnings = s.attach_preset_store(open(Box::new(scripted)));
    assert!(attach_warnings.is_empty(), "{attach_warnings:?}");
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("LocalAdd", "Shared", tip8(8, 8, 3)));
    s.brush_presets_changed();
    s.sync_preset_store();
    let sync_warnings = s.preset_store_mut().unwrap().take_warnings();
    assert!(sync_warnings.is_empty(), "sync warnings: {sync_warnings:?}");

    let (reopened, warnings) = mem_session(&mem);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(photocraft_paint::presets::find(&reopened.tools.presets, "Base").is_some());
    assert!(photocraft_paint::presets::find(&reopened.tools.presets, "LocalAdd").is_some());
    assert!(
        photocraft_paint::presets::find(&reopened.tools.presets, "TempRemote").is_none(),
        "remote addition deleted before CAS attempt 2 must not be resurrected as a local addition"
    );
}

#[test]
fn unreadable_remotely_added_pattern_is_recorded_as_skipped_and_preserved() {
    let mem = MemBackend::default();
    let (mut seed, _) = mem_session(&mem);
    define_pattern(&mut seed, "Alpha", "#101010", 8);
    drop(seed);

    let (mut tab_a, _) = mem_session(&mem);
    let (mut tab_b, _) = mem_session(&mem);

    // Tab A defines "RemoteBroken", then its .pat asset becomes corrupt/unreadable.
    define_pattern(&mut tab_a, "RemoteBroken", "#202020", 8);
    let broken_entry = tab_a.preset_store().unwrap().patterns.index.iter().find(|e| e.name == "RemoteBroken").unwrap().clone();
    mem.write(&broken_entry.file, b"corrupt pat bytes").unwrap();

    // Tab B (stale) defines "Local1" -> merges patterns.json, fails to load RemoteBroken, marks it skipped.
    define_pattern(&mut tab_b, "Local1", "#303030", 8);
    assert!(tab_b.preset_store().unwrap().patterns.skipped.contains(&broken_entry.file), "unreadable remotely added pattern must be recorded in files.skipped");

    // Tab B defines "Local2" -> next sync must still keep RemoteBroken's index entry and file.
    define_pattern(&mut tab_b, "Local2", "#404040", 8);
    let raw_index = mem.read(PATTERNS_FILE, MAX_PATTERNS_BYTES).unwrap();
    let text = std::str::from_utf8(&raw_index).unwrap();
    assert!(text.contains(&broken_entry.id), "skipped remote pattern must remain in patterns.json");
    assert!(mem.read(&broken_entry.file, MAX_PATTERN_BYTES).is_ok(), "skipped remote pattern file must not be deleted");
}

#[test]
fn recover_full_store_reconciles_merged_remote_additions_into_live_library() {
    let mem = MemBackend::default();
    let (mut seed, _) = mem_session(&mem);
    for (name, seed_val) in [("Delete me", 1), ("Keep me", 2)] {
        std::sync::Arc::make_mut(&mut *seed.tools.presets).push(sampled(name, "Existing", tip8(8, 8, seed_val)));
    }
    seed.brush_presets_changed();
    seed.sync_preset_store();
    drop(seed);

    let (mut tab_a, _) = mem_session(&mem);
    let (mut tab_b, _) = mem_session(&mem);

    // Tab A adds "Remote Add" to "Existing".
    let remote_tip = tip8(8, 8, 9);
    let remote_tip_hash = tip_hash(&remote_tip);
    std::sync::Arc::make_mut(&mut *tab_a.tools.presets).push(sampled("Remote Add", "Existing", remote_tip));
    tab_a.brush_presets_changed();
    tab_a.sync_preset_store();

    // Tab B hits full-store recovery while deleting "Delete me" from "Existing" and adding "Fresh" in "New".
    tab_b.preset_store_mut().unwrap().groups.get_mut(&group_file_name("Existing")).unwrap().bytes = MAX_STORE_BYTES;
    std::sync::Arc::make_mut(&mut *tab_b.tools.presets).retain(|p| p.name != "Delete me");
    std::sync::Arc::make_mut(&mut *tab_b.tools.presets).push(sampled("Fresh", "New", tip8(8, 8, 3)));
    tab_b.brush_presets_changed();
    tab_b.sync_preset_store();

    assert!(
        photocraft_paint::presets::find(&tab_b.tools.presets, "Remote Add").is_some(),
        "recover_full_store must reconcile remotely merged presets into the live library"
    );
    assert!(photocraft_paint::presets::find(&tab_b.tools.presets, "Keep me").is_some());
    assert!(photocraft_paint::presets::find(&tab_b.tools.presets, "Delete me").is_none());

    // Reopen from backend and verify the first-pass merge and its tip survived on disk.
    assert!(mem.read(&tip_file(&remote_tip_hash), MAX_TIP_BYTES).is_ok(), "remote addition's tip must survive on disk after recovery");
    let (reopened, warnings) = mem_session(&mem);
    assert!(warnings.is_empty(), "reopening after full-store recovery must succeed without warnings: {warnings:?}");
    assert!(
        photocraft_paint::presets::find(&reopened.tools.presets, "Remote Add").is_some(),
        "first-pass merged remote addition must survive on disk after recover_full_store"
    );
    assert!(photocraft_paint::presets::find(&reopened.tools.presets, "Keep me").is_some());
    assert!(photocraft_paint::presets::find(&reopened.tools.presets, "Delete me").is_none());
}

#[test]
fn write_group_aborts_before_cas_when_merged_remote_tip_cannot_be_decoded() {
    let mem = MemBackend::default();
    let (mut seed, _) = mem_session(&mem);
    std::sync::Arc::make_mut(&mut *seed.tools.presets).push(sampled("Base", "Shared", tip8(8, 8, 1)));
    seed.brush_presets_changed();
    seed.sync_preset_store();
    drop(seed);

    let (mut tab_a, _) = mem_session(&mem);
    let (mut tab_b, _) = mem_session(&mem);

    // Tab A adds a preset with a new tip, then that tip becomes unreadable/missing in storage.
    let remote_tip = tip8(8, 8, 42);
    let remote_hash = tip_hash(&remote_tip);
    std::sync::Arc::make_mut(&mut *tab_a.tools.presets).push(sampled("RemoteTip", "Shared", remote_tip));
    tab_a.brush_presets_changed();
    tab_a.sync_preset_store();
    let remote_group_bytes = mem.read(&group_file_name("Shared"), MAX_GROUP_BYTES).unwrap();
    mem.remove(&tip_file(&remote_hash)).unwrap();

    // Tab B (stale) adds a local preset and syncs: pre-CAS reconstruction must fail and leave remote intact.
    std::sync::Arc::make_mut(&mut *tab_b.tools.presets).push(sampled("LocalAdd", "Shared", tip8(8, 8, 7)));
    tab_b.brush_presets_changed();
    tab_b.sync_preset_store();

    assert_eq!(
        mem.read(&group_file_name("Shared"), MAX_GROUP_BYTES).unwrap(),
        remote_group_bytes,
        "remote group file must not be overwritten when merged preset reconstruction fails"
    );
    assert_ne!(tab_b.preset_store().unwrap().synced_rev, Some(tab_b.tools.presets_rev), "local write must stay pending after failed merged reconstruction");
}

#[test]
fn tip_cleanup_skips_deletion_when_known_group_changed_remotely() {
    let mem = MemBackend::default();
    let shared_tip = tip8(8, 8, 77);
    let shared_hash = tip_hash(&shared_tip);
    let (mut seed, _) = mem_session(&mem);
    std::sync::Arc::make_mut(&mut *seed.tools.presets).push(sampled("InA", "GroupA", shared_tip.clone()));
    std::sync::Arc::make_mut(&mut *seed.tools.presets).push(sampled("Other", "GroupB", tip8(8, 8, 2)));
    seed.brush_presets_changed();
    seed.sync_preset_store();
    drop(seed);

    let (mut tab_a, _) = mem_session(&mem);
    let (mut tab_b, _) = mem_session(&mem);

    // Tab A adds a preset referencing `shared_tip` into known group `GroupB`.
    std::sync::Arc::make_mut(&mut *tab_a.tools.presets).push(sampled("UsesShared", "GroupB", shared_tip));
    tab_a.brush_presets_changed();
    tab_a.sync_preset_store();

    // Tab B deletes "InA" from GroupA (leaving GroupB untouched locally) and syncs.
    std::sync::Arc::make_mut(&mut *tab_b.tools.presets).retain(|p| p.name != "InA");
    tab_b.brush_presets_changed();
    tab_b.sync_preset_store();

    assert!(mem.read(&tip_file(&shared_hash), MAX_TIP_BYTES).is_ok(), "tip referenced by remotely modified known group GroupB must not be deleted");
}

#[test]
fn tip_cleanup_defers_when_remote_group_updates_between_check_and_delete() {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

    /// Backend without atomic group-check + tip-removal coordination: it injects a remote update
    /// to `GroupB` (adding a reference to `shared_tip`) immediately after `list()` or `read()`
    /// observes the old `GroupB`, placing the remote update right between a non-atomic check and
    /// a subsequent `remove()`.
    #[derive(Clone)]
    struct RacyBetweenCheckAndRemove {
        inner: MemBackend,
        group_b_file: String,
        updated_group_b: Vec<u8>,
        armed: Arc<AtomicBool>,
        injected: Arc<AtomicBool>,
    }

    impl PresetBackend for RacyBetweenCheckAndRemove {
        fn list(&self) -> Result<Vec<(String, u64)>, String> {
            let listed = self.inner.list()?;
            if self.armed.load(SeqCst) && !self.injected.swap(true, SeqCst) {
                self.inner.write(&self.group_b_file, &self.updated_group_b)?;
            }
            Ok(listed)
        }
        fn read(&self, name: &str, max: u64) -> Result<Vec<u8>, String> {
            let bytes = self.inner.read(name, max)?;
            if name == self.group_b_file && self.armed.load(SeqCst) && !self.injected.swap(true, SeqCst) {
                self.inner.write(&self.group_b_file, &self.updated_group_b)?;
            }
            Ok(bytes)
        }
        fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
            self.inner.write(name, bytes)
        }
        fn remove(&self, name: &str) -> Result<(), String> {
            self.inner.remove(name)
        }
        // Intentionally uses the default `remove_tips_if_groups_unchanged` (no store-wide lock).
    }

    let mem = MemBackend::default();
    let shared_tip = tip8(8, 8, 91);
    let shared_hash = tip_hash(&shared_tip);
    let (mut seed, _) = mem_session(&mem);
    std::sync::Arc::make_mut(&mut *seed.tools.presets).push(sampled("InA", "GroupA", shared_tip.clone()));
    std::sync::Arc::make_mut(&mut *seed.tools.presets).push(sampled("Other", "GroupB", tip8(8, 8, 3)));
    seed.brush_presets_changed();
    seed.sync_preset_store();
    drop(seed);

    // Prepare the remote GroupB bytes that reference `shared_tip`, without committing them yet.
    let scratch = MemBackend::default();
    *scratch.files.lock().unwrap() = mem.files.lock().unwrap().clone();
    let (mut remote_tab, _) = mem_session(&scratch);
    std::sync::Arc::make_mut(&mut *remote_tab.tools.presets).push(sampled("UsesShared", "GroupB", shared_tip));
    remote_tab.brush_presets_changed();
    remote_tab.sync_preset_store();
    let group_b_file = group_file_name("GroupB");
    let updated_group_b = scratch.read(&group_b_file, MAX_GROUP_BYTES).unwrap();
    drop(remote_tab);

    let racy = RacyBetweenCheckAndRemove {
        inner: mem.clone(),
        group_b_file: group_b_file.clone(),
        updated_group_b: updated_group_b.clone(),
        armed: Arc::new(AtomicBool::new(false)),
        injected: Arc::new(AtomicBool::new(false)),
    };

    let mut tab_b = crate::session();
    let warnings = tab_b.attach_preset_store(open(Box::new(racy.clone())));
    assert!(warnings.is_empty(), "{warnings:?}");

    // Arm the race injector right before Tab B removes "InA" from GroupA and syncs.
    racy.armed.store(true, SeqCst);
    std::sync::Arc::make_mut(&mut *tab_b.tools.presets).retain(|p| p.name != "InA");
    tab_b.brush_presets_changed();
    tab_b.sync_preset_store();

    // Even if the remote GroupB update lands immediately after the check, uncoordinated tip
    // cleanup is deferred so `shared_tip` survives and GroupB opens cleanly with its tip intact.
    if !racy.injected.load(SeqCst) {
        mem.write(&group_b_file, &updated_group_b).unwrap();
    }
    assert!(
        mem.read(&tip_file(&shared_hash), MAX_TIP_BYTES).is_ok(),
        "uncoordinated backend must defer tip deletion instead of racing with remote group updates"
    );
    let opened = open(Box::new(mem));
    assert!(opened.warnings.is_empty(), "{:?}", opened.warnings);
    assert!(opened.presets.iter().any(|p| p.name == "UsesShared"), "GroupB preset referencing shared tip must still load cleanly");
}

#[test]
fn dir_backend_tip_cleanup_coordinates_with_concurrent_group_commit() {
    let dir = TempDir::new("dir-tip-cleanup-lock");
    let shared_tip = tip8(8, 8, 92);
    let shared_hash = tip_hash(&shared_tip);
    let (mut seed, _) = session(&dir);
    std::sync::Arc::make_mut(&mut *seed.tools.presets).push(sampled("InA", "GroupA", shared_tip.clone()));
    std::sync::Arc::make_mut(&mut *seed.tools.presets).push(sampled("Other", "GroupB", tip8(8, 8, 4)));
    seed.brush_presets_changed();
    seed.sync_preset_store();
    drop(seed);

    // Prepare updated GroupB referencing `shared_tip` in a separate dir so we can commit it
    // atomically under DirBackend::lock_store() while another thread attempts tip cleanup.
    let group_b_file = group_file_name("GroupB");
    let group_a_file = group_file_name("GroupA");
    let be = DirBackend::new(&dir.0);
    let old_a_hash = be.hash(&group_a_file, MAX_GROUP_BYTES).unwrap();
    let old_b_hash = be.hash(&group_b_file, MAX_GROUP_BYTES).unwrap();

    let staging = TempDir::new("dir-tip-cleanup-staging");
    for (name, _) in be.list().unwrap() {
        let bytes = be.read(&name, MAX_TIP_BYTES).unwrap();
        DirBackend::new(&staging.0).write(&name, &bytes).unwrap();
    }
    let (mut remote, _) = session(&staging);
    std::sync::Arc::make_mut(&mut *remote.tools.presets).push(sampled("UsesShared", "GroupB", shared_tip));
    remote.brush_presets_changed();
    remote.sync_preset_store();
    let updated_group_b = DirBackend::new(&staging.0).read(&group_b_file, MAX_GROUP_BYTES).unwrap();
    drop(remote);

    // Hold DirBackend's store lock while spawning tip cleanup with the pre-update expected hashes.
    // Commit the updated GroupB before releasing the lock: tip cleanup must block on the lock,
    // observe the new GroupB hash, and defer deleting `shared_tip`.
    let lock = be.lock_store().unwrap();
    let root = dir.0.clone();
    let tip_name = tip_file(&shared_hash);
    let expected: HashMap<String, RecordHash> = HashMap::from([(group_a_file.clone(), old_a_hash), (group_b_file.clone(), old_b_hash)]);
    let (tx, rx) = std::sync::mpsc::channel();
    let handle = std::thread::spawn(move || {
        let worker = DirBackend::new(root);
        let _ = tx.send(());
        worker.remove_tips_if_groups_unchanged(&expected, &[tip_name])
    });
    rx.recv().unwrap();
    be.write_unlocked(&group_b_file, &updated_group_b).unwrap();
    drop(lock);

    let outcome = handle.join().unwrap().unwrap();
    assert!(outcome.is_none(), "DirBackend tip cleanup must abort once the concurrent GroupB commit updates its hash");
    assert!(be.read(&tip_file(&shared_hash), MAX_TIP_BYTES).is_ok(), "shared tip must survive concurrent GroupB commit");

    // When all group hashes match, DirBackend deletes the genuinely orphaned tip cleanly.
    let new_b_hash = be.hash(&group_b_file, MAX_GROUP_BYTES).unwrap();
    let orphan_tip = tip_file(&tip_hash(&tip8(8, 8, 99)));
    be.write(&orphan_tip, &encode_tip(&tip8(8, 8, 99))).unwrap();
    let current_expected: HashMap<String, RecordHash> = HashMap::from([(group_a_file, old_a_hash), (group_b_file, new_b_hash)]);
    let cleaned = be.remove_tips_if_groups_unchanged(&current_expected, std::slice::from_ref(&orphan_tip)).unwrap();
    assert!(matches!(cleaned, Some(ref v) if v.len() == 1 && v[0].is_ok()), "matching group hashes must allow orphan tip deletion");
    assert!(be.read(&orphan_tip, MAX_TIP_BYTES).is_err(), "orphan tip should be removed from DirBackend");
}

#[test]
fn reload_presets_from_backend_preserves_unaccepted_live_edits() {
    let mem = MemBackend::default();
    let (mut s, _) = mem_session(&mem);
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("Saved", "Good", tip8(8, 8, 1)));
    s.brush_presets_changed();
    s.sync_preset_store();

    // Add a preset in an unsaveable group (exceeds MAX_GROUP_NAME_BYTES) so backend rejects it.
    let bad_group = "g".repeat(MAX_GROUP_NAME_BYTES + 1);
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(sampled("PendingLive", &bad_group, tip8(8, 8, 2)));
    s.brush_presets_changed();
    s.sync_preset_store();
    assert_ne!(s.preset_store().unwrap().synced_rev, Some(s.tools.presets_rev));

    let opened = open(Box::new(mem.clone()));
    let _ = s.reload_presets_from_backend(opened);
    assert!(photocraft_paint::presets::find(&s.tools.presets, "PendingLive").is_some(), "unaccepted live brush edit must survive reload_presets_from_backend");
    assert_ne!(s.preset_store().unwrap().synced_rev, Some(s.tools.presets_rev), "reloaded store must not mark unaccepted live edits as synchronized");
}

#[test]
fn merge_named_items_preserves_remote_edit_when_earlier_namesake_deleted() {
    let make_sp = |name: &str, diameter: f32| {
        let brush = BrushSettings { size: diameter, ..Default::default() };
        StoredPreset { name: name.into(), brush, tips: TipRefs::default(), folder: Vec::new(), captures: Default::default() }
    };
    let base = GroupFile {
        format: GROUP_FORMAT.into(),
        version: 1,
        group: "G".into(),
        presets: vec![make_sp("Ink", 10.0), make_sp("Ink", 20.0)],
        tips: BTreeMap::new(),
        current_names: true,
    };
    // Local deletes the first namesake (size 10), keeping the second unchanged (size 20).
    let local = GroupFile { presets: vec![make_sp("Ink", 20.0)], ..base.clone() };
    // Remote keeps the first unchanged (size 10) and edits the second (size 20 -> 25).
    let remote = GroupFile { presets: vec![make_sp("Ink", 10.0), make_sp("Ink", 25.0)], ..base.clone() };

    let merged = merge::merge_group(&base, &local, &remote);
    assert_eq!(merged.presets.len(), 1, "deleted first namesake must stay deleted");
    assert_eq!(merged.presets[0].brush.size, 25.0, "remote edit to surviving namesake must be preserved");

    // Same scenario for Actions.
    let step = |id: &str| crate::actions_cmds::ActionStep::new(id, serde_json::json!({}));
    let a0 = crate::actions_cmds::Action::new("Run", vec![step("a.first")]);
    let a1 = crate::actions_cmds::Action::new("Run", vec![step("a.second")]);
    let a1_edited = crate::actions_cmds::Action::new("Run", vec![step("a.second.edited")]);
    let act_base = ActionsFile::new(vec![a0.clone(), a1.clone()], Vec::new());
    let act_local = ActionsFile::new(vec![a1], Vec::new());
    let act_remote = ActionsFile::new(vec![a0, a1_edited.clone()], Vec::new());
    let act_merged = merge::merge_actions(&act_base, &act_local, &act_remote);
    assert_eq!(act_merged.actions, vec![a1_edited]);
}

#[test]
fn dir_backend_compare_and_swap_and_lockfile_hidden_from_list() {
    let dir = TempDir::new("dir-cas-lock");
    let backend = DirBackend::new(&dir.0);

    // Initial CAS expecting absent file succeeds.
    backend.compare_and_swap("index.json", None, MAX_INDEX_BYTES, b"v1").unwrap();
    let h1 = record_hash(b"v1");

    // Stale CAS fails with current bytes.
    let err = backend.compare_and_swap("index.json", None, MAX_INDEX_BYTES, b"v2").unwrap_err();
    assert_eq!(err, CasError::Stale(Some(b"v1".to_vec())));

    // Matching CAS succeeds.
    backend.compare_and_swap("index.json", Some(h1), MAX_INDEX_BYTES, b"v2").unwrap();
    let h2 = record_hash(b"v2");

    // Stale compare_and_remove fails; matching succeeds.
    assert_eq!(backend.compare_and_remove("index.json", Some(h1), MAX_INDEX_BYTES).unwrap_err(), CasError::Stale(Some(b"v2".to_vec())));
    backend.compare_and_remove("index.json", Some(h2), MAX_INDEX_BYTES).unwrap();

    // Lockfile must never appear in list().
    let listed = backend.list().unwrap();
    assert!(listed.iter().all(|(n, _)| n != STORE_LOCK_FILE), "lockfile must be hidden from list(): {listed:?}");
}

#[test]
fn sync_index_remote_merge_reconciles_restored_builtin_group_order_and_new_group() {
    let mem = MemBackend::default();
    let builtins = photocraft_paint::presets::builtin_shared();
    assert!(builtins.len() >= 2);
    let restored_name = builtins[0].name.clone();
    let local_hide_name = builtins[1].name.clone();

    let (mut seed, _) = mem_session(&mem);
    std::sync::Arc::make_mut(&mut *seed.tools.presets).retain(|p| p.name != restored_name);
    std::sync::Arc::make_mut(&mut *seed.tools.presets).push(sampled("InA", "GroupA", tip8(8, 8, 1)));
    std::sync::Arc::make_mut(&mut *seed.tools.presets).push(sampled("InB", "GroupB", tip8(8, 8, 2)));
    seed.brush_presets_changed();
    seed.sync_preset_store();
    drop(seed);

    let (mut tab_a, _) = mem_session(&mem);
    let (mut tab_b, _) = mem_session(&mem);

    // Tab A restores the hidden built-in, reorders GroupB before GroupA, and adds GroupC.
    {
        let list = std::sync::Arc::make_mut(&mut *tab_a.tools.presets);
        list.insert(0, builtins[0].clone());
        let pos_a = list.iter().position(|p| p.group == "GroupA").unwrap();
        let pos_b = list.iter().position(|p| p.group == "GroupB").unwrap();
        list.swap(pos_a, pos_b);
        list.push(sampled("FromC", "GroupC", tip8(8, 8, 3)));
    }
    tab_a.brush_presets_changed();
    tab_a.sync_preset_store();

    // Tab B (stale!) hides a different built-in and syncs -> stale index CAS merge.
    std::sync::Arc::make_mut(&mut *tab_b.tools.presets).retain(|p| p.name != local_hide_name);
    tab_b.brush_presets_changed();
    tab_b.sync_preset_store();

    assert!(photocraft_paint::presets::find(&tab_b.tools.presets, &restored_name).is_some(), "remotely restored built-in must be restored in live library");
    assert!(photocraft_paint::presets::find(&tab_b.tools.presets, &local_hide_name).is_none(), "locally hidden built-in must stay hidden");
    assert!(photocraft_paint::presets::find(&tab_b.tools.presets, "FromC").is_some(), "newly listed remote group must be loaded into live library");
    let pos_b = tab_b.tools.presets.iter().position(|p| !p.builtin && p.group == "GroupB").unwrap();
    let pos_a = tab_b.tools.presets.iter().position(|p| !p.builtin && p.group == "GroupA").unwrap();
    assert!(pos_b < pos_a, "merged group order (GroupB before GroupA) must be applied to live library");

    // Next local edit on Tab B must NOT overwrite the remotely restored builtin, group order, or GroupC.
    std::sync::Arc::make_mut(&mut *tab_b.tools.presets).push(sampled("AfterMerge", "GroupA", tip8(8, 8, 4)));
    tab_b.brush_presets_changed();
    tab_b.sync_preset_store();

    let (reopened, warnings) = mem_session(&mem);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(photocraft_paint::presets::find(&reopened.tools.presets, &restored_name).is_some(), "restored builtin must survive subsequent local edit");
    assert!(photocraft_paint::presets::find(&reopened.tools.presets, &local_hide_name).is_none());
    assert!(photocraft_paint::presets::find(&reopened.tools.presets, "FromC").is_some(), "remote group GroupC must survive subsequent local edit");
    assert!(photocraft_paint::presets::find(&reopened.tools.presets, "AfterMerge").is_some());
    let reopened_b = reopened.tools.presets.iter().position(|p| !p.builtin && p.group == "GroupB").unwrap();
    let reopened_a = reopened.tools.presets.iter().position(|p| !p.builtin && p.group == "GroupA").unwrap();
    assert!(reopened_b < reopened_a, "merged group order must survive subsequent local edit");
}

#[test]
fn reload_presets_from_backend_preserves_failed_same_id_pattern_replacement() {
    let mem = MemBackend::default();
    let (mut s, _) = mem_session(&mem);
    define_pattern(&mut s, "Original", "#112233", 8);
    let pat_id = s.patterns.items.iter().find(|p| p.name == "Original").unwrap().id.clone();

    // Replace the existing pattern's pixels in memory with the SAME id (different size),
    // and mark its asset write as failed so it is unaccepted while its ID still exists in backend.
    let mut replacement = s.patterns.items.iter().find(|p| p.id == pat_id).unwrap().clone();
    replacement.width = 16;
    replacement.height = 16;
    replacement.name = "Replaced".into();
    let idx = s.patterns.items.iter().position(|p| p.id == pat_id).unwrap();
    s.patterns.items[idx] = replacement;
    s.patterns.stored.remove(&pat_id);
    s.patterns.pixels_rev = s.patterns.pixels_rev.wrapping_add(1);
    s.preset_store_mut().unwrap().patterns.failed.insert(pat_id.clone());

    let opened = open(Box::new(mem.clone()));
    let _ = s.reload_presets_from_backend(opened);

    let reloaded = s.patterns.items.iter().find(|p| p.id == pat_id).expect("pattern must exist");
    assert_eq!(reloaded.name, "Replaced", "failed same-ID replacement must replace rebuilt entry");
    assert_eq!((reloaded.width, reloaded.height), (16, 16), "failed same-ID replacement dimensions must survive reload");
    assert!(!s.patterns.stored.contains_key(&pat_id), "stored size map must match preserved live replacement");
    assert_ne!(s.preset_store().unwrap().patterns.pixels_rev, s.patterns.pixels_rev, "unaccepted pattern replacement must stay unsynced");
}

#[test]
fn reload_presets_from_backend_three_way_merges_unaccepted_group_with_remote_additions() {
    let mem = MemBackend::default();
    let (mut seed, _) = mem_session(&mem);
    std::sync::Arc::make_mut(&mut *seed.tools.presets).push(sampled("Base", "Shared", tip8(8, 8, 1)));
    seed.brush_presets_changed();
    seed.sync_preset_store();
    drop(seed);

    let (mut tab_a, _) = mem_session(&mem);
    let (mut tab_b, _) = mem_session(&mem);

    // Tab A adds "RemoteR" to "Shared" and persists it.
    std::sync::Arc::make_mut(&mut *tab_a.tools.presets).push(sampled("RemoteR", "Shared", tip8(8, 8, 2)));
    tab_a.brush_presets_changed();
    tab_a.sync_preset_store();

    // Tab B adds an unaccepted local preset "LocalL" to "Shared" (never synced to backend).
    std::sync::Arc::make_mut(&mut *tab_b.tools.presets).push(sampled("LocalL", "Shared", tip8(8, 8, 3)));
    tab_b.brush_presets_changed();

    // Reloading from backend must 3-way merge Tab B's pending edit with Tab A's remote addition.
    let opened = open(Box::new(mem.clone()));
    let _ = tab_b.reload_presets_from_backend(opened);

    assert!(photocraft_paint::presets::find(&tab_b.tools.presets, "Base").is_some());
    assert!(
        photocraft_paint::presets::find(&tab_b.tools.presets, "RemoteR").is_some(),
        "unrelated remote addition must not be dropped when preserving unaccepted group"
    );
    assert!(photocraft_paint::presets::find(&tab_b.tools.presets, "LocalL").is_some(), "unaccepted local addition must be preserved");
    assert_ne!(tab_b.preset_store().unwrap().synced_rev, Some(tab_b.tools.presets_rev), "pending sync status must be preserved");
}

#[test]
fn pattern_pixel_replacement_uses_asset_cas_and_does_not_overwrite_concurrent_replacement() {
    let mem = MemBackend::default();
    let (mut seed, _) = mem_session(&mem);
    define_pattern(&mut seed, "Shared", "#101010", 8);
    let pat_id = seed.patterns.items.iter().find(|p| p.name == "Shared").unwrap().id.clone();
    drop(seed);

    let (mut tab_a, _) = mem_session(&mem);
    let (mut tab_b, _) = mem_session(&mem);

    // Helper to build a solid-color 8x8 pattern with the shared ID.
    let make_replacement = |s: &mut Session, color: &str, name: &str| {
        s.execute("file.new", json!({"width": 8, "height": 6})).unwrap();
        crate::tests::fill_active(s, None, color);
        s.execute("edit.definePattern", json!({"name": "tmp"})).unwrap();
        let mut p = s.patterns.items.pop().unwrap();
        p.id = pat_id.clone();
        p.name = name.into();
        let idx = s.patterns.items.iter().position(|x| x.id == pat_id).unwrap();
        s.patterns.items[idx] = p;
        s.patterns.stored.remove(&pat_id);
        s.patterns.pixels_rev = s.patterns.pixels_rev.wrapping_add(1);
    };

    // Tab A replaces the shared pattern's pixels with red and syncs.
    make_replacement(&mut tab_a, "#ff0000", "Shared");
    tab_a.sync_preset_store();
    let file = patterns::file_name_for_test(&pat_id);
    let tab_a_bytes = mem.read(&file, MAX_PATTERN_BYTES).unwrap();

    // Tab B (stale!) replaces the same shared pattern's pixels with green and syncs.
    make_replacement(&mut tab_b, "#00ff00", "Shared");
    tab_b.sync_preset_store();
    let warnings = tab_b.preset_store_mut().unwrap().take_warnings();
    assert!(warnings.iter().any(|w| w.contains("changed concurrently")), "concurrent pixel replacement must report CAS conflict warning: {warnings:?}");
    assert_eq!(mem.read(&file, MAX_PATTERN_BYTES).unwrap(), tab_a_bytes, "stale pixel replacement must NOT overwrite the other session's pattern asset");
}

#[test]
fn pattern_reconcile_reloads_surviving_pattern_when_remote_metadata_changes() {
    let mem = MemBackend::default();
    let (mut seed, _) = mem_session(&mem);
    define_pattern(&mut seed, "Shared", "#101010", 8);
    let pat_id = seed.patterns.items.iter().find(|p| p.name == "Shared").unwrap().id.clone();
    drop(seed);

    let (mut tab_a, _) = mem_session(&mem);
    let (mut tab_b, _) = mem_session(&mem);

    // Tab A replaces the surviving pattern with a 16x6 pattern and syncs.
    tab_a.execute("file.new", json!({"width": 16, "height": 6})).unwrap();
    crate::tests::fill_active(&mut tab_a, None, "#00a0ff");
    tab_a.execute("edit.definePattern", json!({"name": "tmp"})).unwrap();
    let mut updated = tab_a.patterns.items.pop().unwrap();
    updated.id = pat_id.clone();
    updated.name = "SharedUpdated".into();
    let idx = tab_a.patterns.items.iter().position(|p| p.id == pat_id).unwrap();
    tab_a.patterns.items[idx] = updated;
    tab_a.patterns.stored.remove(&pat_id);
    tab_a.patterns.pixels_rev = tab_a.patterns.pixels_rev.wrapping_add(1);
    tab_a.sync_preset_store();

    // Tab B (stale!) defines an unrelated pattern -> patterns.json CAS merges and reconciles.
    define_pattern(&mut tab_b, "LocalOnly", "#303030", 8);

    let surviving = tab_b.patterns.items.iter().find(|p| p.id == pat_id).expect("surviving pattern must exist");
    assert_eq!(surviving.name, "SharedUpdated");
    assert_eq!(surviving.width, 16, "surviving pattern must be reloaded with updated remote dimensions");

    // Now test unreadable surviving remote asset: Tab A updates dimensions, then asset is corrupted.
    let (mut tab_c, _) = mem_session(&mem);
    let (mut tab_d, _) = mem_session(&mem);
    tab_c.execute("file.new", json!({"width": 20, "height": 6})).unwrap();
    crate::tests::fill_active(&mut tab_c, None, "#ffaa00");
    tab_c.execute("edit.definePattern", json!({"name": "tmp2"})).unwrap();
    let mut updated2 = tab_c.patterns.items.pop().unwrap();
    updated2.id = pat_id.clone();
    updated2.name = "SharedCorrupt".into();
    let idx2 = tab_c.patterns.items.iter().position(|p| p.id == pat_id).unwrap();
    tab_c.patterns.items[idx2] = updated2;
    tab_c.patterns.stored.remove(&pat_id);
    tab_c.patterns.pixels_rev = tab_c.patterns.pixels_rev.wrapping_add(1);
    tab_c.sync_preset_store();

    let file = patterns::file_name_for_test(&pat_id);
    let corrupt_bytes = b"not a valid pat file".to_vec();
    mem.write(&file, &corrupt_bytes).unwrap();

    // Tab D (stale!) defines an unrelated pattern -> reconcile fails to load updated asset,
    // marks it skipped, and must not overwrite the unreadable asset on a subsequent sync.
    define_pattern(&mut tab_d, "LocalD", "#444444", 8);
    assert!(tab_d.preset_store().unwrap().patterns.skipped.contains(&file), "unreadable remote surviving asset must be marked skipped");
    define_pattern(&mut tab_d, "LocalD2", "#555555", 8);
    assert_eq!(mem.read(&file, MAX_PATTERN_BYTES).unwrap(), corrupt_bytes, "skipped unreadable surviving asset must not be overwritten on next sync");
    let raw_index = mem.read(PATTERNS_FILE, patterns::MAX_PATTERN_INDEX_BYTES).unwrap();
    let parsed_index = patterns::parse_index(&raw_index).unwrap();
    let entry = parsed_index.iter().find(|e| e.id == pat_id).expect("skipped pattern must remain in index");
    assert_eq!(entry.name, "SharedCorrupt", "unrelated save must preserve accepted remote name for skipped surviving pattern");
    assert_eq!(entry.width, 20, "unrelated save must preserve accepted remote width for skipped surviving pattern");
}

#[test]
fn large_pattern_concurrent_replacements_with_identical_previews_detect_cas_conflict() {
    let mem = MemBackend::default();
    let (mut seed, _) = mem_session(&mem);
    seed.execute("file.new", json!({"width": 256, "height": 256})).unwrap();
    crate::tests::fill_active(&mut seed, None, "#ffffff");
    seed.execute("edit.definePattern", json!({"name": "Big"})).unwrap();
    let pat_id = seed.patterns.items.iter().find(|p| p.name == "Big").unwrap().id.clone();
    drop(seed);

    // Both tabs open the large pattern via its preview.
    let (mut tab_a, _) = mem_session(&mem);
    let (mut tab_b, _) = mem_session(&mem);
    assert!(tab_a.patterns.stored.contains_key(&pat_id), "large pattern should open as preview");
    assert!(tab_b.patterns.stored.contains_key(&pat_id), "large pattern should open as preview");

    // Replace pixel (1, 1) only: nearest-neighbor 256 -> 128 preview samples even coordinates
    // (0, 2, 4, ...), so both replacements produce identical preview bytes but different full files.
    let replace_odd_pixel = |s: &mut Session, color: &str| {
        s.execute("file.new", json!({"width": 256, "height": 256})).unwrap();
        crate::tests::fill_active(s, None, "#ffffff");
        crate::tests::fill_active(s, Some(photocraft_geom::Rect::new(1, 1, 2, 2)), color);
        s.execute("edit.definePattern", json!({"name": "tmp"})).unwrap();
        let mut p = s.patterns.items.pop().unwrap();
        p.id = pat_id.clone();
        p.name = "Big".into();
        let idx = s.patterns.items.iter().position(|x| x.id == pat_id).unwrap();
        s.patterns.items[idx] = p;
        s.patterns.stored.remove(&pat_id);
        s.patterns.pixels_rev = s.patterns.pixels_rev.wrapping_add(1);
    };

    replace_odd_pixel(&mut tab_a, "#ff0000");
    tab_a.sync_preset_store();
    let file = patterns::file_name_for_test(&pat_id);
    let tab_a_full = mem.read(&file, MAX_PATTERN_BYTES).unwrap();

    replace_odd_pixel(&mut tab_b, "#0000ff");
    tab_b.sync_preset_store();
    let warnings = tab_b.preset_store_mut().unwrap().take_warnings();
    assert!(
        warnings.iter().any(|w| w.contains("changed concurrently")),
        "concurrent large-pattern replacement with identical preview must fail full-asset CAS: {warnings:?}"
    );
    assert_eq!(mem.read(&file, MAX_PATTERN_BYTES).unwrap(), tab_a_full, "stale large replacement must NOT overwrite the other session's full asset");
}

#[test]
fn small_pattern_with_obsolete_preview_can_be_replaced_by_large_pattern() {
    let mem = MemBackend::default();
    let (mut seed, _) = mem_session(&mem);
    define_pattern(&mut seed, "Grow", "#224466", 8);
    let pat_id = seed.patterns.items.iter().find(|p| p.name == "Grow").unwrap().id.clone();
    drop(seed);

    // Plant an obsolete `.preview.pat` file alongside the small pattern.
    let preview_key = patterns::preview_name(&pat_id);
    mem.write(&preview_key, b"obsolete preview bytes").unwrap();

    let (mut s, warnings) = mem_session(&mem);
    assert!(warnings.is_empty(), "{warnings:?}");

    // Replace the small pattern with a large one and sync.
    s.execute("file.new", json!({"width": 256, "height": 256})).unwrap();
    crate::tests::fill_active(&mut s, None, "#336699");
    s.execute("edit.definePattern", json!({"name": "tmp"})).unwrap();
    let mut big = s.patterns.items.pop().unwrap();
    big.id = pat_id.clone();
    big.name = "Grow".into();
    let idx = s.patterns.items.iter().position(|p| p.id == pat_id).unwrap();
    s.patterns.items[idx] = big;
    s.patterns.stored.remove(&pat_id);
    s.patterns.pixels_rev = s.patterns.pixels_rev.wrapping_add(1);
    s.sync_preset_store();

    let sync_warnings = s.preset_store_mut().unwrap().take_warnings();
    assert!(sync_warnings.is_empty(), "small-to-large replacement with obsolete preview must succeed: {sync_warnings:?}");
    let new_preview = mem.read(&preview_key, MAX_PATTERN_BYTES).unwrap();
    assert_ne!(new_preview, b"obsolete preview bytes", "obsolete preview must be replaced with the new large pattern preview");
}

#[test]
fn reload_presets_from_backend_preserves_refused_group_removal_builtin_delta_and_pattern_cas_base() {
    let mem = MemBackend::default();
    let (mut seed, _) = mem_session(&mem);
    std::sync::Arc::make_mut(&mut *seed.tools.presets).push(sampled("BaseBrush", "SharedGrp", tip8(8, 8, 1)));
    seed.brush_presets_changed();
    seed.sync_preset_store();
    define_pattern(&mut seed, "SharedPat", "#101010", 8);
    let pat_id = seed.patterns.items.iter().find(|p| p.name == "SharedPat").unwrap().id.clone();
    drop(seed);

    let (mut tab_a, _) = mem_session(&mem);
    let (mut tab_b, _) = mem_session(&mem);
    let builtins = photocraft_paint::presets::builtin_shared();
    let remote_hide = builtins[0].name.clone();
    let local_hide = builtins[1].name.clone();

    // Tab A adds a brush to SharedGrp, hides Builtin[0], and replaces SharedPat's pixels.
    {
        let list = std::sync::Arc::make_mut(&mut *tab_a.tools.presets);
        list.push(sampled("RemoteBrush", "SharedGrp", tip8(8, 8, 2)));
        list.retain(|p| p.name != remote_hide);
    }
    tab_a.brush_presets_changed();
    tab_a.sync_preset_store();

    tab_a.execute("file.new", json!({"width": 8, "height": 6})).unwrap();
    crate::tests::fill_active(&mut tab_a, None, "#ff0000");
    tab_a.execute("edit.definePattern", json!({"name": "tmp"})).unwrap();
    let mut pat_a = tab_a.patterns.items.pop().unwrap();
    pat_a.id = pat_id.clone();
    pat_a.name = "SharedPat".into();
    let pidx_a = tab_a.patterns.items.iter().position(|p| p.id == pat_id).unwrap();
    tab_a.patterns.items[pidx_a] = pat_a;
    tab_a.patterns.stored.remove(&pat_id);
    tab_a.patterns.pixels_rev = tab_a.patterns.pixels_rev.wrapping_add(1);
    tab_a.sync_preset_store();
    let pat_file = patterns::file_name_for_test(&pat_id);
    let tab_a_pat_bytes = mem.read(&pat_file, MAX_PATTERN_BYTES).unwrap();

    // Tab B deletes the entire SharedGrp (compare_and_remove returns Stale!), hides Builtin[1]
    // (unsynced), and replaces SharedPat's pixels (fails CAS!).
    {
        let list = std::sync::Arc::make_mut(&mut *tab_b.tools.presets);
        list.retain(|p| p.group != "SharedGrp" && p.name != local_hide);
    }
    tab_b.brush_presets_changed();
    tab_b.sync_preset_store();
    let brush_warnings = tab_b.preset_store_mut().unwrap().take_warnings();
    assert!(
        brush_warnings.iter().any(|w| w.contains("changed concurrently")),
        "stale whole-group removal must emit warning and stay pending: {brush_warnings:?}"
    );
    assert_ne!(tab_b.preset_store().unwrap().synced_rev, Some(tab_b.tools.presets_rev), "refused group removal must keep presets unsynced");

    tab_b.execute("file.new", json!({"width": 8, "height": 6})).unwrap();
    crate::tests::fill_active(&mut tab_b, None, "#00ff00");
    tab_b.execute("edit.definePattern", json!({"name": "tmp"})).unwrap();
    let mut pat_b = tab_b.patterns.items.pop().unwrap();
    pat_b.id = pat_id.clone();
    pat_b.name = "SharedPat".into();
    let pidx_b = tab_b.patterns.items.iter().position(|p| p.id == pat_id).unwrap();
    tab_b.patterns.items[pidx_b] = pat_b;
    tab_b.patterns.stored.remove(&pat_id);
    tab_b.patterns.pixels_rev = tab_b.patterns.pixels_rev.wrapping_add(1);
    tab_b.sync_preset_store();
    let _ = tab_b.preset_store_mut().unwrap().take_warnings();

    // Reload Tab B from backend.
    let opened = open(Box::new(mem.clone()));
    let _ = tab_b.reload_presets_from_backend(opened);

    // 1. Refused group removal reconciled: BaseBrush stays deleted while RemoteBrush survives.
    assert!(photocraft_paint::presets::find(&tab_b.tools.presets, "BaseBrush").is_none(), "locally deleted BaseBrush must stay deleted after reload");
    assert!(photocraft_paint::presets::find(&tab_b.tools.presets, "RemoteBrush").is_some(), "remotely added RemoteBrush must survive reload");
    // 2. Built-in visibility delta preserved: both remote_hide and local_hide remain hidden.
    assert!(photocraft_paint::presets::find(&tab_b.tools.presets, &remote_hide).is_none(), "remotely hidden built-in must stay hidden");
    assert!(photocraft_paint::presets::find(&tab_b.tools.presets, &local_hide).is_none(), "locally hidden built-in must stay hidden across reload");
    assert_ne!(tab_b.preset_store().unwrap().synced_rev, Some(tab_b.tools.presets_rev), "reloaded pending changes must keep synced_rev pending");

    // 3. Subsequent sync must NOT overwrite Tab A's pattern asset using the newly opened remote hash!
    tab_b.sync_preset_store();
    assert_eq!(
        mem.read(&pat_file, MAX_PATTERN_BYTES).unwrap(),
        tab_a_pat_bytes,
        "reloaded pending pattern replacement must retain its original CAS base and not overwrite remote pixels"
    );
}

#[test]
fn reload_presets_from_backend_preserves_refused_group_and_library_reorder() {
    let mem = MemBackend::default();
    let (mut seed, _) = mem_session(&mem);
    {
        let list = std::sync::Arc::make_mut(&mut *seed.tools.presets);
        list.push(sampled("BrushA", "GrpA", tip8(8, 8, 1)));
        list.push(sampled("BrushB", "GrpB", tip8(8, 8, 2)));
    }
    seed.brush_presets_changed();
    seed.sync_preset_store();
    drop(seed);

    let (mut s, warnings) = mem_session(&mem);
    assert!(warnings.is_empty(), "{warnings:?}");

    // 1. Pure group-order change: swap [GrpA, GrpB] -> [GrpB, GrpA] (IndexFile::order stays empty).
    {
        let list = std::sync::Arc::make_mut(&mut *s.tools.presets);
        let pos_a = list.iter().position(|p| p.name == "BrushA").unwrap();
        let pos_b = list.iter().position(|p| p.name == "BrushB").unwrap();
        assert!(pos_a < pos_b);
        list.swap(pos_a, pos_b);
    }
    s.brush_presets_changed();
    // Simulate a refused index write: do not commit to backend, then reload from backend.
    let opened = open(Box::new(mem.clone()));
    let _ = s.reload_presets_from_backend(opened);

    let pos_a = s.tools.presets.iter().position(|p| p.name == "BrushA").unwrap();
    let pos_b = s.tools.presets.iter().position(|p| p.name == "BrushB").unwrap();
    assert!(pos_b < pos_a, "refused group reorder [GrpB, GrpA] must survive reload");
    assert_ne!(s.preset_store().unwrap().synced_rev, Some(s.tools.presets_rev), "reloaded pending reorder must leave synced_rev unset");

    // Subsequent sync must persist the reordered groups to index.json.
    s.sync_preset_store();
    let (reopened, _) = mem_session(&mem);
    let r_pos_a = reopened.tools.presets.iter().position(|p| p.name == "BrushA").unwrap();
    let r_pos_b = reopened.tools.presets.iter().position(|p| p.name == "BrushB").unwrap();
    assert!(r_pos_b < r_pos_a, "subsequent sync must persist the preserved group reorder");

    // 2. Custom library-order change: move BrushA before all built-ins (non-empty IndexFile::order).
    {
        let list = std::sync::Arc::make_mut(&mut *s.tools.presets);
        let idx = list.iter().position(|p| p.name == "BrushA").unwrap();
        let brush_a = list.remove(idx);
        list.insert(0, brush_a);
    }
    s.brush_presets_changed();
    let opened = open(Box::new(mem.clone()));
    let _ = s.reload_presets_from_backend(opened);

    assert_eq!(s.tools.presets[0].name, "BrushA", "refused library reorder must survive reload");
    assert_ne!(s.preset_store().unwrap().synced_rev, Some(s.tools.presets_rev), "reloaded library reorder must leave synced_rev unset");

    s.sync_preset_store();
    let (reopened2, _) = mem_session(&mem);
    assert_eq!(reopened2.tools.presets[0].name, "BrushA", "subsequent sync must persist the preserved library reorder");
}

#[test]
fn reload_presets_from_backend_preserves_pending_pattern_without_reverting_remote_rename() {
    let mem = MemBackend::default();
    let (mut seed, _) = mem_session(&mem);
    define_pattern(&mut seed, "OriginalP", "#112233", 8);
    define_pattern(&mut seed, "PatQ", "#445566", 8);
    let id_p = seed.patterns.items.iter().find(|p| p.name == "OriginalP").unwrap().id.clone();
    let id_q = seed.patterns.items.iter().find(|p| p.name == "PatQ").unwrap().id.clone();
    drop(seed);

    let (mut tab_a, _) = mem_session(&mem);
    let (mut tab_b, _) = mem_session(&mem);

    // Tab A renames P -> "RemoteRename" and replaces Q's pixels.
    tab_a.patterns.items.iter_mut().find(|p| p.id == id_p).unwrap().name = "RemoteRename".into();
    tab_a.execute("file.new", json!({"width": 8, "height": 6})).unwrap();
    crate::tests::fill_active(&mut tab_a, None, "#ff0000");
    tab_a.execute("edit.definePattern", json!({"name": "tmp"})).unwrap();
    let mut qa = tab_a.patterns.items.pop().unwrap();
    qa.id = id_q.clone();
    qa.name = "PatQ".into();
    tab_a.patterns.upsert(qa);
    tab_a.sync_preset_store();
    let q_file = patterns::file_name_for_test(&id_q);
    let tab_a_q_bytes = mem.read(&q_file, MAX_PATTERN_BYTES).unwrap();

    // Tab B leaves P unchanged and replaces Q's pixels (which fails CAS against Tab A).
    tab_b.execute("file.new", json!({"width": 8, "height": 6})).unwrap();
    crate::tests::fill_active(&mut tab_b, None, "#00ff00");
    tab_b.execute("edit.definePattern", json!({"name": "tmp"})).unwrap();
    let mut qb = tab_b.patterns.items.pop().unwrap();
    qb.id = id_q.clone();
    qb.name = "PatQ".into();
    let qb_gen = qb.surface.generation();
    tab_b.patterns.upsert(qb);
    tab_b.sync_preset_store();
    let _ = tab_b.preset_store_mut().unwrap().take_warnings();

    // Reload Tab B from backend.
    let opened = open(Box::new(mem.clone()));
    let _ = tab_b.reload_presets_from_backend(opened);

    // P was unchanged locally, so Tab A's remote rename must survive reload.
    let p_after = tab_b.patterns.items.iter().find(|p| p.id == id_p).unwrap();
    assert_eq!(p_after.name, "RemoteRename", "unchanged small pattern must keep its remote rename across reload");

    // Q was modified locally, so its pending surface and original CAS expectation must survive.
    let q_after = tab_b.patterns.items.iter().find(|p| p.id == id_q).unwrap();
    assert_eq!(q_after.surface.generation(), qb_gen, "pending pattern Q must keep its local pixels across reload");

    // A later sync on Tab B must NOT overwrite Tab A's Q pixels and must NOT revert P's rename.
    tab_b.sync_preset_store();
    assert_eq!(mem.read(&q_file, MAX_PATTERN_BYTES).unwrap(), tab_a_q_bytes, "reloaded pending Q must retain original CAS base");
    let raw_index = mem.read(PATTERNS_FILE, patterns::MAX_PATTERN_INDEX_BYTES).unwrap();
    let parsed = patterns::parse_index(&raw_index).unwrap();
    assert_eq!(parsed.iter().find(|e| e.id == id_p).unwrap().name, "RemoteRename", "later sync must not roll back unrelated remote rename of P");
}

#[test]
fn large_pattern_paired_cas_rejects_atomically_without_mixed_assets() {
    let mem = MemBackend::default();
    let (mut seed, _) = mem_session(&mem);
    seed.execute("file.new", json!({"width": 256, "height": 256})).unwrap();
    crate::tests::fill_active(&mut seed, None, "#101010");
    seed.execute("edit.definePattern", json!({"name": "BigPair"})).unwrap();
    let pat_id = seed.patterns.items.iter().find(|p| p.name == "BigPair").unwrap().id.clone();
    drop(seed);

    let full_key = patterns::file_name_for_test(&pat_id);
    let preview_key = patterns::preview_name(&pat_id);
    let p0_hash = mem.hash(&preview_key, MAX_PATTERN_BYTES).unwrap();

    // Tab A commits replacement (F1, P1).
    let (mut tab_a, _) = mem_session(&mem);
    tab_a.execute("file.new", json!({"width": 256, "height": 256})).unwrap();
    crate::tests::fill_active(&mut tab_a, None, "#ff0000");
    tab_a.execute("edit.definePattern", json!({"name": "tmp"})).unwrap();
    let mut pat_a = tab_a.patterns.items.pop().unwrap();
    pat_a.id = pat_id.clone();
    pat_a.name = "BigPair".into();
    tab_a.patterns.upsert(pat_a);
    tab_a.sync_preset_store();
    let f1_bytes = mem.read(&full_key, MAX_PATTERN_BYTES).unwrap();
    let p1_bytes = mem.read(&preview_key, MAX_PATTERN_BYTES).unwrap();
    let f1_hash = record_hash(&f1_bytes);

    // Tab B opens, then simulate mixed expectations (current full hash F1 + stale preview hash P0).
    let (mut tab_b, _) = mem_session(&mem);
    {
        let st = tab_b.preset_store_mut().unwrap();
        st.patterns.asset_hashes.insert(full_key.clone(), f1_hash);
        st.patterns.asset_hashes.insert(preview_key.clone(), p0_hash);
    }
    tab_b.execute("file.new", json!({"width": 256, "height": 256})).unwrap();
    crate::tests::fill_active(&mut tab_b, None, "#0000ff");
    tab_b.execute("edit.definePattern", json!({"name": "tmp"})).unwrap();
    let mut pat_b = tab_b.patterns.items.pop().unwrap();
    pat_b.id = pat_id.clone();
    pat_b.name = "BigPair".into();
    tab_b.patterns.upsert(pat_b);
    tab_b.sync_preset_store();

    let warnings = tab_b.preset_store_mut().unwrap().take_warnings();
    assert!(
        warnings.iter().any(|w| w.contains("changed concurrently")),
        "paired CAS with stale preview expectation must fail with conflict warning: {warnings:?}"
    );
    assert_eq!(mem.read(&full_key, MAX_PATTERN_BYTES).unwrap(), f1_bytes, "failed paired CAS must NOT overwrite full file F1");
    assert_eq!(mem.read(&preview_key, MAX_PATTERN_BYTES).unwrap(), p1_bytes, "failed paired CAS must NOT modify preview file P1");

    // Also verify DirBackend::compare_and_swap_batch rejects atomically under its file lock.
    let dir = TempDir::new("paired-cas");
    let backend = DirBackend::new(&dir.0);
    backend.write(&full_key, &f1_bytes).unwrap();
    backend.write(&preview_key, &p1_bytes).unwrap();
    let writes = [
        CasWrite { name: &full_key, expected: Some(f1_hash), max_read: MAX_PATTERN_BYTES, bytes: b"f2-new" },
        CasWrite { name: &preview_key, expected: Some(p0_hash), max_read: MAX_PATTERN_BYTES, bytes: b"p2-new" },
    ];
    assert_eq!(backend.compare_and_swap_batch(&writes), Err(CasError::Stale(None)));
    assert_eq!(backend.read(&full_key, MAX_PATTERN_BYTES).unwrap(), f1_bytes, "DirBackend must leave full file untouched on batch CAS conflict");
    assert_eq!(backend.read(&preview_key, MAX_PATTERN_BYTES).unwrap(), p1_bytes, "DirBackend must leave preview file untouched on batch CAS conflict");
}

#[test]
fn large_pattern_partial_batch_write_recovers_after_transient_preview_failure() {
    use std::sync::atomic::{AtomicBool, Ordering};

    struct FailPreviewOnce {
        inner: MemBackend,
        preview_key: String,
        fail_preview: std::sync::Arc<AtomicBool>,
    }

    impl PresetBackend for FailPreviewOnce {
        fn list(&self) -> Result<Vec<(String, u64)>, String> {
            self.inner.list()
        }
        fn read(&self, name: &str, max: u64) -> Result<Vec<u8>, String> {
            self.inner.read(name, max)
        }
        fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
            if name == self.preview_key && self.fail_preview.swap(false, Ordering::SeqCst) {
                return Err("injected transient preview write failure".into());
            }
            self.inner.write(name, bytes)
        }
        fn remove(&self, name: &str) -> Result<(), String> {
            self.inner.remove(name)
        }
        // Uses default PresetBackend::compare_and_swap_batch intentionally.
    }

    let mem = MemBackend::default();
    let (mut seed, _) = mem_session(&mem);
    seed.execute("file.new", json!({"width": 256, "height": 256})).unwrap();
    crate::tests::fill_active(&mut seed, None, "#101010");
    seed.execute("edit.definePattern", json!({"name": "RecoverBig"})).unwrap();
    let pat_id = seed.patterns.items.iter().find(|p| p.name == "RecoverBig").unwrap().id.clone();
    drop(seed);

    let full_key = patterns::file_name_for_test(&pat_id);
    let preview_key = patterns::preview_name(&pat_id);
    let f0_bytes = mem.read(&full_key, MAX_PATTERN_BYTES).unwrap();
    let p0_bytes = mem.read(&preview_key, MAX_PATTERN_BYTES).unwrap();
    let f0_hash = record_hash(&f0_bytes);
    let p0_hash = record_hash(&p0_bytes);

    let fail_flag = std::sync::Arc::new(AtomicBool::new(true));
    let faulty = FailPreviewOnce { inner: mem.clone(), preview_key: preview_key.clone(), fail_preview: fail_flag.clone() };
    let mut s = Session::new();
    let opened = open(Box::new(faulty));
    assert!(opened.warnings.is_empty(), "{:?}", opened.warnings);
    s.attach_preset_store(opened);

    // Replace RecoverBig with new pixels; F1 succeeds, P1 fails once.
    s.execute("file.new", json!({"width": 256, "height": 256})).unwrap();
    crate::tests::fill_active(&mut s, None, "#ff0000");
    s.execute("edit.definePattern", json!({"name": "tmp"})).unwrap();
    let mut replacement = s.patterns.items.pop().unwrap();
    replacement.id = pat_id.clone();
    replacement.name = "RecoverBig".into();
    s.patterns.upsert(replacement);
    s.sync_preset_store();

    let warnings = s.preset_store_mut().unwrap().take_warnings();
    assert!(
        warnings.iter().any(|w| w.contains("injected transient preview write failure")),
        "first sync must report the transient preview failure: {warnings:?}"
    );
    assert_ne!(mem.read(&full_key, MAX_PATTERN_BYTES).unwrap(), f0_bytes, "full file F1 should have landed");
    assert!(mem.read(&preview_key, MAX_PATTERN_BYTES).is_err(), "stale preview P0 must be removed after F1 landed and P1 failed");

    // Transient fault has cleared; retrying sync must recover cleanly without reporting Stale.
    s.sync_preset_store();
    let retry_warnings = s.preset_store_mut().unwrap().take_warnings();
    assert!(retry_warnings.is_empty(), "retry after transient fault clears must succeed cleanly: {retry_warnings:?}");
    let p1_bytes = mem.read(&preview_key, MAX_PATTERN_BYTES).expect("retry must publish preview P1");
    assert_ne!(p1_bytes, p0_bytes, "published preview must be P1, not stale P0");

    // Also verify direct batch CAS recovery on MemBackend and DirBackend when F1 already landed
    // beside P0 (e.g. caller still holds (F0, P0) expectations), while rejecting concurrent P2.
    let f1_bytes = b"f1-target".as_slice();
    let p1_target = b"p1-target".as_slice();
    let f0_raw = b"f0-base".as_slice();
    let p0_raw = b"p0-base".as_slice();
    let writes = [
        CasWrite { name: &full_key, expected: Some(record_hash(f0_raw)), max_read: MAX_PATTERN_BYTES, bytes: f1_bytes },
        CasWrite { name: &preview_key, expected: Some(record_hash(p0_raw)), max_read: MAX_PATTERN_BYTES, bytes: p1_target },
    ];

    let mem2 = MemBackend::default();
    mem2.write(&full_key, f1_bytes).unwrap();
    mem2.write(&preview_key, p0_raw).unwrap();
    assert_eq!(mem2.compare_and_swap_batch(&writes), Ok(()));
    assert_eq!(mem2.read(&preview_key, MAX_PATTERN_BYTES).unwrap(), p1_target);

    // If another session modified preview to P2, retry must still return Stale.
    mem2.write(&full_key, f1_bytes).unwrap();
    mem2.write(&preview_key, b"p2-concurrent").unwrap();
    assert_eq!(mem2.compare_and_swap_batch(&writes), Err(CasError::Stale(None)));

    let dir = TempDir::new("partial-batch-recovery");
    let dir_backend = DirBackend::new(&dir.0);
    dir_backend.write(&full_key, f1_bytes).unwrap();
    dir_backend.write(&preview_key, p0_raw).unwrap();
    assert_eq!(dir_backend.compare_and_swap_batch(&writes), Ok(()));
    assert_eq!(dir_backend.read(&preview_key, MAX_PATTERN_BYTES).unwrap(), p1_target);

    dir_backend.write(&full_key, f1_bytes).unwrap();
    dir_backend.write(&preview_key, b"p2-concurrent").unwrap();
    assert_eq!(dir_backend.compare_and_swap_batch(&writes), Err(CasError::Stale(None)));
    let _ = (f0_hash, p0_hash);
}

#[test]
fn reload_presets_from_backend_group_addition_preserves_remote_reorder() {
    let mem = MemBackend::default();
    let (mut seed, _) = mem_session(&mem);
    {
        let list = std::sync::Arc::make_mut(&mut *seed.tools.presets);
        list.push(sampled("BrushA", "GrpA", tip8(8, 8, 1)));
        list.push(sampled("BrushB", "GrpB", tip8(8, 8, 2)));
    }
    seed.brush_presets_changed();
    seed.sync_preset_store();
    drop(seed);

    let (mut remote, _) = mem_session(&mem);
    let (mut local, _) = mem_session(&mem);

    // Remote reorders [GrpA, GrpB] -> [GrpB, GrpA] and adds GrpR -> [GrpB, GrpA, GrpR].
    {
        let list = std::sync::Arc::make_mut(&mut *remote.tools.presets);
        let pos_a = list.iter().position(|p| p.name == "BrushA").unwrap();
        let pos_b = list.iter().position(|p| p.name == "BrushB").unwrap();
        list.swap(pos_a, pos_b);
        list.push(sampled("BrushR", "GrpR", tip8(8, 8, 3)));
    }
    remote.brush_presets_changed();
    remote.sync_preset_store();

    // Local adds GrpC without reordering GrpA/GrpB -> [GrpA, GrpB, GrpC], then reloads.
    {
        let list = std::sync::Arc::make_mut(&mut *local.tools.presets);
        list.push(sampled("BrushC", "GrpC", tip8(8, 8, 4)));
    }
    local.brush_presets_changed();
    let opened = open(Box::new(mem.clone()));
    let _ = local.reload_presets_from_backend(opened);

    let user_groups: Vec<&str> = local.tools.presets.iter().filter(|p| !p.builtin).map(|p| p.group.as_str()).collect();
    assert_eq!(
        user_groups,
        vec!["GrpB", "GrpA", "GrpR", "GrpC"],
        "adding GrpC locally must not be classified as a reorder or overwrite remote [GrpB, GrpA, GrpR]"
    );

    // Also verify inserting a new group between existing groups preserves its insertion anchor.
    let mem2 = MemBackend::default();
    let (mut seed2, _) = mem_session(&mem2);
    {
        let list = std::sync::Arc::make_mut(&mut *seed2.tools.presets);
        list.push(sampled("BrushA", "GrpA", tip8(8, 8, 1)));
        list.push(sampled("BrushB", "GrpB", tip8(8, 8, 2)));
    }
    seed2.brush_presets_changed();
    seed2.sync_preset_store();
    drop(seed2);

    let (mut local2, _) = mem_session(&mem2);
    {
        let list = std::sync::Arc::make_mut(&mut *local2.tools.presets);
        let pos_b = list.iter().position(|p| p.name == "BrushB").unwrap();
        list.insert(pos_b, sampled("BrushC", "GrpC", tip8(8, 8, 4)));
    }
    local2.brush_presets_changed();
    let opened2 = open(Box::new(mem2.clone()));
    let _ = local2.reload_presets_from_backend(opened2);

    let user_groups2: Vec<&str> = local2.tools.presets.iter().filter(|p| !p.builtin).map(|p| p.group.as_str()).collect();
    assert_eq!(user_groups2, vec!["GrpA", "GrpC", "GrpB"], "inserting GrpC between GrpA and GrpB must preserve its insertion position on reload");
}

#[test]
fn pattern_metadata_only_rename_rejects_after_remote_asset_replacement() {
    let mem = MemBackend::default();
    let (mut seed, _) = mem_session(&mem);
    define_pattern(&mut seed, "OrigP", "#101010", 8);
    let pat_id = seed.patterns.items.iter().find(|p| p.name == "OrigP").unwrap().id.clone();
    drop(seed);

    let (mut tab_a, _) = mem_session(&mem);
    let (mut tab_b1, _) = mem_session(&mem);
    let (mut tab_b2, _) = mem_session(&mem);

    // Tab A replaces P with a width-16 asset and commits the updated index.
    tab_a.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    crate::tests::fill_active(&mut tab_a, None, "#ff0000");
    tab_a.execute("edit.definePattern", json!({"name": "tmp"})).unwrap();
    let mut pat_a = tab_a.patterns.items.pop().unwrap();
    pat_a.id = pat_id.clone();
    pat_a.name = "OrigP".into();
    tab_a.patterns.upsert(pat_a);
    tab_a.sync_preset_store();

    // Case 1: Tab B1 renames P in-place (pixels_rev unchanged skip path) and syncs.
    tab_b1.patterns.items.iter_mut().find(|p| p.id == pat_id).unwrap().name = "LocalRename1".into();
    tab_b1.sync_preset_store();
    let w1 = tab_b1.preset_store_mut().unwrap().take_warnings();
    assert!(w1.iter().any(|w| w.contains("changed concurrently")), "in-place rename after remote asset replacement must be rejected: {w1:?}");
    let idx1 = patterns::parse_index(&mem.read(PATTERNS_FILE, patterns::MAX_PATTERN_INDEX_BYTES).unwrap()).unwrap();
    let entry1 = idx1.iter().find(|e| e.id == pat_id).unwrap();
    assert_eq!(entry1.width, 16, "index must not commit stale width 8 alongside remote width-16 asset");
    assert_eq!(entry1.height, 16);

    // Case 2: Tab B2 renames P AND defines a new pattern Q (accepted_generations skip path) and syncs.
    tab_b2.patterns.items.iter_mut().find(|p| p.id == pat_id).unwrap().name = "LocalRename2".into();
    define_pattern(&mut tab_b2, "OtherQ", "#00ff00", 8);
    let w2 = tab_b2.preset_store_mut().unwrap().take_warnings();
    assert!(w2.iter().any(|w| w.contains("changed concurrently")), "rename alongside unrelated pixel change must also reject stale pattern asset: {w2:?}");
    let idx2 = patterns::parse_index(&mem.read(PATTERNS_FILE, patterns::MAX_PATTERN_INDEX_BYTES).unwrap()).unwrap();
    let entry2 = idx2.iter().find(|e| e.id == pat_id).unwrap();
    assert_eq!(entry2.width, 16, "index must still preserve remote width 16 on accepted_generations skip path");
    assert_eq!(entry2.height, 16);
}
