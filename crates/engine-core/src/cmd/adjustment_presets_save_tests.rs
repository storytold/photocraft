//! #27438: own adjustment presets and preset groups. `adjustment.presets.save` keeps the selected adjustment layers as
//! a preset, `adjustment.presets.newGroup` adds a group, `adjustment.presets.rename` and `adjustment.presets.delete`
//! change presets and groups, built-in ones too; the library persists in the preset store.

use photocraft_color::{BlendMode, ColorMode};
use photocraft_doc::{Adjustment, Layer, LayerContent};
use serde_json::{Value, json};

use super::{APPLY, DELETE, LIST, NEW_GROUP, RENAME, SAVE, decode_picture, library, save_refusal, without_preset_store};
use crate::preset_store::{ADJUSTMENT_PRESETS_FILE, MemBackend, PresetStoreExt, open};
use crate::{EngineError, Session};

/// A 32 x 32 RGB document filled with a red.
fn rgb() -> Session {
    let mut s = crate::session();
    new_doc(&mut s, "rgb");
    s
}

fn new_doc(s: &mut Session, mode: &str) {
    s.execute("file.new", json!({"width": 32, "height": 32, "mode": mode, "depth": 8, "background": "backgroundColor", "backgroundColor": [0.8, 0.2, 0.1]}))
        .unwrap();
}

/// Adds an adjustment layer of `kind` and returns its id.
fn add(s: &mut Session, kind: &str, params: Value) -> u64 {
    s.execute(&format!("layer.newAdjustmentLayer.{kind}"), params).unwrap()["layer"].as_u64().unwrap()
}

fn layer(s: &Session, id: u64) -> &Layer {
    s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap()
}

fn adjustment(layer: &Layer) -> &Adjustment {
    match &layer.content {
        LayerContent::Adjustment(adj) => adj,
        other => panic!("not an adjustment layer: {other:?}"),
    }
}

/// The preset ids and names of a group as List reports it, and its groups' ids.
fn listed(s: &mut Session) -> Value {
    s.execute(LIST, json!({})).unwrap()
}

fn group<'a>(list: &'a Value, id: &str) -> Option<&'a Value> {
    fn walk<'a>(groups: &'a Value, id: &str) -> Option<&'a Value> {
        groups.as_array()?.iter().find_map(|group| if group["id"] == id { Some(group) } else { walk(&group["groups"], id) })
    }
    walk(&list["groups"], id)
}

fn preset_ids(group: &Value) -> Vec<String> {
    group["presets"].as_array().unwrap().iter().map(|preset| preset["id"].as_str().unwrap().to_string()).collect()
}

fn preset_names(group: &Value) -> Vec<String> {
    group["presets"].as_array().unwrap().iter().map(|preset| preset["name"].as_str().unwrap().to_string()).collect()
}

fn group_ids(list: &Value) -> Vec<String> {
    list["groups"].as_array().unwrap().iter().map(|group| group["id"].as_str().unwrap().to_string()).collect()
}

/// The history's length and whether the document is dirty.
fn document(s: &Session) -> (usize, bool) {
    let state = s.active().unwrap();
    (state.history.past_len(), state.is_dirty())
}

/// The layers a preset group holds, bottom first.
fn children(s: &Session, group: u64) -> Vec<Layer> {
    layer(s, group).children().unwrap().to_vec()
}

#[test]
fn a_saved_preset_rebuilds_the_same_layers_in_another_document() {
    let mut s = rgb();
    let curves = add(&mut s, "curves", json!({"points": [[0, 0], [70, 100], [255, 255]]}));
    let hue = add(&mut s, "hueSaturation", json!({"saturation": -40, "hue": 12}));
    s.execute("layer.setProps", json!({"blend": "multiply"})).unwrap();
    let filter = add(&mut s, "photoFilter", json!({"filter": "cooling80", "density": 45}));
    let made = s.execute(SAVE, json!({"name": "Mine", "layers": [curves, hue, filter]})).unwrap();
    let id = made["id"].as_str().unwrap().to_string();
    let source: Vec<(Adjustment, BlendMode)> = [curves, hue, filter].iter().map(|id| (adjustment(layer(&s, *id)).clone(), layer(&s, *id).blend)).collect();
    assert_eq!(source[1].1, BlendMode::Multiply);

    // Another document: the same kinds, settings, order and blend modes, in one History state named by the preset.
    new_doc(&mut s, "rgb");
    let out = s.execute(APPLY, json!({ "preset": id })).unwrap();
    let applied = children(&s, out["group"].as_u64().unwrap());
    let rebuilt: Vec<(Adjustment, BlendMode)> = applied.iter().map(|layer| (adjustment(layer).clone(), layer.blend)).collect();
    assert_eq!(rebuilt, source);
    assert_eq!(s.active().unwrap().history.entries().last().map(String::as_str), Some("Applied Preset Tone - Mine"));
    assert!(applied.iter().all(|layer| layer.mask.is_some() && (layer.opacity - 1.0).abs() < 1e-6), "each layer under a white mask at 100 %");
}

/// Every kind of adjustment layer PhotoCraft makes comes back from a saved preset as it was.
#[test]
fn every_adjustment_kind_survives_save_and_apply() {
    let kinds: [(&str, Value); 24] = [
        ("brightnessContrast", json!({"brightness": 20, "contrast": -10})),
        ("light", json!({"exposure": 0.5, "shadows": 20})),
        ("levels", json!({"inBlack": 10, "inWhite": 240, "gamma": 1.2})),
        ("curves", json!({"points": [[0, 0], [128, 150], [255, 255]]})),
        ("exposure", json!({"exposure": 0.4, "gamma": 1.1})),
        ("vibrance", json!({"vibrance": 30})),
        ("hueSaturation", json!({"hue": 20, "saturation": 10})),
        ("colorBalance", json!({"midtones": [10, -5, 5]})),
        ("blackWhite", json!({"reds": 50})),
        // Colours that are no whole bytes: the default tint, a colour and gradient stops given as numbers.
        ("blackWhite", json!({"tint": true})),
        ("photoFilter", json!({"filter": "warming85", "density": 40})),
        ("photoFilter", json!({"color": [0.3, 0.55, 0.9], "density": 40})),
        ("channelMixer", json!({"red": [80, 20, 0, 0]})),
        ("posterize", json!({"levels": 6})),
        ("threshold", json!({"level": 100})),
        ("gradientMap", json!({})),
        ("gradientMap", json!({"stops": [[0, [0.1, 0.33, 0.7]], [1, [0.95, 0.9, 0.52]]]})),
        ("selectiveColor", json!({})),
        ("colorLookup", json!({"lut": "warm", "interpolation": "tetrahedral"})),
        ("colorLookup", json!({"data": "LUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n", "fileName": "mine.cube"})),
        ("clarityDehaze", json!({})),
        ("grain", json!({})),
        ("rawDevelop", json!({})),
        ("invert", json!({})),
    ];
    let mut s = rgb();
    let mut failed = Vec::new();
    for (kind, params) in kinds {
        new_doc(&mut s, "rgb");
        let id = add(&mut s, kind, params);
        let source = adjustment(layer(&s, id)).clone();
        let made = match s.execute(SAVE, json!({"name": kind, "layers": [id]})) {
            Ok(made) => made,
            Err(e) => {
                failed.push(format!("{kind}: save: {e}"));
                continue;
            }
        };
        new_doc(&mut s, "rgb");
        let out = s.execute(APPLY, json!({"preset": made["id"]})).unwrap();
        let applied = children(&s, out["group"].as_u64().unwrap());
        if applied.len() != 1 || *adjustment(&applied[0]) != source {
            failed.push(format!("{kind}: applied as {:?}", applied.iter().map(adjustment).collect::<Vec<_>>()));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn only_adjustment_layers_are_saved_and_a_preset_group_saves_its_children() {
    let mut s = rgb();
    let pixels = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    let levels = add(&mut s, "levels", json!({"inBlack": 20}));
    let vibrance = add(&mut s, "vibrance", json!({"vibrance": 10}));
    let made = s.execute(SAVE, json!({"name": "Two", "layers": [pixels, levels, vibrance]})).unwrap();
    let list = listed(&mut s);
    let saved = &group(&list, "tone").unwrap()["presets"][0];
    assert_eq!(saved["id"], made["id"]);
    let kinds: Vec<&str> = saved["layers"].as_array().unwrap().iter().map(|layer| layer["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["levels", "vibrance"], "the pixel layer is left out, the order is bottom first");

    // The group a preset added, selected: its adjustment layers.
    let out = s.execute(APPLY, json!({"preset": "tone.matteFade"})).unwrap();
    assert_eq!(s.active().unwrap().active_layer.map(|id| id.0), out["group"].as_u64());
    let made = s.execute(SAVE, json!({"name": "From the group"})).unwrap();
    let list = listed(&mut s);
    let saved = group(&list, "tone").unwrap()["presets"].as_array().unwrap().iter().find(|preset| preset["id"] == made["id"]).unwrap().clone();
    let kinds: Vec<&str> = saved["layers"].as_array().unwrap().iter().map(|layer| layer["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["levels", "hueSaturation"]);

    // Nothing adjustment-like: refused, the library unchanged.
    s.execute("layer.select", json!({ "layer": pixels })).unwrap();
    let before = listed(&mut s);
    assert!(matches!(s.execute(SAVE, json!({"name": "None"})), Err(EngineError::BadParams { .. })));
    assert_eq!(listed(&mut s), before);
}

#[test]
fn a_new_preset_goes_first_in_its_group_and_a_new_group_goes_inside_its_parent() {
    let mut s = rgb();
    let curves = add(&mut s, "curves", json!({}));
    let first = s.execute(SAVE, json!({"name": "First", "group": "color", "layers": [curves]})).unwrap();
    assert_eq!(first["group"], "color");
    let list = listed(&mut s);
    assert_eq!(preset_ids(group(&list, "color").unwrap())[0], first["id"].as_str().unwrap(), "first in the group named");

    // A group in a group, after the parent's presets; a group in that one.
    let outer = s.execute(NEW_GROUP, json!({"name": "Mine", "parent": "color"})).unwrap()["id"].as_str().unwrap().to_string();
    let inner = s.execute(NEW_GROUP, json!({"name": "Deeper", "parent": outer})).unwrap()["id"].as_str().unwrap().to_string();
    let list = listed(&mut s);
    let color = group(&list, "color").unwrap();
    assert_eq!(color["groups"][0]["id"], outer.as_str());
    assert_eq!(color["groups"][0]["groups"][0]["id"], inner.as_str());
    assert_eq!(preset_ids(&color["groups"][0]), Vec::<String>::new(), "a new group is empty");
    let into = s.execute(SAVE, json!({"name": "Nested", "group": inner, "layers": [curves]})).unwrap();
    assert_eq!(preset_ids(group(&listed(&mut s), &inner).unwrap()), [into["id"].as_str().unwrap()]);

    // No group named: the first group's first tile, and a new group last at the top level.
    let top = s.execute(SAVE, json!({"name": "Top", "layers": [curves]})).unwrap();
    assert_eq!(top["group"], "tone");
    assert_eq!(preset_ids(group(&listed(&mut s), "tone").unwrap())[0], top["id"].as_str().unwrap());
    let last = s.execute(NEW_GROUP, json!({"name": "Last"})).unwrap();
    assert_eq!(group_ids(&listed(&mut s)).last().map(String::as_str), last["id"].as_str());
}

#[test]
fn the_picture_is_the_current_image() {
    let mut s = rgb();
    let curves = add(&mut s, "curves", json!({}));
    let made = s.execute(SAVE, json!({"name": "Red", "layers": [curves]})).unwrap();
    let library = library(&s);
    let (_, preset) = library.preset(made["id"].as_str().unwrap()).unwrap();
    let (width, height, rgba) = decode_picture(preset.picture().unwrap()).unwrap();
    assert_eq!((width, height), (32, 32), "a document smaller than the picture keeps its size");
    // The document's red, not the built-in tiles' sample landscape.
    let centre = ((16 * width + 16) * 4) as usize;
    let [r, g, b] = [rgba[centre], rgba[centre + 1], rgba[centre + 2]];
    assert!(r > 180 && g < 80 && b < 60, "{r} {g} {b}");
    assert!(listed(&mut s)["groups"][0]["presets"][0]["hasPicture"].as_bool().unwrap());
}

#[test]
fn rename_and_delete_work_for_own_and_built_in_presets_and_groups() {
    let mut s = rgb();
    // A built-in preset renamed: listed by the new name, and Apply still takes it, named by it.
    assert_eq!(s.execute(RENAME, json!({"id": "tone.openShadows", "name": "Lift"})).unwrap()["name"], "Lift");
    let list = listed(&mut s);
    assert_eq!(preset_names(group(&list, "tone").unwrap())[0], "Lift");
    s.execute(APPLY, json!({"preset": "tone.openShadows"})).unwrap();
    assert_eq!(s.active().unwrap().history.entries().last().map(String::as_str), Some("Applied Preset Tone - Lift"));

    // A built-in group renamed names the groups its presets add.
    s.execute(RENAME, json!({"id": "color", "name": "Colour"})).unwrap();
    s.execute(APPLY, json!({"preset": "color.vivid"})).unwrap();
    assert_eq!(s.active().unwrap().history.entries().last().map(String::as_str), Some("Applied Preset Colour - Vivid"));

    // A built-in preset deleted is gone from the list and from Apply.
    s.execute(DELETE, json!({"id": "tone.punch"})).unwrap();
    assert!(!preset_ids(group(&listed(&mut s), "tone").unwrap()).contains(&"tone.punch".to_string()));
    assert!(matches!(s.execute(APPLY, json!({"preset": "tone.punch"})), Err(EngineError::BadParams { .. })));

    // A built-in group deleted goes with its presets.
    s.execute(DELETE, json!({"id": "stylized"})).unwrap();
    let list = listed(&mut s);
    assert!(group(&list, "stylized").is_none());
    assert!(matches!(s.execute(APPLY, json!({"preset": "stylized.grit"})), Err(EngineError::BadParams { .. })));

    // Own presets and groups, a group with a group and a preset in it.
    let curves = add(&mut s, "curves", json!({}));
    let outer = s.execute(NEW_GROUP, json!({"name": "Outer"})).unwrap()["id"].as_str().unwrap().to_string();
    let inner = s.execute(NEW_GROUP, json!({"name": "Inner", "parent": outer})).unwrap()["id"].as_str().unwrap().to_string();
    let own = s.execute(SAVE, json!({"name": "Own", "group": inner, "layers": [curves]})).unwrap()["id"].as_str().unwrap().to_string();
    s.execute(RENAME, json!({"id": own, "name": "Own 2"})).unwrap();
    s.execute(RENAME, json!({"id": outer, "name": "Outer 2"})).unwrap();
    let list = listed(&mut s);
    assert_eq!(group(&list, &outer).unwrap()["name"], "Outer 2");
    assert_eq!(preset_names(group(&list, &inner).unwrap()), ["Own 2"]);
    s.execute(DELETE, json!({ "id": outer })).unwrap();
    let list = listed(&mut s);
    assert!(group(&list, &outer).is_none() && group(&list, &inner).is_none());
    assert!(matches!(s.execute(APPLY, json!({ "preset": own })), Err(EngineError::BadParams { .. })));
}

#[test]
fn an_empty_name_is_refused_and_duplicate_names_get_distinct_ids() {
    let mut s = rgb();
    let curves = add(&mut s, "curves", json!({}));
    let hue = add(&mut s, "hueSaturation", json!({"saturation": 30}));
    let before = listed(&mut s);
    for name in ["", "   "] {
        for (cmd, params) in
            [(SAVE, json!({"name": name, "layers": [curves]})), (NEW_GROUP, json!({ "name": name })), (RENAME, json!({"id": "tone.openShadows", "name": name}))]
        {
            let Err(EngineError::BadParams { msg, .. }) = s.execute(cmd, params) else { panic!("{cmd} took {name:?}") };
            assert!(msg.contains("name is empty"), "{cmd}: {msg}");
        }
    }
    assert_eq!(listed(&mut s), before, "nothing changed");

    let a = s.execute(SAVE, json!({"name": "Preset 1", "layers": [curves]})).unwrap()["id"].as_str().unwrap().to_string();
    let b = s.execute(SAVE, json!({"name": "Preset 1", "layers": [hue]})).unwrap()["id"].as_str().unwrap().to_string();
    assert_ne!(a, b);
    let list = listed(&mut s);
    assert_eq!(preset_names(group(&list, "tone").unwrap())[..2], ["Preset 1", "Preset 1"]);
    // Apply, rename and delete by id reach the one named.
    let out = s.execute(APPLY, json!({ "preset": a })).unwrap();
    assert!(matches!(adjustment(&children(&s, out["group"].as_u64().unwrap())[0]), Adjustment::Curves { .. }));
    s.execute(RENAME, json!({"id": b, "name": "Second"})).unwrap();
    s.execute(DELETE, json!({ "id": a })).unwrap();
    let list = listed(&mut s);
    let tone = group(&list, "tone").unwrap();
    assert_eq!(preset_ids(tone)[0], b);
    assert_eq!(preset_names(tone)[0], "Second");
    assert!(!preset_ids(tone).contains(&a));
}

/// A session with the in-memory store `mem` attached, and the load warnings.
fn attached(mem: &MemBackend) -> (Session, Vec<String>) {
    let mut s = crate::session();
    let warnings = s.attach_preset_store(open(Box::new(mem.clone())));
    (s, warnings)
}

fn stored(mem: &MemBackend) -> Option<Vec<u8>> {
    mem.files.lock().unwrap().get(ADJUSTMENT_PRESETS_FILE).cloned()
}

#[test]
fn own_presets_survive_reopening_the_store() {
    let mem = MemBackend::default();
    let (mut s, warnings) = attached(&mem);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(stored(&mem).is_none(), "nothing is written before a change");
    new_doc(&mut s, "rgb");
    let curves = add(&mut s, "curves", json!({"points": [[0, 0], [90, 120], [255, 255]]}));
    let mine = s.execute(NEW_GROUP, json!({"name": "Mine", "parent": "tone"})).unwrap()["id"].as_str().unwrap().to_string();
    let own = s.execute(SAVE, json!({"name": "Kept", "group": mine, "layers": [curves]})).unwrap()["id"].as_str().unwrap().to_string();
    s.execute(RENAME, json!({"id": "color.vivid", "name": "Louder"})).unwrap();
    s.execute(DELETE, json!({"id": "monochrome"})).unwrap();
    let before = listed(&mut s);
    assert!(stored(&mem).is_some());

    // A new session on the same store: the same tree, and the preset applies as it did.
    let (mut again, warnings) = attached(&mem);
    assert!(warnings.is_empty(), "{warnings:?}");
    new_doc(&mut again, "rgb");
    new_doc(&mut s, "rgb");
    assert_eq!(listed(&mut again), listed(&mut s));
    assert_eq!(listed(&mut again)["groups"], before["groups"]);
    let out = again.execute(APPLY, json!({ "preset": own })).unwrap();
    assert!(matches!(adjustment(&children(&again, out["group"].as_u64().unwrap())[0]), Adjustment::Curves { .. }));
    let picture = |s: &Session| library(s).preset(&own).and_then(|(_, preset)| preset.picture().cloned());
    assert!(picture(&s).is_some());
    assert_eq!(picture(&again), picture(&s), "the picture comes back as it was saved");
    // Ids are not reused after the reload.
    let next = again.execute(NEW_GROUP, json!({"name": "After"})).unwrap();
    assert_ne!(next["id"].as_str().unwrap(), mine);
}

/// Changes made before the store is attached (the desktop app attaches it after its first frame) are made again on the
/// stored library, and written.
#[test]
fn changes_before_the_store_is_attached_are_kept() {
    let mem = MemBackend::default();
    let (mut s, _) = attached(&mem);
    let stored_group = s.execute(NEW_GROUP, json!({"name": "Stored"})).unwrap()["id"].as_str().unwrap().to_string();

    // A new session edits before its store is attached.
    let mut early = crate::session();
    new_doc(&mut early, "rgb");
    let curves = add(&mut early, "curves", json!({}));
    let early_group = early.execute(NEW_GROUP, json!({"name": "Early"})).unwrap()["id"].as_str().unwrap().to_string();
    let own = early.execute(SAVE, json!({"name": "Early preset", "group": early_group, "layers": [curves]})).unwrap()["id"].as_str().unwrap().to_string();
    early.execute(RENAME, json!({"id": own, "name": "Early preset 2"})).unwrap();
    early.execute(RENAME, json!({"id": "tone.punch", "name": "Early punch"})).unwrap();
    let warnings = early.attach_preset_store(open(Box::new(mem.clone())));
    assert!(warnings.is_empty(), "{warnings:?}");

    let list = listed(&mut early);
    assert!(group_ids(&list).contains(&stored_group), "the stored group is there");
    let made = list["groups"].as_array().unwrap().iter().find(|group| group["name"] == "Early").expect("the early group");
    assert_eq!(preset_names(made), ["Early preset 2"]);
    let tone = group(&list, "tone").unwrap();
    assert!(preset_names(tone).contains(&"Early punch".to_string()));
    // And written: a third session reads them.
    let (mut third, _) = attached(&mem);
    new_doc(&mut third, "rgb");
    assert_eq!(listed(&mut third)["groups"], list["groups"]);
}

#[test]
fn a_damaged_store_file_warns_stays_on_disk_and_is_never_overwritten() {
    let unknown_kind = json!({
        "format": "photocraft-adjustment-presets", "version": 1, "nextId": 3,
        "groups": [{"id": "group.1", "name": "Mine", "presets": [{"id": "own.2", "name": "Odd", "colorMode": "Rgb",
            "layers": [{"kind": "sparkle", "params": {}, "mode": "normal"}]}]}]
    });
    let damaged: [Vec<u8>; 4] = [
        b"{ not json".to_vec(),
        serde_json::to_vec(&json!({"format": "something-else", "version": 1, "nextId": 1, "groups": []})).unwrap(),
        serde_json::to_vec(&unknown_kind).unwrap(),
        vec![b' '; (crate::preset_store::MAX_ADJUSTMENT_PRESETS_BYTES + 1) as usize],
    ];
    for bytes in damaged {
        let mem = MemBackend::default();
        mem.files.lock().unwrap().insert(ADJUSTMENT_PRESETS_FILE.into(), bytes.clone());
        let (mut s, warnings) = attached(&mem);
        assert!(warnings.iter().any(|w| w.contains(ADJUSTMENT_PRESETS_FILE)), "{warnings:?}");
        assert!(s.preset_store().unwrap().adjustment_presets_load_failed());
        // The built-ins show.
        assert_eq!(group_ids(&listed(&mut s)), ["tone", "color", "monochrome", "stylized"]);
        // Edits work for the session, warn once, and never write the file.
        s.execute(NEW_GROUP, json!({"name": "Mine"})).unwrap();
        s.execute(RENAME, json!({"id": "tone", "name": "T"})).unwrap();
        let warned = s.preset_store_mut().unwrap().take_warnings();
        assert_eq!(warned.iter().filter(|w| w.contains("Couldn't save adjustment presets")).count(), 1, "{warned:?}");
        assert_eq!(stored(&mem).as_deref(), Some(bytes.as_slice()), "the file is left as it was");
        assert_eq!(group(&listed(&mut s), "tone").unwrap()["name"], "T");
    }
}

#[test]
fn the_commands_run_without_a_gui_and_add_no_history() {
    let mut s = rgb();
    let curves = add(&mut s, "curves", json!({}));
    let before = document(&s);
    let own = s.execute(SAVE, json!({"name": "A", "layers": [curves]})).unwrap()["id"].as_str().unwrap().to_string();
    let g = s.execute(NEW_GROUP, json!({"name": "G"})).unwrap()["id"].as_str().unwrap().to_string();
    s.execute(RENAME, json!({"id": own, "name": "B"})).unwrap();
    s.execute(DELETE, json!({ "id": g })).unwrap();
    assert_eq!(document(&s), before, "no History state, the document not changed");
    assert!(s.preset_store().is_none(), "no store: the library is kept in the session");
    assert_eq!(preset_names(group_of(&listed(&mut s), "tone"))[0], "B");

    // New Group, Rename and Delete need no document.
    let mut empty = crate::session();
    let g = empty.execute(NEW_GROUP, json!({"name": "G"})).unwrap()["id"].as_str().unwrap().to_string();
    empty.execute(RENAME, json!({"id": g, "name": "H"})).unwrap();
    empty.execute(DELETE, json!({ "id": g })).unwrap();
    assert!(matches!(empty.execute(SAVE, json!({"name": "X"})), Err(EngineError::Disabled(..))));
    for id in [SAVE, NEW_GROUP, RENAME, DELETE] {
        assert!(!crate::commands::find(id).unwrap().journal, "{id} is not recorded as a document step");
    }
}

fn group_of<'a>(list: &'a Value, id: &str) -> &'a Value {
    group(list, id).unwrap()
}

#[test]
fn save_group_rename_delete_refuse_bad_params() {
    let mut s = rgb();
    let curves = add(&mut s, "curves", json!({}));
    let own_group = s.execute(NEW_GROUP, json!({"name": "G"})).unwrap()["id"].as_str().unwrap().to_string();
    let before = listed(&mut s);
    let long = "x".repeat(256);
    let cases = [
        (SAVE, json!({})),
        (SAVE, json!({"name": 3, "layers": [curves]})),
        (SAVE, json!({"name": long, "layers": [curves]})),
        (SAVE, json!({"name": "A", "group": "nope", "layers": [curves]})),
        (SAVE, json!({"name": "A", "group": "tone.openShadows", "layers": [curves]})),
        (SAVE, json!({"name": "A", "group": 5, "layers": [curves]})),
        (SAVE, json!({"name": "A", "layers": "all"})),
        (SAVE, json!({"name": "A", "layers": [-1]})),
        (SAVE, json!({"name": "A", "layers": [999_999]})),
        (NEW_GROUP, json!({})),
        (NEW_GROUP, json!({"name": "A", "parent": "tone.openShadows"})),
        (NEW_GROUP, json!({"name": "A", "parent": "nope"})),
        (RENAME, json!({"name": "A"})),
        (RENAME, json!({"id": "nope", "name": "A"})),
        (RENAME, json!({"id": own_group})),
        (DELETE, json!({})),
        (DELETE, json!({"id": "nope"})),
        (DELETE, json!({"id": [1]})),
    ];
    for (cmd, params) in cases {
        assert!(s.execute(cmd, params.clone()).is_err(), "{cmd} {params}");
    }
    for cmd in [SAVE, NEW_GROUP, RENAME, DELETE] {
        assert!(s.execute(cmd, json!([1, 2])).is_err(), "{cmd}: params not an object");
        assert!(s.execute(cmd, Value::Null).is_err(), "{cmd}: no params");
    }
    assert_eq!(listed(&mut s), before, "nothing changed");

    // Groups nest at most MAX_GROUP_DEPTH deep.
    let mut parent = own_group;
    for _ in 1..super::MAX_GROUP_DEPTH {
        parent = s.execute(NEW_GROUP, json!({"name": "D", "parent": parent})).unwrap()["id"].as_str().unwrap().to_string();
    }
    assert!(matches!(s.execute(NEW_GROUP, json!({"name": "Too deep", "parent": parent})), Err(EngineError::BadParams { .. })));
}

/// An own preset saved from a CMYK document with per-channel settings is written for CMYK: RGB refuses it, and says so.
#[test]
fn an_own_presets_channel_settings_are_written_for_its_documents_mode() {
    let mut s = crate::session();
    new_doc(&mut s, "cmyk");
    let curves = add(&mut s, "curves", json!({"points": [[0, 0], [100, 140], [255, 255]]}));
    let own = s.execute(SAVE, json!({"name": "Inks", "layers": [curves]})).unwrap()["id"].as_str().unwrap().to_string();
    assert!(s.execute(APPLY, json!({ "preset": own })).is_ok(), "CMYK takes it");
    new_doc(&mut s, "rgb");
    let Err(EngineError::Disabled(_, reason)) = s.execute(APPLY, json!({ "preset": own })) else { panic!("RGB took a CMYK curve") };
    assert!(reason.contains("written for CMYK documents"), "{reason}");
}

/// A store whose writes of the presets file fail while `fail` is set.
#[derive(Clone, Default)]
struct FlakyWrites {
    mem: MemBackend,
    fail: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl crate::preset_store::PresetBackend for FlakyWrites {
    fn list(&self) -> Result<Vec<(String, u64)>, String> {
        self.mem.list()
    }
    fn read(&self, name: &str, max: u64) -> Result<Vec<u8>, String> {
        self.mem.read(name, max)
    }
    fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        if name == ADJUSTMENT_PRESETS_FILE && self.fail.load(std::sync::atomic::Ordering::SeqCst) {
            return Err("disk full".into());
        }
        self.mem.write(name, bytes)
    }
    fn remove(&self, name: &str) -> Result<(), String> {
        self.mem.remove(name)
    }
}

#[test]
fn a_failed_write_is_tried_again_at_the_next_command() {
    let flaky = FlakyWrites::default();
    let mut s = crate::session();
    s.attach_preset_store(open(Box::new(flaky.clone())));
    flaky.fail.store(true, std::sync::atomic::Ordering::SeqCst);
    s.execute(NEW_GROUP, json!({"name": "Kept"})).unwrap();
    assert!(stored(&flaky.mem).is_none(), "the write failed");
    s.execute(LIST, json!({})).unwrap();
    let warned = s.preset_store_mut().unwrap().take_warnings();
    assert_eq!(warned.iter().filter(|w| w.starts_with("Couldn't save adjustment presets")).count(), 1, "warned once, not at each try: {warned:?}");
    flaky.fail.store(false, std::sync::atomic::Ordering::SeqCst);
    // Any command, not a library change.
    s.execute(LIST, json!({})).unwrap();
    let file: Value = serde_json::from_slice(&stored(&flaky.mem).expect("written at the next command")).unwrap();
    assert!(file["groups"].as_array().unwrap().iter().any(|group| group["name"] == "Kept"));
}

#[test]
fn changes_past_the_pending_limit_are_refused_not_lost() {
    let mut s = crate::session();
    for n in 0..super::library::MAX_PENDING {
        s.execute(RENAME, json!({"id": "tone", "name": format!("Tone {n}")})).unwrap();
    }
    let refused = s.execute(RENAME, json!({"id": "tone", "name": "One too many"}));
    assert!(matches!(refused, Err(EngineError::BadParams { .. })), "{refused:?}");
    assert_eq!(library(&s).group("tone").unwrap().name, format!("Tone {}", super::library::MAX_PENDING - 1), "the library is unchanged");
}

#[test]
fn a_change_whose_entry_could_not_be_made_again_is_dropped_not_made_to_another() {
    // A stored library at its limit, with an own `group.1`.
    let mut deleted = Vec::new();
    for group in &super::AdjustmentLibrary::default().groups {
        deleted.push(group.id.clone());
        deleted.extend(group.presets.iter().map(|preset| preset.id.clone()));
    }
    let groups: Vec<Value> =
        (1..=super::library::MAX_ENTRIES).map(|n| json!({"id": format!("group.{n}"), "name": format!("Stored {n}"), "presets": [], "groups": []})).collect();
    let file = json!({"format": "photocraft-adjustment-presets", "version": 1, "nextId": 1, "deletedBuiltins": deleted, "groups": groups});
    let mem = MemBackend::default();
    mem.files.lock().unwrap().insert(ADJUSTMENT_PRESETS_FILE.into(), serde_json::to_vec(&file).unwrap());

    // Before attaching, a session makes its own `group.1` and renames it. The New Group can't be made again on the
    // full stored library, so the rename must not reach the stored `group.1`.
    let mut early = crate::session();
    let early_group = early.execute(NEW_GROUP, json!({"name": "Early"})).unwrap()["id"].as_str().unwrap().to_string();
    assert_eq!(early_group, "group.1", "the same id as a stored group");
    early.execute(RENAME, json!({"id": early_group, "name": "Renamed early"})).unwrap();
    let warnings = early.attach_preset_store(open(Box::new(mem.clone())));
    assert_eq!(library(&early).group("group.1").unwrap().name, "Stored 1", "the stored group keeps its name");
    // The two changes were accepted before, so losing them is said.
    assert!(warnings.iter().any(|w| w.starts_with("adjustment presets: 2 of the changes")), "{warnings:?}");
}

#[test]
fn a_group_a_save_made_before_attaching_is_followed_to_where_the_preset_went() {
    let mem = MemBackend::default();
    let (mut first, _) = attached(&mem);
    first.execute(NEW_GROUP, json!({"name": "Stored"})).unwrap();

    // With every group deleted, a Save makes a group for its preset; the rename of that group lands on the group the
    // preset goes into on the stored library.
    let mut early = crate::session();
    new_doc(&mut early, "rgb");
    let curves = add(&mut early, "curves", json!({}));
    for id in group_ids(&listed(&mut early)) {
        early.execute(DELETE, json!({"id": id})).unwrap();
    }
    let saved = early.execute(SAVE, json!({"name": "Early", "layers": [curves]})).unwrap();
    let made_group = saved["group"].as_str().unwrap().to_string();
    early.execute(RENAME, json!({"id": made_group, "name": "Where it went"})).unwrap();
    early.attach_preset_store(open(Box::new(mem.clone())));
    let list = listed(&mut early);
    let holder = list["groups"].as_array().unwrap().iter().find(|group| preset_names(group).contains(&"Early".to_string()));
    assert_eq!(holder.map(|group| group["name"].clone()), Some(json!("Where it went")));
}

#[test]
fn a_stored_file_never_hands_out_an_id_in_use_nor_grows_past_the_limit() {
    // A counter behind the ids the file holds.
    let behind = json!({
        "format": "photocraft-adjustment-presets", "version": 1, "nextId": 1,
        "groups": [{"id": "group.7", "name": "Mine", "presets": [], "groups": []}]
    });
    let mut library = super::decode_file(&serde_json::to_vec(&behind).unwrap()).unwrap();
    let mut s = crate::session();
    std::mem::swap(super::library_mut(&mut s), &mut library);
    let id = s.execute(NEW_GROUP, json!({"name": "New"})).unwrap()["id"].as_str().unwrap().to_string();
    assert_eq!(id, "group.8");

    // Own groups up to the limit, with the built-ins still to add: refused whole.
    let groups: Vec<Value> = (1..=super::library::MAX_ENTRIES).map(|n| json!({"id": format!("group.{n}"), "name": "G", "presets": [], "groups": []})).collect();
    let full = json!({"format": "photocraft-adjustment-presets", "version": 1, "nextId": 1, "groups": groups});
    let refused = super::decode_file(&serde_json::to_vec(&full).unwrap());
    assert!(refused.is_err_and(|e| e.contains("presets and groups")));
}

#[test]
fn a_picture_that_claims_a_huge_size_is_refused_before_decoding() {
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    png.extend_from_slice(&100_000u32.to_be_bytes());
    png.extend_from_slice(&100_000u32.to_be_bytes());
    png.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    assert!(decode_picture(&png).is_none());
    assert!(decode_picture(b"").is_none());
    assert!(decode_picture(b"\x89PNG\r\n\x1a\n").is_none());
}

#[test]
fn layers_named_out_of_order_are_saved_bottom_first() {
    let mut s = rgb();
    let curves = add(&mut s, "curves", json!({"points": [[0, 0], [70, 100], [255, 255]]}));
    let hue = add(&mut s, "hueSaturation", json!({"saturation": -40}));
    let id = s.execute(SAVE, json!({"name": "Order", "layers": [hue, curves]})).unwrap()["id"].as_str().unwrap().to_string();
    let (_, preset) = library(&s).preset(&id).unwrap();
    let super::Body::Own { steps, .. } = &preset.body else { panic!("an own preset") };
    assert_eq!(steps.iter().map(|step| step.kind.as_str()).collect::<Vec<_>>(), ["curves", "hueSaturation"]);
}

/// An own preset may hold one kind twice: applied where no layer has that kind's name, each layer gets its own name.
#[test]
fn two_layers_of_one_kind_get_their_own_names() {
    let mut s = rgb();
    let first = add(&mut s, "curves", json!({"points": [[0, 0], [70, 100], [255, 255]]}));
    let second = add(&mut s, "curves", json!({"points": [[0, 0], [180, 150], [255, 255]]}));
    let made = s.execute(SAVE, json!({"name": "Two curves", "layers": [first, second]})).unwrap();
    new_doc(&mut s, "rgb");
    let out = s.execute(APPLY, json!({"preset": made["id"]})).unwrap();
    let names: Vec<String> = children(&s, out["group"].as_u64().unwrap()).iter().map(|layer| layer.name.clone()).collect();
    assert_eq!(names.len(), 2);
    assert_ne!(names[0], names[1], "{names:?}");
}

/// A layer hidden inside a saved group is left out, as the picture shows the look without it.
#[test]
fn a_layer_hidden_inside_a_saved_group_is_left_out() {
    let mut s = rgb();
    let out = s.execute(APPLY, json!({"preset": "tone.punch"})).unwrap();
    let hidden = out["layers"][0].as_u64().unwrap();
    s.execute("layer.setProps", json!({"layer": hidden, "visible": false})).unwrap();
    let made = s.execute(SAVE, json!({"name": "Shown only", "layers": [out["group"]]})).unwrap();
    new_doc(&mut s, "rgb");
    let applied = s.execute(APPLY, json!({"preset": made["id"]})).unwrap();
    assert_eq!(children(&s, applied["group"].as_u64().unwrap()).len(), 1);
}

/// An untouched Curves layer sets nothing per channel, so its preset is not tied to the mode it was saved in.
#[test]
fn an_untouched_curves_layer_does_not_tie_a_preset_to_its_mode() {
    let mut s = rgb();
    let curves = add(&mut s, "curves", json!({}));
    let made = s.execute(SAVE, json!({"name": "Plain", "layers": [curves]})).unwrap();
    new_doc(&mut s, "cmyk");
    let applied = s.execute(APPLY, json!({"preset": made["id"]}));
    assert!(applied.is_ok(), "{applied:?}");
}

/// A session that attaches no preset store (the headless one) keeps its changes for the session, past the number kept
/// for a store that is loading.
#[test]
fn a_session_without_a_store_takes_every_change() {
    let mut s = crate::session();
    super::without_preset_store(&mut s);
    for n in 0..=super::library::MAX_PENDING {
        s.execute(RENAME, json!({"id": "tone", "name": format!("Tone {n}")})).unwrap();
    }
    assert_eq!(library(&s).group("tone").unwrap().name, format!("Tone {}", super::library::MAX_PENDING));
}

/// The panel asks before it opens the name dialog: a layer whose settings would not come back the same is named then,
/// and Save refuses it the same.
#[test]
fn save_refusal_names_a_layer_whose_settings_do_not_come_back_before_a_name_is_asked() {
    let mut s = rgb();
    let id = add(&mut s, "brightnessContrast", json!({}));
    assert_eq!(save_refusal(&s), None);
    let doc_id = s.active().unwrap().doc.id;
    let doc = std::sync::Arc::make_mut(s.document_mut(doc_id).unwrap().doc_mut());
    match &mut doc.layer_mut(photocraft_doc::LayerId(id)).unwrap().content {
        LayerContent::Adjustment(Adjustment::BrightnessContrast { brightness, .. }) => *brightness = 9999.0,
        other => panic!("{other:?}"),
    }
    let reason = save_refusal(&s).expect("the layer is refused");
    assert!(reason.contains("can't be kept in a preset"), "{reason}");
    assert!(matches!(s.execute(SAVE, json!({"name": "Mine"})), Err(EngineError::BadParams { .. })));
}

#[test]
fn list_leaves_a_colour_lookup_table_out_and_says_its_size() {
    let mut s = rgb();
    let lut = "LUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n";
    add(&mut s, "colorLookup", json!({"data": lut, "fileName": "mine.cube"}));
    let made = s.execute(SAVE, json!({"name": "Lookup"})).unwrap();
    let list = listed(&mut s);
    let groups = list["groups"].as_array().unwrap();
    let params = groups
        .iter()
        .flat_map(|g| g["presets"].as_array().unwrap())
        .find(|p| p["id"] == made["id"])
        .map(|p| p["layers"][0]["params"].clone())
        .expect("the saved preset is listed");
    assert!(params.get("data").is_none(), "the table is not in the list: {params}");
    assert!(params["dataBytes"].as_u64().unwrap() > 0);
    // Applying it still uses the table it kept.
    s.execute(APPLY, json!({"preset": made["id"]})).unwrap();
}

/// A layer hidden by the user is left out of a preset wherever it stands: the picture is the image without it.
#[test]
fn a_hidden_layer_selected_directly_is_not_saved() {
    let mut s = rgb();
    let curves = add(&mut s, "curves", json!({"points": [[0, 0], [70, 100], [255, 255]]}));
    assert_eq!(save_refusal(&s), None);
    assert!(super::savable(&s));
    s.execute("layer.setProps", json!({"layer": curves, "visible": false})).unwrap();
    assert!(!super::savable(&s), "a hidden adjustment is nothing to keep");
    assert!(matches!(s.execute(SAVE, json!({"name": "Hidden"})), Err(EngineError::BadParams { .. })));
}

/// Imported files may hold a Photo Filter density with more digits than the panel writes.
#[test]
fn a_photo_filter_density_with_more_digits_than_the_panel_writes_is_saved_as_it_is() {
    let mut s = rgb();
    let filter = add(&mut s, "photoFilter", json!({"filter": "warming85"}));
    let doc_id = s.active().unwrap().doc.id;
    let doc = std::sync::Arc::make_mut(s.document_mut(doc_id).unwrap().doc_mut());
    if let LayerContent::Adjustment(Adjustment::PhotoFilter { density, .. }) = &mut doc.layer_mut(photocraft_doc::LayerId(filter)).unwrap().content {
        *density = 0.333_33;
    }
    let source = adjustment(layer(&s, filter)).clone();
    let made = s.execute(SAVE, json!({"name": "Exact", "layers": [filter]})).expect("saved");
    new_doc(&mut s, "rgb");
    let applied = s.execute(APPLY, json!({"preset": made["id"]})).unwrap();
    assert_eq!(adjustment(&children(&s, applied["group"].as_u64().unwrap())[0]), &source);
}

/// A store's load makes the ids made before it anew, and says where each went; a session with no store never does.
#[test]
fn a_store_load_counts_as_a_new_generation_and_says_where_an_early_group_went() {
    let mem = MemBackend::default();
    let (mut s, _) = attached(&mem);
    s.execute(NEW_GROUP, json!({"name": "Stored"})).unwrap();

    let mut early = crate::session();
    let before = library(&early).generation();
    let early_group = early.execute(NEW_GROUP, json!({"name": "Early"})).unwrap()["id"].as_str().unwrap().to_string();
    early.attach_preset_store(open(Box::new(mem.clone())));
    assert_ne!(library(&early).generation(), before);
    let now = library(&early).remapped(&early_group).expect("made again");
    assert_eq!(library(&early).group(&now).unwrap().name, "Early");
    assert_eq!(library(&early).remapped("tone").as_deref(), Some("tone"), "a built-in keeps its id");

    let mut none = crate::session();
    without_preset_store(&mut none);
    assert_eq!(library(&none).generation(), 0, "no store loads, no id is made anew");
}

/// A layer whose group is hidden is hidden too, though its own eye is on.
#[test]
fn a_shown_layer_in_a_hidden_group_is_not_saved_and_the_refusal_says_the_layers_are_hidden() {
    let mut s = rgb();
    let out = s.execute(APPLY, json!({"preset": "tone.punch"})).unwrap();
    let inner = out["layers"][0].as_u64().unwrap();
    s.execute("layer.setProps", json!({"layer": out["group"], "visible": false})).unwrap();
    let err = s.execute(SAVE, json!({"name": "Hidden", "layers": [inner]})).unwrap_err().to_string();
    assert!(err.contains("hidden"), "{err}");
}

/// The panel's tenth of a percent does not give every density back; Save finds a value that does, or refuses.
#[test]
fn photo_filter_densities_save_or_are_refused_never_applied_as_something_else() {
    let mut s = rgb();
    let filter = add(&mut s, "photoFilter", json!({"filter": "warming85"}));
    let doc_id = s.active().unwrap().doc.id;
    for n in 1..400u32 {
        let wanted = n as f32 * 0.002_501;
        let doc = std::sync::Arc::make_mut(s.document_mut(doc_id).unwrap().doc_mut());
        if let LayerContent::Adjustment(Adjustment::PhotoFilter { density, .. }) = &mut doc.layer_mut(photocraft_doc::LayerId(filter)).unwrap().content {
            *density = wanted;
        }
        let source = adjustment(layer(&s, filter)).clone();
        let Ok(made) = s.execute(SAVE, json!({"name": format!("D{n}"), "layers": [filter]})) else { continue };
        let preset = library(&s).preset(made["id"].as_str().unwrap()).unwrap().1.clone();
        let super::library::Body::Own { steps, .. } = &preset.body else { panic!("own") };
        let back = crate::adjust_params::from_params(&steps[0].kind, &steps[0].params, None, ColorMode::Rgb).unwrap();
        assert_eq!(back, source, "density {wanted}");
    }
}
