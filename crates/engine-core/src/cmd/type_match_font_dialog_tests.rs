//! #17510: Type › Match Font… through `type.matchFont`, the command the dialog's OK and the
//! control channel run.
//!
//! The reference application opens the box centred at 80 % of the width by 75 % of the height,
//! lists the fonts that look like the text inside it, and OK gives every selected type layer the
//! chosen font as one "Set Character Style" state (with a pixel layer, only the Type tool's default
//! changes). The ranking itself is #17511's (`photocraft_text::match_font`); these tests pin what
//! this command adds around it: the box it reads, the list it returns, what OK changes, and that
//! bad params are refused.

use super::type_match_font_cmds::{COMMAND, HISTORY_LABEL};
use super::*;

/// The sample text: enough distinct letters for the ranking to tell the bundled faces apart.
const SAMPLE: &str = "Handgloves Quiz 2048";

/// A white `w` × `h` RGB document.
fn document(w: u32, h: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h, "background": "white"})).unwrap();
    s
}

/// A type layer with [`SAMPLE`] in `family`, about 72 px tall at any resolution, its baseline at
/// (`x`, `y`). Returns its id.
fn type_layer(s: &mut Session, family: &str, x: f64, y: f64) -> u64 {
    let dpi = f64::from(s.active().unwrap().doc.resolution_dpi);
    let size = 72.0 * 72.0 / dpi;
    s.execute("type.create", json!({"text": SAMPLE, "font": family, "size": size, "x": x, "y": y})).unwrap()["layer"].as_u64().unwrap()
}

fn states(s: &Session) -> usize {
    s.active().unwrap().history.entries().len()
}

fn families(reply: &Value) -> Vec<String> {
    reply["results"].as_array().unwrap().iter().map(|r| r["family"].as_str().unwrap().to_owned()).collect()
}

/// The font families a type layer's characters use.
fn layer_families(s: &Session, id: u64) -> Vec<String> {
    let doc = &s.active().unwrap().doc;
    match &doc.layer(LayerId(id)).unwrap().content {
        LayerContent::Text(t) => t.runs.iter().map(|r| r.style.font_family.clone()).collect(),
        other => panic!("layer {id} is {}", other.kind_name()),
    }
}

/// The first listed row of `family`, by its name, from a search on a document set in that family.
fn row_of(family: &str) -> String {
    let mut s = document(1000, 500);
    type_layer(&mut s, family, 120.0, 260.0);
    let reply = s.execute(COMMAND, json!({})).unwrap();
    let row = reply["results"].as_array().unwrap().iter().find(|r| r["family"] == family).unwrap_or_else(|| panic!("{family} is listed: {reply}"));
    row["name"].as_str().unwrap().to_owned()
}

#[test]
fn the_default_box_is_centred_at_80_by_75_percent_of_the_document() {
    // Measured: 1000×500 -> x 100-900, y about 62-438; 400×300 -> x about 41-359, y about 37-263.
    for (w, h, x, y) in [(1000.0, 500.0, (100.0, 900.0), (62.0, 438.0)), (400.0, 300.0, (41.0, 359.0), (37.0, 263.0))] {
        let mut s = document(w as u32, h as u32);
        let reply = s.execute(COMMAND, json!({})).unwrap();
        let b: Vec<f64> = reply["box"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
        let near = |a: f64, b: f64| (a - b).abs() <= 1.5;
        assert!(near(b[0], x.0) && near(b[0] + b[2], x.1), "{w}×{h}: x {b:?}");
        assert!(near(b[1], y.0) && near(b[1] + b[3], y.1), "{w}×{h}: y {b:?}");
    }
}

#[test]
fn the_search_lists_the_text_s_own_family_first_and_changes_nothing() {
    for family in ["JetBrains Mono", "Inter"] {
        let mut s = document(1000, 500);
        type_layer(&mut s, family, 120.0, 260.0);
        let before = states(&s);
        let revision = s.active().unwrap().revision;
        let reply = s.execute(COMMAND, json!({})).unwrap();
        let found = families(&reply);
        assert_eq!(reply["found"], true, "{family}: {reply}");
        assert!(!found.is_empty() && found.len() <= 10, "{family}: {found:?}");
        assert_eq!(found[0], family, "{family}: {found:?}");
        assert_eq!(reply["script"], "roman", "Roman is the default Type Option");
        // Each row is "Family Style".
        let name = reply["results"][0]["name"].as_str().unwrap();
        assert!(name.starts_with(family), "{name}");
        assert_eq!(states(&s), before, "{family}: a search adds no history state");
        assert_eq!(s.active().unwrap().revision, revision, "{family}: a search leaves the document alone");
    }
}

#[test]
fn only_the_text_inside_the_box_is_read() {
    let mut s = document(1000, 500);
    type_layer(&mut s, "JetBrains Mono", 120.0, 260.0);
    // A box over the empty top-left corner finds nothing; the same box moved over the text does.
    let empty = s.execute(COMMAND, json!({"box": [0, 0, 90, 90]})).unwrap();
    assert_eq!(empty["found"], false, "{empty}");
    assert!(empty["results"].as_array().unwrap().is_empty(), "{empty}");
    let over = s.execute(COMMAND, json!({"box": [100, 150, 800, 150]})).unwrap();
    assert_eq!(families(&over).first().map(String::as_str), Some("JetBrains Mono"), "{over}");
    // A box past the canvas edge reads the part inside it.
    let past = s.execute(COMMAND, json!({"box": [-400, 150, 1800, 150]})).unwrap();
    assert_eq!(families(&past).first().map(String::as_str), Some("JetBrains Mono"), "{past}");
}

#[test]
fn hidden_layers_are_not_searched() {
    let mut s = document(1000, 500);
    let id = type_layer(&mut s, "JetBrains Mono", 120.0, 260.0);
    s.execute("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    let reply = s.execute(COMMAND, json!({})).unwrap();
    assert_eq!(reply["found"], false, "the hidden text is not on the composite: {reply}");
}

#[test]
fn a_blank_document_finds_nothing() {
    let mut s = document(400, 300);
    let reply = s.execute(COMMAND, json!({})).unwrap();
    assert_eq!(reply["found"], false, "{reply}");
    assert!(reply["results"].as_array().unwrap().is_empty(), "{reply}");
}

#[test]
fn ok_gives_every_selected_type_layer_the_font_as_one_state() {
    let name = row_of("JetBrains Mono");
    let mut s = document(1000, 500);
    let a = type_layer(&mut s, "Inter", 120.0, 160.0);
    let b = type_layer(&mut s, "Inter", 120.0, 360.0);
    s.execute("layer.select", json!({"layer": a})).unwrap();
    s.execute("layer.select", json!({"layer": b, "mode": "add"})).unwrap();
    let before = states(&s);
    let reply = s.execute(COMMAND, json!({"font": name})).unwrap();
    assert_eq!(states(&s), before + 1, "one state for both layers: {reply}");
    assert_eq!(s.active().unwrap().history.undo_label(), Some(HISTORY_LABEL));
    for id in [a, b] {
        assert!(layer_families(&s, id).iter().all(|f| f == "JetBrains Mono"), "layer {id}: {:?}", layer_families(&s, id));
    }
    let applied = &reply["applied"];
    assert_eq!(applied["family"], "JetBrains Mono", "{reply}");
    let mut layers: Vec<u64> = applied["layers"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect();
    layers.sort_unstable();
    assert_eq!(layers, [a.min(b), a.max(b)], "{reply}");
    // The one state undoes both.
    s.execute("edit.undo", json!({})).unwrap();
    for id in [a, b] {
        assert!(layer_families(&s, id).iter().all(|f| f == "Inter"), "layer {id} after undo: {:?}", layer_families(&s, id));
    }
}

#[test]
fn ok_with_a_pixel_layer_leaves_the_document_alone_and_returns_the_default_font() {
    let name = row_of("JetBrains Mono");
    let mut s = document(1000, 500);
    let text = type_layer(&mut s, "Inter", 120.0, 260.0);
    s.execute("layer.new.layer", json!({})).unwrap();
    let before = states(&s);
    let revision = s.active().unwrap().revision;
    let reply = s.execute(COMMAND, json!({"font": name})).unwrap();
    assert_eq!(states(&s), before, "no history state: {reply}");
    assert_eq!(s.active().unwrap().revision, revision, "the document is unchanged");
    assert!(layer_families(&s, text).iter().all(|f| f == "Inter"), "the unselected type layer keeps its font");
    // The family and style the Type tool's default becomes.
    assert_eq!(reply["applied"]["family"], "JetBrains Mono", "{reply}");
    assert!(reply["applied"]["style"].is_string(), "{reply}");
    assert!(reply["applied"]["layers"].as_array().unwrap().is_empty(), "{reply}");
}

#[test]
fn rows_show_the_favourites_of_the_font_menu() {
    let mut s = document(1000, 500);
    type_layer(&mut s, "JetBrains Mono", 120.0, 260.0);
    s.execute("type.font.favorite", json!({"family": "JetBrains Mono", "on": true})).unwrap();
    let reply = s.execute(COMMAND, json!({})).unwrap();
    for row in reply["results"].as_array().unwrap() {
        assert_eq!(row["favorite"], row["family"] == "JetBrains Mono", "{row}");
    }
    s.execute("type.font.favorite", json!({"family": "JetBrains Mono", "on": false})).unwrap();
    let reply = s.execute(COMMAND, json!({})).unwrap();
    assert!(reply["results"].as_array().unwrap().iter().all(|row| row["favorite"] == false), "{reply}");
}

#[test]
fn bad_params_are_refused_without_a_change() {
    let mut s = document(400, 300);
    let id = type_layer(&mut s, "Inter", 20.0, 150.0);
    s.execute("layer.select", json!({"layer": id})).unwrap();
    let before = states(&s);
    for p in [
        json!({"box": "all"}),
        json!({"box": [0, 0, 10]}),
        json!({"box": [0, 0, 0, 10]}),
        json!({"box": [0, 0, 10, -5]}),
        json!({"box": [0, "a", 10, 10]}),
        json!({"box": [0, 0, 1e12, 10]}),
        json!({"script": "klingon"}),
        json!({"script": 3}),
        json!({"font": ""}),
        json!({"font": 7}),
        json!({"font": "No Such Family Anywhere Bold"}),
        json!({"font": "Inter Not A Style"}),
        json!({"fonts": "Inter"}),
    ] {
        let Err(e) = s.execute(COMMAND, p.clone()) else { panic!("{p} is refused") };
        assert!(matches!(e, EngineError::BadParams { .. }), "{p}: {e}");
        assert_eq!(states(&s), before, "{p} added no state");
    }
    assert!(layer_families(&s, id).iter().all(|f| f == "Inter"));
}

#[test]
fn greyed_without_a_document_and_searching_in_every_mode_and_depth() {
    let mut none = crate::session();
    assert!(!none.is_enabled(COMMAND));
    assert!(none.execute(COMMAND, json!({})).is_err());

    let mut rgb = document(1000, 500);
    type_layer(&mut rgb, "JetBrains Mono", 120.0, 260.0);
    let first = families(&rgb.execute(COMMAND, json!({})).unwrap()).first().cloned();
    assert_eq!(first.as_deref(), Some("JetBrains Mono"));

    for (mode, depth) in [("rgb", 16), ("rgb", 32), ("gray", 8), ("cmyk", 8), ("lab", 8)] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 1000, "height": 500, "mode": mode, "depth": depth, "background": "white"})).unwrap();
        type_layer(&mut s, "JetBrains Mono", 120.0, 260.0);
        assert!(s.is_enabled(COMMAND), "{mode} {depth}: {:?}", s.disabled_reason(COMMAND));
        let found = families(&s.execute(COMMAND, json!({})).unwrap());
        assert_eq!(found.first(), first.as_ref(), "{mode} {depth}-bit finds what RGB finds: {found:?}");
    }
    // Indexed Color: the search runs and finds the same fonts as in RGB.
    let mut indexed = document(1000, 500);
    type_layer(&mut indexed, "JetBrains Mono", 120.0, 260.0);
    indexed.execute("image.mode.indexedColor", json!({})).unwrap();
    assert_eq!(indexed.active().unwrap().doc.mode, ColorMode::Indexed);
    assert!(indexed.is_enabled(COMMAND));
    let found = families(&indexed.execute(COMMAND, json!({})).unwrap());
    assert_eq!(found.first(), first.as_ref(), "Indexed Color: {found:?}");
}
