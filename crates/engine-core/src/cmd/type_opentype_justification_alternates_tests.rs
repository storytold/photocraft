//! #18313: Type › OpenType › Justification Alternates toggles the font's `jalt` feature on the
//! target text, as one History state, and the setting survives a `.pcraft` save and reopen.

use photocraft_doc::{Document, LayerContent, LayerId, TextLayer};
use serde_json::json;

use super::feature_on;
use crate::Session;

const CMD: &str = "type.openType.justificationAlternates";

/// A document with one type layer, and that layer's id.
fn session() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 120, "background": "white"})).unwrap();
    let r = s.execute("type.create", json!({"x": 20, "y": 70, "text": "kitab kutub", "size": 36})).unwrap();
    (s, LayerId(r["layer"].as_u64().unwrap()))
}

fn text(doc: &Document, id: LayerId) -> &TextLayer {
    match &doc.layer(id).unwrap().content {
        LayerContent::Text(t) => t,
        c => panic!("not text: {}", c.kind_name()),
    }
}

/// Whether `jalt` is on at each run, in order.
fn jalt_runs(s: &Session, id: LayerId) -> Vec<bool> {
    text(&s.active().unwrap().doc, id).char_runs().iter().map(|r| feature_on(&r.style, "jalt")).collect()
}

#[test]
fn toggling_sets_and_clears_jalt_on_the_target_text() {
    let (mut s, id) = session();
    assert!(jalt_runs(&s, id).iter().all(|on| !on), "new text starts without jalt");
    s.execute(CMD, json!({})).unwrap();
    assert!(jalt_runs(&s, id).iter().all(|on| *on));
    s.execute(CMD, json!({})).unwrap();
    assert!(jalt_runs(&s, id).iter().all(|on| !on));
    // A selected range: only its characters change, and the next toggle reads the range start.
    s.execute(CMD, json!({"layer": id.0, "range": [0, 5]})).unwrap();
    let runs = text(&s.active().unwrap().doc, id).char_runs();
    assert!(feature_on(&runs[0].style, "jalt"));
    assert!(!feature_on(&runs.last().unwrap().style, "jalt"), "outside the range stays off");
    s.execute(CMD, json!({"layer": id.0, "range": [0, 5]})).unwrap();
    assert!(jalt_runs(&s, id).iter().all(|on| !on));
}

#[test]
fn each_toggle_is_one_history_state() {
    let (mut s, id) = session();
    let before = s.active().unwrap().history.entries().len();
    s.execute(CMD, json!({})).unwrap();
    assert_eq!(s.active().unwrap().history.entries().len(), before + 1);
    assert!(s.undo());
    assert!(jalt_runs(&s, id).iter().all(|on| !on), "one undo restores the layout");
    assert!(s.redo());
    assert!(jalt_runs(&s, id).iter().all(|on| *on));
}

#[test]
fn pcraft_keeps_the_setting() {
    let (mut s, id) = session();
    s.execute(CMD, json!({"on": true})).unwrap();
    let doc = &s.active().unwrap().doc;
    let bytes = photocraft_format::save_to_bytes(doc, &Default::default()).unwrap();
    let back = photocraft_format::load_from_bytes(&bytes).unwrap();
    assert!(text(&back, id).char_runs().iter().all(|r| feature_on(&r.style, "jalt")));
}

/// The bundled Inter with its `frac` feature records renamed to `jalt`, and the family renamed to `family`: a face whose
/// Justification Alternates substitutes glyphs of other widths (Inter's fraction forms), since no bundled font has a
/// `jalt` of its own. `jalt` sorts between `frac` and its neighbours, so the feature list stays in tag order.
fn jalt_face(family: &str) -> Vec<u8> {
    let mut bytes = photocraft_text::fonts::INTER_REGULAR.clone();
    let u16_at = |b: &[u8], at: usize| usize::from(u16::from_be_bytes([b[at], b[at + 1]]));
    let u32_at = |b: &[u8], at: usize| u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]) as usize;
    let tables = u16_at(&bytes, 4);
    let gsub = (0..tables).map(|i| 12 + i * 16).find(|r| &bytes[*r..*r + 4] == b"GSUB").map(|r| u32_at(&bytes, r + 8)).expect("Inter has a GSUB table");
    let list = gsub + u16_at(&bytes, gsub + 6);
    let mut renamed = 0;
    for record in (0..u16_at(&bytes, list)).map(|i| list + 2 + i * 6) {
        if &bytes[record..record + 4] == b"frac" {
            bytes[record..record + 4].copy_from_slice(b"jalt");
            renamed += 1;
        }
    }
    assert!(renamed > 0, "Inter has a frac feature to stand in for jalt");
    // The family name, so the face does not shadow the bundled Inter.
    let names = (0..tables).map(|i| 12 + i * 16).find(|r| &bytes[*r..*r + 4] == b"name").unwrap();
    let mut table: Vec<u8> = [0u16, 2, 6 + 2 * 12].iter().flat_map(|v| v.to_be_bytes()).collect();
    let mut strings = Vec::new();
    for (id, value) in [(1u16, family), (2, "Regular")] {
        let encoded: Vec<u8> = value.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for n in [3, 1, 0x409, id, encoded.len() as u16, strings.len() as u16] {
            table.extend(n.to_be_bytes());
        }
        strings.extend(encoded);
    }
    table.extend(strings);
    let offset = bytes.len() as u32;
    bytes[names + 8..names + 12].copy_from_slice(&offset.to_be_bytes());
    bytes[names + 12..names + 16].copy_from_slice(&(table.len() as u32).to_be_bytes());
    bytes.extend(table);
    bytes
}

/// Done when: with a font that has `jalt`, turning it on changes the glyphs and turning it off restores the layout.
/// The command sets the runs; the text engine lays them out in a face whose `jalt` swaps glyphs of other widths.
#[test]
fn turning_jalt_on_changes_the_laid_out_width_and_off_restores_it() {
    const FAMILY: &str = "Justification Alternates Test 18313";
    let mut engine = photocraft_text::TextEngine::new();
    assert_eq!(engine.register_font_data(jalt_face(FAMILY)), [FAMILY]);
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 600, "height": 120, "resolution": 72})).unwrap();
    let r = s.execute("type.create", json!({"x": 20, "y": 70, "text": "1/2 3/4 5/8", "size": 36})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    // The width of the line in the jalt face, with the runs the commands left.
    let mut width = |s: &Session| {
        let mut t = text(&s.active().unwrap().doc, id).clone();
        for run in &mut t.runs {
            run.style.font_family = FAMILY.into();
            run.style.postscript_name = None;
        }
        let layout = engine.layout(&t, 72.0);
        assert_eq!(layout.lines.len(), 1);
        layout.lines[0].x1 - layout.lines[0].x0
    };
    let off = width(&s);
    s.execute(CMD, json!({})).unwrap();
    let on = width(&s);
    assert!((on - off).abs() > 1.0, "jalt on changes the glyphs: {off} -> {on}");
    s.execute(CMD, json!({})).unwrap();
    assert_eq!(width(&s), off, "jalt off restores the layout");
}
