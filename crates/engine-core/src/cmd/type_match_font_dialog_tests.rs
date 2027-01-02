//! Type › Match Font… (#17510) through its command (the ranking test gives it a few faces to search): the box searches the visible composite, a
//! chosen result gives the selected type layers its face as one "Set Character Style" state, a
//! pixel layer leaves the document alone, the rows read the font favourites, and bad params are
//! refused instead of panicking.

use photocraft_doc::{LayerContent, LayerId};
use serde_json::{Value, json};

use crate::Session;
use crate::type_match_font_cmds::{COMMAND, default_box, run_in};

const MONO: &str = "JetBrains Mono";
/// The name of its result row, given where a test applies a face: a search among every
/// installed face takes seconds, so the ranking test runs its one among a few.
const MONO_ROW: &str = "JetBrains Mono Regular";

/// A 1000×500 white document with one line of `family` type inside the default box.
fn session_with(family: &str) -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 1000, "height": 500, "background": "white"})).unwrap();
    let id = s.execute("type.create", json!({"x": 200, "y": 280, "text": "Handgloves", "size": 72, "font": family, "color": "#000000"})).unwrap()["layer"]
        .as_u64()
        .map(LayerId)
        .unwrap();
    (s, id)
}

fn past(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn family_of(s: &Session, id: LayerId) -> String {
    match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Text(t) => t.char_runs()[0].style.font_family.clone(),
        _ => panic!("layer {} is not a type layer", id.0),
    }
}

fn results(reply: &Value) -> Vec<Value> {
    reply["results"].as_array().cloned().unwrap_or_default()
}

#[test]
fn the_default_box_ranks_the_face_of_the_text_inside_it_first_and_marks_favourites() {
    let (mut s, _) = session_with(MONO);
    s.execute("type.font.favorite", json!({"family": MONO, "on": true})).unwrap();
    let mut engine = photocraft_text::TextEngine::with_bundled_faces_only();
    // Named to sort before the bundled families, so the expected first row lies beyond the first ten
    // candidates: a cut to ten before ranking would lose it.
    for i in 0..10 {
        engine.register_font_data(probe_face(&photocraft_text::fonts::INTER_REGULAR, &format!("A Match Extra {i}"), &format!("AMatchExtra{i}-Regular"), &[]));
    }
    let engine = std::sync::Mutex::new(engine);
    let before = past(&s);
    let reply = run_in(&mut s, &engine, &json!({})).unwrap();
    let rows = results(&reply);
    assert_eq!(rows.len(), 10, "more faces match, ten are listed: {reply}");
    assert_eq!(rows[0]["family"], MONO, "{reply}");
    assert_eq!(rows[0]["name"], format!("{} {}", rows[0]["family"].as_str().unwrap(), rows[0]["style"].as_str().unwrap()), "rows are named \"Family Style\"");
    assert!(rows.iter().all(|r| r["favorite"] == (r["family"] == MONO)), "{reply}");
    assert!(rows.iter().any(|r| r["family"] != MONO), "a row that is no favourite: {reply}");
    assert_eq!(reply["found"], true);
    assert_eq!(past(&s), before, "a search adds no History state");
}

#[test]
fn a_box_without_text_finds_nothing() {
    let (mut s, id) = session_with(MONO);
    let before = past(&s);
    // Beside the text.
    let reply = s.execute(COMMAND, json!({"box": [0, 0, 150, 100]})).unwrap();
    assert_eq!(past(&s), before, "a search adds no History state");
    assert_eq!(reply["found"], false, "{reply}");
    assert!(results(&reply).is_empty());
    // A hidden layer is not searched, as it is not on screen.
    s.execute("layer.setProps", json!({"layer": id.0, "visible": false})).unwrap();
    let reply = s.execute(COMMAND, json!({})).unwrap();
    assert_eq!(reply["found"], false, "the hidden type layer was read: {reply}");
}

#[test]
fn the_default_box_is_centred_at_80_by_75_percent() {
    // Measured on the reference application: 1000×500 → x 100–900, y ≈ 62–438; 400×300 → x ≈ 41–359, y ≈ 37–263.
    for (w, h, x0, x1, y0, y1) in [(1000, 500, 100.0, 900.0, 62.0, 438.0), (400, 300, 41.0, 359.0, 37.0, 263.0)] {
        let [x, y, bw, bh] = default_box(w, h);
        for (got, want) in [(x, x0), (x + bw, x1), (y, y0), (y + bh, y1)] {
            assert!((got - want).abs() <= 1.0, "{w}×{h}: {got} against the measured {want}");
        }
    }
}

#[test]
fn a_chosen_result_sets_every_selected_type_layer_in_one_character_style_state() {
    let (mut s, first) = session_with("Inter");
    let second =
        LayerId(s.execute("type.create", json!({"x": 40, "y": 450, "text": "Second", "size": 24, "font": "Inter"})).unwrap()["layer"].as_u64().unwrap());
    s.execute("layer.select", json!({"layers": [first.0, second.0]})).unwrap();
    let before = past(&s);
    let reply = s.execute(COMMAND, json!({"font": MONO_ROW})).unwrap();
    assert_eq!(reply["applied"], json!({"name": MONO_ROW, "family": MONO, "style": "Regular"}), "{reply}");
    assert_eq!(family_of(&s, first), MONO);
    assert_eq!(family_of(&s, second), MONO);
    assert_eq!(past(&s), before + 1, "one History state for both layers");
    assert_eq!(s.active().unwrap().history.entries().last().map(String::as_str), Some("Set Character Style"));
}

#[test]
fn with_a_pixel_layer_active_the_document_is_left_alone() {
    let (mut s, id) = session_with("Inter");
    s.execute("layer.new.layer", json!({})).unwrap();
    let before = past(&s);
    let reply = s.execute(COMMAND, json!({"font": MONO_ROW})).unwrap();
    assert_eq!(reply["applied"]["family"], MONO, "the face is still reported for the Type tool's default: {reply}");
    assert_eq!(reply["layers"], json!([]));
    assert_eq!(past(&s), before, "no History state");
    assert_eq!(family_of(&s, id), "Inter");
}

#[test]
fn bad_params_are_refused() {
    let (mut s, _) = session_with(MONO);
    let before = past(&s);
    for p in [
        json!({"box": [0, 0, 10]}),
        json!({"box": [0, 0, 0, 10]}),
        json!({"box": [0, 0, -5, 10]}),
        json!({"box": ["a", 0, 10, 10]}),
        json!({"box": [1e300, 0, 10, 10]}),
        json!({"box": "all"}),
        json!({"script": "klingon"}),
        json!({"script": 3}),
        json!({"font": ""}),
        json!({"font": 7}),
        json!({"font": "No Such Font Regular"}),
        json!({"font": "Inter\u{0}Regular"}),
        json!([1, 2]),
    ] {
        assert!(s.execute(COMMAND, p.clone()).is_err(), "{p} was accepted");
    }
    assert_eq!(past(&s), before);
}

#[test]
fn the_command_needs_a_document() {
    let mut s = crate::session();
    assert!(!s.is_enabled(COMMAND));
    assert!(s.execute(COMMAND, json!({})).is_err());
}

/// `source` renamed to the family `family` with the PostScript name `ps` and, with `instances`
/// given, made a variable face: a `wght` axis (100-900, default 400) with those named instances
/// (subfamily name, weight), none naming its own PostScript name. Outlines do not vary.
pub(super) fn probe_face(source: &[u8], family: &str, ps: &str, instances: &[(&str, f32)]) -> Vec<u8> {
    let mut names = vec![(1u16, family), (2, "Regular"), (6, ps), (16, family), (17, "Regular")];
    if !instances.is_empty() {
        names.push((256, "Weight"));
    }
    names.extend(instances.iter().zip(257u16..).map(|((name, _), id)| (id, *name)));
    let mut name: Vec<u8> = [0u16, names.len() as u16, (6 + names.len() * 12) as u16].iter().flat_map(|v| v.to_be_bytes()).collect();
    let mut strings = Vec::new();
    for (id, value) in names {
        let encoded: Vec<u8> = value.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for n in [3, 1, 0x409, id, encoded.len() as u16, strings.len() as u16] {
            name.extend(n.to_be_bytes());
        }
        strings.extend(encoded);
    }
    name.extend(strings);
    let fixed = |v: f32| ((v * 65536.0).round() as i32).to_be_bytes();
    // Header, one 20-byte axis, then instances of 4 + 4 bytes (no PostScript name IDs).
    let mut fvar: Vec<u8> = [1u16, 0, 16, 2, 1, 20, instances.len() as u16, 8].iter().flat_map(|v| v.to_be_bytes()).collect();
    fvar.extend(b"wght");
    [100.0, 400.0, 900.0].iter().for_each(|v| fvar.extend(fixed(*v)));
    fvar.extend([0, 0, 1, 0]);
    for ((_, weight), id) in instances.iter().zip(257u16..) {
        fvar.extend(id.to_be_bytes());
        fvar.extend([0, 0]);
        fvar.extend(fixed(*weight));
    }
    let count = u16::from_be_bytes([source[4], source[5]]) as usize;
    let mut tables: Vec<([u8; 4], Vec<u8>)> = (0..count)
        .map(|i| {
            let r = 12 + i * 16;
            let at = u32::from_be_bytes(source[r + 8..r + 12].try_into().unwrap()) as usize;
            let len = u32::from_be_bytes(source[r + 12..r + 16].try_into().unwrap()) as usize;
            (source[r..r + 4].try_into().unwrap(), source[at..at + len].to_vec())
        })
        .filter(|(tag, _)| tag != b"name")
        .collect();
    tables.push((*b"name", name));
    if !instances.is_empty() {
        tables.push((*b"fvar", fvar));
    }
    tables.sort_by_key(|(tag, _)| *tag);
    let mut out = source[0..4].to_vec();
    [tables.len() as u16, 0, 0, 0].iter().for_each(|n| out.extend(n.to_be_bytes()));
    let mut at = 12 + 16 * tables.len();
    for (tag, data) in &tables {
        out.extend(tag);
        out.extend(0u32.to_be_bytes());
        out.extend((at as u32).to_be_bytes());
        out.extend((data.len() as u32).to_be_bytes());
        at += data.len().next_multiple_of(4);
    }
    for (_, data) in &tables {
        out.extend(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    out
}

/// #26496: in a family with a static Regular and a variable face that share the PostScript name
/// "MatchProbe-Regular" (the bundled Inter beside an installed variable Inter), a chosen instance
/// row gives the layer that instance (its own PostScript name, style and axis values), so the
/// layer and the dialog's sample are drawn at it, not at the static Regular. The static row still
/// gives the static face.
#[test]
fn a_chosen_instance_of_a_variable_face_gives_its_own_face() {
    const PROBE: &str = "Match Probe";
    {
        let mut engine = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
        if !engine.has_family(PROBE) {
            let inter = &photocraft_text::fonts::INTER_REGULAR;
            engine.register_font_data(probe_face(inter, PROBE, "MatchProbe-Regular", &[]));
            engine.register_font_data(probe_face(inter, PROBE, "MatchProbe-Regular", &[("Thin", 100.0), ("Regular", 400.0), ("Black", 900.0)]));
        }
    }
    let (mut s, id) = session_with(MONO);
    let style = |s: &Session| match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Text(t) => t.char_runs()[0].style.clone(),
        _ => panic!("not a type layer"),
    };
    let reply = s.execute(COMMAND, json!({"font": "Match Probe Thin"})).unwrap();
    assert_eq!(reply["applied"]["style"], "Thin", "{reply}");
    let thin = style(&s);
    assert_eq!(thin.font_family, PROBE);
    assert_eq!(thin.postscript_name.as_deref(), Some("MatchProbe-Thin"), "{thin:?}");
    assert!(thin.variations.iter().any(|v| v.axis == "wght" && v.value == 100.0), "{thin:?}");
    assert!(thin.weight < 400, "{thin:?}");
    s.execute(COMMAND, json!({"font": "Match Probe Regular"})).unwrap();
    let regular = style(&s);
    assert_eq!((regular.postscript_name.as_deref(), regular.weight), (Some("MatchProbe-Regular"), 400), "{regular:?}");
}

/// `font` marked italic in its OS/2 and head tables, as an italic face of a family is.
pub(super) fn slanted(mut font: Vec<u8>) -> Vec<u8> {
    let count = u16::from_be_bytes([font[4], font[5]]) as usize;
    for i in 0..count {
        let r = 12 + i * 16;
        let at = u32::from_be_bytes(font[r + 8..r + 12].try_into().unwrap()) as usize;
        match &font[r..r + 4] {
            // fsSelection: ITALIC on, REGULAR off.
            b"OS/2" => {
                let v = (u16::from_be_bytes([font[at + 62], font[at + 63]]) | 1) & !(1 << 6);
                font[at + 62..at + 64].copy_from_slice(&v.to_be_bytes());
            }
            // macStyle: italic.
            b"head" => font[at + 45] |= 2,
            _ => {}
        }
    }
    font
}

/// #26496 review: a named instance of an italic variable face whose name does not say "Italic"
/// ("Light") still gives the layer an italic style, and keeps the instance's style label.
#[test]
fn an_unmarked_instance_of_an_italic_variable_face_stays_italic() {
    const PROBE: &str = "Slant Probe";
    {
        let mut engine = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
        if !engine.has_family(PROBE) {
            let inter = &photocraft_text::fonts::INTER_REGULAR;
            engine.register_font_data(slanted(probe_face(inter, PROBE, "SlantProbe-Italic", &[("Light", 300.0), ("Bold", 700.0)])));
        }
    }
    let (mut s, id) = session_with(MONO);
    s.execute(COMMAND, json!({"font": "Slant Probe Light"})).unwrap();
    let light = match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Text(t) => t.char_runs()[0].style.clone(),
        _ => panic!("not a type layer"),
    };
    assert_eq!(light.font_family, PROBE, "{light:?}");
    assert!(light.italic, "{light:?}");
    assert_eq!(light.font_style, "Light", "{light:?}");
}
