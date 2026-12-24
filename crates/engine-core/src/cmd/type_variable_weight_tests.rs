//! #27104: a family with static faces and a variable face (the bundled Inter beside an installed
//! variable Inter) draws a weight no static face has with the variable face, however it is asked for.

use photocraft_doc::text::CharStyle;
use photocraft_doc::{LayerContent, LayerId, TextLayer};
use photocraft_text::fonts::{INTER_MEDIUM, INTER_REGULAR, INTER_SEMIBOLD};
use serde_json::{Value, json};

use super::type_match_font_dialog_tests::{probe_face, slanted};
use crate::Session;

/// The tables of a single-face font, by tag.
fn tables(font: &[u8]) -> Vec<([u8; 4], Vec<u8>)> {
    let count = u16::from_be_bytes([font[4], font[5]]) as usize;
    (0..count)
        .map(|i| {
            let r = 12 + i * 16;
            let at = u32::from_be_bytes(font[r + 8..r + 12].try_into().unwrap()) as usize;
            let len = u32::from_be_bytes(font[r + 12..r + 16].try_into().unwrap()) as usize;
            (font[r..r + 4].try_into().unwrap(), font[at..at + len].to_vec())
        })
        .collect()
}

fn font_of(mut tables: Vec<([u8; 4], Vec<u8>)>) -> Vec<u8> {
    tables.sort_by_key(|(tag, _)| *tag);
    let mut out = vec![0, 1, 0, 0];
    [tables.len() as u16, 0, 0, 0].iter().for_each(|n| out.extend(n.to_be_bytes()));
    let mut at = 12 + 16 * tables.len();
    for (tag, data) in &tables {
        out.extend(tag);
        [0, at as u32, data.len() as u32].iter().for_each(|n| out.extend(n.to_be_bytes()));
        at += data.len().next_multiple_of(4);
    }
    for (_, data) in &tables {
        out.extend(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    out
}

/// A static face of `family` at `weight`.
fn static_face(source: &[u8], family: &str, weight: u16) -> Vec<u8> {
    let mut tables = tables(&probe_face(source, family, &format!("{}-{weight}", family.replace(' ', "")), &[]));
    let os2 = tables.iter_mut().find(|(tag, _)| tag == b"OS/2").unwrap();
    os2.1[4..6].copy_from_slice(&weight.to_be_bytes());
    font_of(tables)
}

const CONDENSED: &str = "Light Condensed";
const DISPLAY: &str = "Display";

/// A variable face of `family`: `wght` 100-900 and `wdth` 75-100, with the instances "Light
/// Condensed" (300, 75), "Bold" (700, 100) and "Display" (900, 100). The outlines do not vary, but
/// every advance widens with the weight above 400 and narrows with the width, so the width of laid
/// out text shows the axis values it was drawn at.
fn variable_face(family: &str) -> Vec<u8> {
    variable_face_over(family, b"wdth", [75.0, 100.0, 100.0], 75.0)
}

/// [`variable_face`] with its own second axis (min, default, max), "Light Condensed" being at
/// `light` on it: text narrows below the default.
fn variable_face_over(family: &str, second: &[u8; 4], range: [f32; 3], light: f32) -> Vec<u8> {
    variable_face_named(family, "Variable", second, range, light)
}

/// [`variable_face_over`] with the PostScript name `<family>-<suffix>`.
fn variable_face_named(family: &str, suffix: &str, second: &[u8; 4], range: [f32; 3], light: f32) -> Vec<u8> {
    let instances = [(CONDENSED, 300.0, light), ("Bold", 700.0, range[1]), (DISPLAY, 900.0, range[1])];
    let source = probe_face(&INTER_REGULAR, family, &format!("{}-{suffix}", family.replace(' ', "")), &instances.map(|(name, weight, _)| (name, weight)));
    let mut tables = tables(&source);
    let fixed = |v: f32| ((v * 65536.0) as i32).to_be_bytes();
    // `probe_face` names the axis 256 and the instances from 257 on.
    let mut fvar: Vec<u8> = [1u16, 0, 16, 2, 2, 20, instances.len() as u16, 12].iter().flat_map(|v| v.to_be_bytes()).collect();
    for (tag, range) in [(b"wght", [100.0, 400.0, 900.0]), (second, range)] {
        fvar.extend(tag);
        range.iter().for_each(|v| fvar.extend(fixed(*v)));
        fvar.extend([0, 0, 1, 0]);
    }
    for ((_, weight, width), id) in instances.iter().zip(257u16..) {
        fvar.extend(id.to_be_bytes());
        fvar.extend([0, 0]);
        fvar.extend(fixed(*weight));
        fvar.extend(fixed(*width));
    }
    let table = |tag: &[u8; 4]| tables.iter().find(|(t, _)| t == tag).unwrap().1.clone();
    let (hhea, hmtx, maxp) = (table(b"hhea"), table(b"hmtx"), table(b"maxp"));
    let glyphs = u16::from_be_bytes([maxp[4], maxp[5]]);
    let metrics = u16::from_be_bytes([hhea[34], hhea[35]]) as usize;
    let mut hvar: Vec<u8> = [1u16, 0].iter().flat_map(|v| v.to_be_bytes()).collect();
    [20u32, 0, 0, 0].iter().for_each(|v| hvar.extend(v.to_be_bytes()));
    // Item variation store: its regions at 12, its one data block at 40.
    hvar.extend([0, 1, 0, 0, 0, 12, 0, 1, 0, 0, 0, 40]);
    // Two regions of (start, peak, end) for each axis: the weight above its default, the width below.
    for n in [2u16, 2, 0, 0x4000, 0x4000, 0, 0, 0, 0, 0, 0, 0xC000, 0xC000, 0] {
        hvar.extend(n.to_be_bytes());
    }
    for n in [glyphs, 2, 2, 0, 1] {
        hvar.extend(n.to_be_bytes());
    }
    for glyph in 0..glyphs as usize {
        let at = 4 * glyph.min(metrics - 1);
        let advance = i32::from(u16::from_be_bytes([hmtx[at], hmtx[at + 1]]));
        hvar.extend(((advance / 2) as i16).to_be_bytes());
        hvar.extend((-(advance * 3 / 10) as i16).to_be_bytes());
    }
    tables.retain(|(tag, _)| tag != b"fvar");
    tables.push((*b"fvar", fvar));
    tables.push((*b"HVAR", hvar));
    font_of(tables)
}

/// Registers the faces of `family` in the engine the commands use; each test has its own family.
fn install(faces: Vec<Vec<u8>>) {
    let mut engine = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
    for face in faces {
        assert!(!engine.register_font_data(face).is_empty(), "the test face is registered");
    }
}

fn statics(family: &str) -> Vec<Vec<u8>> {
    vec![static_face(&INTER_REGULAR, family, 400), static_face(&INTER_MEDIUM, family, 500), static_face(&INTER_SEMIBOLD, family, 600)]
}

fn text_of(s: &Session, id: LayerId) -> TextLayer {
    match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Text(t) => t.clone(),
        _ => panic!("not a type layer"),
    }
}

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 900, "height": 200})).unwrap();
    s
}

/// The style and laid out width of new type made with `props`, then given each of `changes`.
fn drawn(props: Value, changes: &[Value]) -> (CharStyle, f32) {
    let mut s = session();
    let mut params = json!({"text": "Hamburgefonstiv 0123", "x": 20, "y": 100, "size": 40});
    params.as_object_mut().unwrap().extend(props.as_object().unwrap().clone());
    s.execute("type.create", params).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    for change in changes {
        let mut params = change.clone();
        params["layer"] = json!(id.0);
        s.execute("type.setStyle", params).unwrap();
    }
    let layer = text_of(&s, id);
    let layout = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()).layout(&layer, 72.0);
    (layer.char_runs()[0].style.clone(), layout.lines[0].x1 - layout.lines[0].x0)
}

fn width(props: Value, changes: &[Value]) -> f32 {
    drawn(props, changes).1
}

fn same(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.5
}

#[test]
fn weights_no_static_face_has_come_from_the_variable_face() {
    for (family, variable_first) in [("Mixed Weight A", false), ("Mixed Weight B", true)] {
        let mut faces = statics(family);
        faces.insert(if variable_first { 0 } else { faces.len() }, variable_face(family));
        install(faces);
        let created = |weight: u16| width(json!({"font": family, "weight": weight}), &[]);
        let [semibold, bold, extra, black] = [600, 700, 800, 900].map(created);
        assert!(bold > semibold + 1.0 && extra > bold + 1.0 && black > extra + 1.0, "{family}: {semibold} {bold} {extra} {black}");
        for (weight, expected) in [(700, bold), (800, extra), (900, black)] {
            let set = width(json!({"font": family}), &[json!({"weight": weight})]);
            assert!(same(set, expected), "{family}: type.setStyle weight {weight}: {set} vs {expected}");
            // The layer names the static Regular; the axis still has to reach the variable face.
            let axis = width(json!({"font": family}), &[json!({"variations": {"wght": weight}})]);
            assert!(same(axis, expected), "{family}: variations {weight}: {axis} vs {expected}");
        }
        for (style, expected) in [("Bold", bold), ("ExtraBold", extra), (DISPLAY, black)] {
            let listed = width(json!({"font": family}), &[json!({"fontStyle": style})]);
            assert!(same(listed, expected), "{family}: style {style}: {listed} vs {expected}");
        }
        let instance = width(json!({"font": format!("{}-Bold", family.replace(' ', ""))}), &[]);
        assert!(same(instance, bold), "{family}: the instance's PostScript name: {instance} vs {bold}");
    }
}

#[test]
fn a_family_of_static_faces_draws_as_before() {
    let (alone, mixed) = ("Mixed Weight Static", "Mixed Weight Beside");
    install(statics(alone));
    install(statics(mixed));
    let before = [400, 500, 600].map(|w| width(json!({"font": mixed, "weight": w}), &[]));
    let heaviest = width(json!({"font": alone, "weight": 600}), &[]);
    let bold = width(json!({"font": alone, "weight": 700}), &[]);
    assert!(same(bold, heaviest), "no face is heavier: {bold} vs {heaviest}");
    // A static face at exactly the asked weight stays the one drawn beside a variable face.
    install(vec![variable_face(mixed)]);
    let after = [400, 500, 600].map(|w| width(json!({"font": mixed, "weight": w}), &[]));
    assert!(before.iter().zip(after).all(|(a, b)| same(*a, b)), "{before:?} vs {after:?}");
}

#[test]
fn a_weight_change_keeps_the_condensed_width() {
    let family = "Mixed Weight Width";
    let mut faces = statics(family);
    faces.push(variable_face(family));
    install(faces);
    let bold = width(json!({"font": family, "weight": 700}), &[]);
    let axes = width(json!({"font": family}), &[json!({"variations": {"wght": 700, "wdth": 75}})]);
    assert!(axes < bold - 1.0, "condensed {axes} vs {bold}");
    let from_style = width(json!({"font": family}), &[json!({"fontStyle": CONDENSED}), json!({"weight": 700})]);
    assert!(same(from_style, axes), "{from_style} vs {axes}");
    // A static face has the weight 600, but not the width.
    let semibold = width(json!({"font": family, "weight": 600}), &[]);
    let condensed = width(json!({"font": family}), &[json!({"fontStyle": CONDENSED}), json!({"weight": 600})]);
    assert!(condensed < semibold - 1.0, "{condensed} vs {semibold}");
    // Naming the family again with the weight is no other font, at first or later.
    for steps in [vec![json!({"fontStyle": CONDENSED})], vec![json!({"fontStyle": CONDENSED}), json!({"weight": 700})]] {
        let named = width(json!({"font": family}), &[steps, vec![json!({"font": family, "weight": 600})]].concat());
        assert!(same(named, condensed), "{named} vs {condensed}");
    }
    // Another listed style brings its own width.
    let back = width(json!({"font": family}), &[json!({"fontStyle": CONDENSED}), json!({"weight": 700}), json!({"fontStyle": "Bold"})]);
    assert!(same(back, bold), "{back} vs {bold}");
    // So does a static one, also for the weights chosen after it.
    let extra = width(json!({"font": family, "weight": 800}), &[]);
    let after_static = [json!({"fontStyle": CONDENSED}), json!({"weight": 700}), json!({"fontStyle": "Regular"}), json!({"weight": 800})];
    let back = width(json!({"font": family}), &after_static);
    assert!(same(back, extra), "{back} vs {extra}");
    // One request naming the family, a style and a weight starts from that style's width.
    let instance = json!({"font": format!("{}-LightCondensed", family.replace(' ', ""))});
    let back = width(instance, &[json!({"font": family, "fontStyle": "Regular", "weight": 700})]);
    assert!(same(back, bold), "{back} vs {bold}");
    // A face chosen by its PostScript name brings its own width too.
    let regular = format!("{}-400", family.replace(' ', ""));
    let after_name = [json!({"fontStyle": CONDENSED}), json!({"weight": 700}), json!({"postscriptName": regular}), json!({"weight": 800})];
    let back = width(json!({"font": family}), &after_name);
    assert!(same(back, extra), "{back} vs {extra}");
    // So does another family.
    let other = "Mixed Weight Width Other";
    install(vec![variable_face(other)]);
    let expected = width(json!({"font": other, "weight": 700}), &[]);
    let moved = width(json!({"font": family}), &[json!({"fontStyle": CONDENSED}), json!({"weight": 700}), json!({"font": other})]);
    assert!(same(moved, expected), "{moved} vs {expected}");
    // The settings kept for new type follow the same rule.
    let kept = |props: Value| {
        let mut axes = json!({"wdth": 75, "wght": 500}).as_object().unwrap().clone();
        crate::type_cmds::drop_replaced_shape_axes(family, &props, &mut axes);
        axes.keys().cloned().collect::<Vec<_>>()
    };
    assert_eq!(kept(json!({"fontStyle": "Regular"})), ["wght"]);
    assert_eq!(kept(json!({"font": other})), ["wght"]);
    assert_eq!(kept(json!({"font": family})), ["wdth", "wght"]);
}

/// A variable face alone: its own style is not drawn at the width an earlier style left.
#[test]
fn a_variable_familys_own_style_brings_its_own_width() {
    let family = "Mixed Weight Alone";
    install(vec![variable_face(family)]);
    let regular = width(json!({"font": family}), &[]);
    let back = width(json!({"font": family}), &[json!({"fontStyle": CONDENSED}), json!({"weight": 700}), json!({"fontStyle": "Regular"})]);
    assert!(same(back, regular), "{back} vs {regular}");
    // The optical size keeps following the type size: no instance is pinned by its name.
    let (style, _) = drawn(json!({"font": family}), &[json!({"fontStyle": "Bold"})]);
    assert_eq!((style.postscript_name, style.weight), (None, 700));
}

/// A condensed static face gives way only to a variable face that is as condensed.
#[test]
fn a_condensed_static_face_keeps_its_width_at_another_weight() {
    for (family, widths, reaches) in [("Mixed Weight Narrow", [75.0, 100.0, 100.0], true), ("Mixed Weight Wide", [100.0, 100.0, 125.0], false)] {
        // Other advances than the normal 400 face, so the laid out width tells the two apart.
        let mut condensed = static_face(&INTER_MEDIUM, family, 401);
        let mut parts = tables(&condensed);
        // usWidthClass 3: 75 %.
        parts.iter_mut().find(|(tag, _)| tag == b"OS/2").unwrap().1[6..8].copy_from_slice(&3u16.to_be_bytes());
        condensed = font_of(parts);
        install(vec![static_face(&INTER_REGULAR, family, 400), condensed, variable_face_over(family, b"wdth", widths, widths[0])]);
        let named = json!({"font": format!("{}-401", family.replace(' ', ""))});
        let regular = width(named.clone(), &[]);
        let heavy = width(named, &[json!({"variations": {"wght": 900}})]);
        if reaches {
            let axes = width(json!({"font": family}), &[json!({"variations": {"wght": 900, "wdth": 75}})]);
            assert!(same(heavy, axes) && !same(heavy, regular), "{family}: {heavy} vs {axes}, regular {regular}");
        } else {
            assert!(same(heavy, regular), "{family}: no face has both, the condensed one stays: {heavy} vs {regular}");
        }
    }
}

/// An instance keeps its width and slant past its face's weights: a variable face that lacks them
/// does not replace it.
#[test]
fn a_weight_override_keeps_the_instances_width_and_slant() {
    for (family, second, range, light) in
        [("Mixed Weight Reach Width", b"wdth", [75.0, 100.0, 100.0], 75.0), ("Mixed Weight Reach Slant", b"slnt", [-10.0, 0.0, 0.0], -5.0)]
    {
        // The first face stops at weight 500; the other reaches 900 with neither axis.
        let mut narrow = tables(&variable_face_over(family, second, range, light));
        narrow.iter_mut().find(|(tag, _)| tag == b"fvar").unwrap().1[28..32].copy_from_slice(&(500_i32 << 16).to_be_bytes());
        install(vec![font_of(narrow), variable_face_named(family, "Other", b"GRAD", [0.0; 3], 0.0)]);
        let named = json!({"font": format!("{}-LightCondensed", family.replace(' ', ""))});
        let clamped = width(named.clone(), &[json!({"variations": {"wght": 500}})]);
        let heavy = width(named, &[json!({"variations": {"wght": 900}})]);
        assert!(same(heavy, clamped), "{family}: {heavy} vs {clamped}");
    }
}

/// The normal width of an instance is kept too when the face's own default is another one.
#[test]
fn a_weight_change_keeps_a_normal_width_that_is_not_the_default() {
    let family = "Mixed Weight Extended";
    install(vec![variable_face_over(family, b"wdth", [100.0, 125.0, 125.0], 100.0)]);
    let axes = width(json!({"font": family}), &[json!({"variations": {"wght": 700, "wdth": 100}})]);
    let default = width(json!({"font": family, "weight": 700}), &[]);
    assert!(!same(axes, default), "the axis shows: {axes} vs {default}");
    let kept = width(json!({"font": format!("{}-LightCondensed", family.replace(' ', ""))}), &[json!({"weight": 700})]);
    assert!(same(kept, axes), "{kept} vs {axes}, default {default}");
}

/// An upright variable face that slants through an axis draws italic type slanted forward.
#[test]
fn an_italic_weight_uses_the_slant_axis() {
    for (family, mut faces) in [("Mixed Weight Slant", statics("Mixed Weight Slant")), ("Alone Weight Slant", Vec::new())] {
        faces.push(variable_face_over(family, b"slnt", [-10.0, 0.0, 0.0], -5.0));
        install(faces);
        let upright = width(json!({"font": family, "weight": 900}), &[]);
        let axes = width(json!({"font": family}), &[json!({"variations": {"wght": 900, "slnt": -10}})]);
        assert!(!same(axes, upright), "the axis shows: {axes} vs {upright}");
        let italic = width(json!({"font": family, "weight": 900, "italic": true}), &[]);
        assert!(same(italic, axes), "{family}: {italic} vs {axes}, upright {upright}");
        // An instance has its own slant, by either name, and keeps it at another weight.
        let half = width(json!({"font": family}), &[json!({"variations": {"wght": 900, "slnt": -5}})]);
        let named = json!({"font": format!("{}-LightCondensed", family.replace(' ', ""))});
        for (start, style) in [(json!({"font": family}), json!({"fontStyle": CONDENSED})), (named, json!({"size": 40}))] {
            let slanted = width(start.clone(), &[style.clone(), json!({"weight": 900})]);
            assert!(same(slanted, half) && !same(half, axes), "{family}: {slanted} vs {half}");
            let off = width(start, &[style, json!({"weight": 900, "italic": false})]);
            assert!(same(off, upright), "{family}: italic off: {off} vs {upright}");
        }
    }
}

/// The slant decides before the weight: an upright variable face does not replace a static italic
/// one, and beside an italic variable face the weight comes from that one.
#[test]
fn a_weight_change_keeps_the_italic() {
    let family = "Mixed Weight Italic";
    let mut faces = statics(family);
    // Named apart from the upright 400 face, which a shared PostScript name would select.
    faces.push(slanted(static_face(&INTER_SEMIBOLD, family, 401)));
    faces.push(variable_face(family));
    install(faces);
    let italic = json!({"font": family, "italic": true, "weight": 401});
    let (style, regular) = drawn(italic.clone(), &[]);
    assert!(style.italic);
    let heavy = width(italic.clone(), &[json!({"weight": 900})]);
    assert!(same(heavy, regular), "the static italic stays: {heavy} vs {regular}");
    let upright = width(json!({"font": family, "weight": 900}), &[]);
    assert!(upright > heavy + 1.0, "the upright variable face draws upright type: {upright} vs {heavy}");
    install(vec![slanted(variable_face(family))]);
    let (style, heavy) = drawn(italic, &[json!({"weight": 900})]);
    assert!(style.italic && heavy > regular + 1.0, "{heavy} vs {regular}: {style:?}");
}
