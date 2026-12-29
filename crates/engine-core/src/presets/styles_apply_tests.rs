//! Applying a style: Default Style (None) resets the blending too (#32109), and the Background takes no style (#32106).

use photocraft_doc::{BlendMode, LayerId};
use serde_json::{Value, json};

use crate::Session;
use crate::presets::PresetsExt;

const NONE: &str = "Default Style (None)";

/// A document with a Background and an active layer at Multiply, opacity 50 % and fill 40 % that has a stroke.
fn session() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.layerStyle.stroke", json!({"size": 2})).unwrap();
    s.execute("layer.layerStyle.blendingOptions", json!({"blend": "multiply", "opacity": 50, "fillOpacity": 40})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    (s, id)
}

/// The effects of the layer, its blend mode, and its opacity and fill in %.
fn look(s: &Session, id: LayerId) -> (Vec<&'static str>, BlendMode, f32, f32) {
    let l = s.active().unwrap().doc.layer(id).unwrap();
    let percent = |v: f32| (v * 100.0).round();
    (l.effects.items.iter().map(|e| e.label()).collect(), l.blend, percent(l.opacity), percent(l.fill_opacity))
}

fn apply(s: &mut Session, params: Value) {
    s.execute("style.presets.apply", params).unwrap();
}

#[test]
fn the_empty_style_resets_effects_and_blending_in_one_step() {
    let (mut s, id) = session();
    let before = look(&s, id);
    apply(&mut s, json!({"preset": NONE, "add": true}));
    assert_eq!(look(&s, id), before, "there is nothing to add");
    apply(&mut s, json!({"preset": NONE}));
    assert_eq!(look(&s, id), (vec![], BlendMode::Normal, 100.0, 100.0));
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(look(&s, id), before);
}

/// A library saved before the entry held its blending still resets it; a style the user saved without any stays as it is.
#[test]
fn a_saved_library_gets_the_empty_style_of_today() {
    let (mut s, id) = session();
    let old = json!({"name": NONE, "effects": [], "blend": null, "fill_opacity": null, "opacity": null});
    let own = json!({"name": "Plain", "effects": [], "blend": null, "fill_opacity": null, "opacity": null});
    s.load_presets_json(json!({"styles": [{"name": "Mine", "items": [own, old]}]}));
    let before = look(&s, id);
    apply(&mut s, json!({"preset": "Plain"}));
    assert_eq!(look(&s, id), (vec![], before.1, before.2, before.3), "this one keeps the blending and Fill");
    apply(&mut s, json!({"preset": NONE}));
    assert_eq!(look(&s, id), (vec![], BlendMode::Normal, 100.0, 100.0));
}

#[test]
fn the_background_alone_takes_no_style() {
    let (mut s, id) = session();
    let background = s.active().unwrap().doc.background().unwrap().id;
    s.execute("layer.select", json!({"layer": background.0})).unwrap();
    let (doc, states) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
    for params in [
        json!({"preset": "Drop Shadow"}),
        json!({"preset": NONE}),
        json!({"preset": "Drop Shadow", "layer": background.0}),
        json!({"preset": "Drop Shadow", "layers": [background.0, background.0]}),
    ] {
        let error = s.execute("style.presets.apply", params).unwrap_err().to_string();
        assert!(error.contains("Background"), "{error}");
    }
    let st = s.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&st.doc, &doc) && st.history.past_len() == states);
    // Naming another layer works, and several layers behave as before.
    apply(&mut s, json!({"preset": "Drop Shadow", "layer": id.0}));
    apply(&mut s, json!({"preset": "Drop Shadow", "layers": [background.0, id.0]}));
    assert!(s.active().unwrap().doc.background().is_none());
}

#[test]
fn a_refused_style_leaves_a_floating_selection_floating() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 4, "height": 4})).unwrap();
    s.execute("select.float", json!({"dx": 3, "dy": 0})).unwrap();
    let states = s.active().unwrap().history.past_len();
    s.execute("style.presets.apply", json!({"preset": "Drop Shadow"})).unwrap_err();
    let st = s.active().unwrap();
    assert!(crate::float_cmds::floating(st).is_some() && st.history.past_len() == states);
}

/// Edit > Presets > Migrate Presets reads the same kind of library.
#[test]
fn an_imported_library_gets_the_empty_style_of_today() {
    let (mut s, id) = session();
    let file = std::env::temp_dir().join(format!("pc-migrate-styles-{}.json", std::process::id()));
    let old = json!({"name": NONE, "effects": [], "blend": null, "fill_opacity": null, "opacity": null});
    std::fs::write(&file, json!({"presets": {"styles": [{"name": "Imported", "items": [old]}]}}).to_string()).unwrap();
    s.execute("edit.presets.migratePresets", json!({"path": file.to_str().unwrap()})).unwrap();
    let _ = std::fs::remove_file(&file);
    apply(&mut s, json!({"preset": NONE, "group": "Imported"}));
    assert_eq!(look(&s, id), (vec![], BlendMode::Normal, 100.0, 100.0));
}

/// The user frees the built-in's name and saves an effects-free style under it without blending options.
fn session_with_own_none() -> (Session, LayerId) {
    let (mut s, id) = session();
    s.execute("style.presets.edit", json!({"action": "delete", "preset": NONE})).unwrap();
    s.execute("style.presets.new", json!({"name": NONE, "includeEffects": false, "includeBlending": false, "effects": []})).unwrap_err();
    s.execute("style.presets.new", json!({"name": NONE, "effects": [], "includeBlending": false})).unwrap();
    (s, id)
}

/// A style the user saved under the name of the built-in, without blending, keeps its values through a save and a load.
#[test]
fn a_style_saved_in_the_name_of_the_built_in_is_not_rewritten_on_load() {
    let (mut s, id) = session_with_own_none();
    let own = |s: &Session| s.presets().styles.iter().flat_map(|g| &g.items).find(|p| p.name == NONE).cloned().unwrap();
    let saved = own(&s);
    assert!(saved.blend.is_none() && saved.opacity.is_none() && !saved.builtin_reset);
    let json = s.presets().to_json(&s);
    s.load_presets_json(json.clone());
    assert_eq!(own(&s), saved);
    s.load_saved_presets_json(s.presets().to_saved_json(&s));
    assert_eq!(own(&s), saved);
    let before = look(&s, id);
    apply(&mut s, json!({"preset": NONE}));
    assert_eq!(look(&s, id), (vec![], before.1, before.2, 100.0), "it still keeps the blend mode and opacity");
}

/// Adding a style saved with the values of the built-in sets them; only the built-in adds nothing.
#[test]
fn adding_a_style_saved_with_the_values_of_the_built_in_sets_them() {
    let (mut s, id) = session();
    s.execute("style.presets.edit", json!({"action": "delete", "preset": NONE})).unwrap();
    s.execute("style.presets.new", json!({"name": NONE, "effects": [], "blend": "normal", "fillOpacity": 100, "opacity": 100})).unwrap();
    let fx = look(&s, id).0;
    apply(&mut s, json!({"preset": NONE, "add": true}));
    assert_eq!(look(&s, id), (fx, BlendMode::Normal, 100.0, 100.0));
}

/// The built-in still adds nothing after it is renamed.
#[test]
fn the_renamed_built_in_still_adds_nothing() {
    let (mut s, id) = session();
    s.execute("style.presets.edit", json!({"action": "rename", "preset": NONE, "name": "Reset"})).unwrap();
    let before = look(&s, id);
    apply(&mut s, json!({"preset": "Reset", "add": true}));
    assert_eq!(look(&s, id), before);
}

/// A library file can hold subgroups; an old empty entry in one gets the entry of today too.
#[test]
fn a_saved_library_gets_the_empty_style_of_today_in_subgroups_too() {
    let (mut s, _) = session();
    let old = json!({"name": NONE, "effects": [], "blend": null, "fill_opacity": null, "opacity": null});
    let inner = json!({"name": "Inner", "items": [old]});
    s.load_presets_json(json!({"styles": [{"name": "Outer", "items": [], "subgroups": [{"name": "Deep", "items": [], "subgroups": [inner]}]}]}));
    let style = &s.presets().styles[0].subgroups[0].subgroups[0].items[0];
    assert!(style.builtin_reset && style.blend == Some(BlendMode::Normal) && style.opacity == Some(1.0));
}
