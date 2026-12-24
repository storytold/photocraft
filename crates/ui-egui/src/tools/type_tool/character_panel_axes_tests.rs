//! The Character controls' variable-font axes (#12658): they show the axis values a type layer stores, also after the
//! layer was moved and selected again, so the settings do not read as undone and an axis edit starts from them. Where
//! the selected layers differ on an axis, that axis is mixed and left out of the shared values.

use craft::behavior::{EditEvent, Mixed};
use craft::text::ui::character::CharacterChange;
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;

const WGHT: [u8; 4] = *b"wght";
const WDTH: [u8; 4] = *b"wdth";

/// Axis values by tag, as the Character controls hold them.
type AxisValues = Vec<([u8; 4], f32)>;

fn new_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.sync_views();
    app.ui.tool = crate::state::Tool::Type;
    app
}

/// A type layer whose text sets the axes `variations` (`{"wght": 650}`), made through the type command.
fn layer_with_axes(app: &mut PhotocraftApp, y: u32, variations: serde_json::Value) -> LayerId {
    let made = app.run("type.create", json!({"text": "Axes", "font": "Inter", "size": 24, "x": 40, "y": y, "variations": variations})).unwrap();
    LayerId(made["layer"].as_u64().unwrap())
}

fn select(app: &mut PhotocraftApp, id: LayerId, mode: &str) {
    app.run("layer.select", json!({"layer": id.0, "mode": mode})).unwrap();
}

/// The axis values the Character controls show, and the axes they show as mixed.
fn shown_axes(app: &PhotocraftApp) -> (AxisValues, Vec<[u8; 4]>) {
    let values = super::values::character_values(app);
    (values.axes.unwrap_or_default(), values.mixed_axes)
}

fn value_of(axes: &[([u8; 4], f32)], tag: [u8; 4]) -> Option<f32> {
    axes.iter().find(|(t, _)| *t == tag).map(|(_, v)| *v)
}

#[test]
fn the_axes_show_the_layers_stored_values_after_a_move_and_a_reselect() {
    let mut app = new_app();
    let styled = layer_with_axes(&mut app, 80, json!({"wght": 650, "wdth": 80}));
    let other = layer_with_axes(&mut app, 240, json!({}));
    select(&mut app, styled, "replace");
    let (axes, mixed) = shown_axes(&app);
    assert_eq!(value_of(&axes, WGHT), Some(650.0), "the stored weight axis shows: {axes:?}");
    assert_eq!(value_of(&axes, WDTH), Some(80.0), "the stored width axis shows: {axes:?}");
    assert!(mixed.is_empty(), "one layer mixes nothing: {mixed:?}");

    app.run("layer.translate", json!({"dx": 30, "dy": 12})).unwrap();
    select(&mut app, other, "replace");
    select(&mut app, styled, "replace");
    let (axes, _) = shown_axes(&app);
    assert_eq!(value_of(&axes, WGHT), Some(650.0), "moved and selected again, the weight axis still shows: {axes:?}");
    assert_eq!(value_of(&axes, WDTH), Some(80.0), "moved and selected again, the width axis still shows: {axes:?}");
}

#[test]
fn an_axis_the_selected_layers_set_differently_shows_mixed_and_the_shared_one_shows_its_value() {
    let mut app = new_app();
    let light = layer_with_axes(&mut app, 80, json!({"wght": 300, "wdth": 80}));
    let heavy = layer_with_axes(&mut app, 240, json!({"wght": 800, "wdth": 80}));
    select(&mut app, light, "replace");
    select(&mut app, heavy, "add");
    let (axes, mixed) = shown_axes(&app);
    assert!(mixed.contains(&WGHT), "the weights differ: {mixed:?}");
    assert_eq!(value_of(&axes, WGHT), None, "a mixed axis holds no shared value, so an edit of another axis leaves it: {axes:?}");
    assert_eq!(value_of(&axes, WDTH), Some(80.0), "both layers share the width: {axes:?}");
    assert!(!mixed.contains(&WDTH), "{mixed:?}");
}

// A family picked in the Character controls brings its own width (#27104): the settings kept for new type drop the
// `wdth` the last family had, which the picker's own write of the tool's family must not hide.

/// Table tags and bytes of a single-face font.
fn font_tables(font: &[u8]) -> Vec<([u8; 4], Vec<u8>)> {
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

/// The bundled Inter Regular renamed into `family`, made a variable face with a `wght` axis (100-900) and a `wdth` axis
/// (75-100). The outlines do not vary: only the axes the family offers matter here.
fn width_face(family: &str) -> Vec<u8> {
    let source: &[u8] = &photocraft_text::fonts::INTER_REGULAR;
    let ps = format!("{}-Regular", family.replace(' ', ""));
    let names = [(1u16, family), (2, "Regular"), (6, ps.as_str()), (16, family), (17, "Regular"), (256, "Weight"), (257, "Width")];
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
    // Header, then two 20-byte axes and no instances.
    let mut fvar: Vec<u8> = [1u16, 0, 16, 2, 2, 20, 0, 8].iter().flat_map(|v| v.to_be_bytes()).collect();
    for (tag, range, name_id) in [(b"wght", [100.0, 400.0, 900.0], 256u16), (b"wdth", [75.0, 100.0, 100.0], 257)] {
        fvar.extend(tag);
        range.iter().for_each(|v| fvar.extend(fixed(*v)));
        fvar.extend([0, 0]);
        fvar.extend(name_id.to_be_bytes());
    }
    let mut tables: Vec<_> = font_tables(source).into_iter().filter(|(tag, _)| tag != b"name" && tag != b"fvar").collect();
    tables.push((*b"name", name));
    tables.push((*b"fvar", fvar));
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

fn width_app(from: &str) -> Box<PhotocraftApp> {
    {
        let mut text = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
        for family in [FIRST, SECOND] {
            if !text.fonts.has_family(family) {
                assert!(!text.fonts.register_font_data(width_face(family)).is_empty(), "the test face is registered");
            }
        }
    }
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.sync_views();
    app.ui.tool = crate::state::Tool::Type;
    let options = &mut app.ui.tool_options;
    options.type_font = from.into();
    options.type_style = "Regular".into();
    options.type_style_defaults.insert("variations".into(), json!({"wdth": 75, "wght": 500}));
    app
}

const FIRST: &str = "Width Default A";
const SECOND: &str = "Width Default B";

fn pick(app: &mut PhotocraftApp, family: &str) {
    let event = EditEvent::set(Mixed::Same(CharacterChange::Family(FIRST.into())), CharacterChange::Family(family.into()), "Font".into(), None);
    super::values::apply_character_events(app, &[event]);
}

fn kept(app: &PhotocraftApp) -> Vec<String> {
    let axes = app.ui.tool_options.type_style_defaults.get("variations").and_then(serde_json::Value::as_object).unwrap();
    axes.keys().cloned().collect()
}

#[test]
fn picking_another_family_drops_the_saved_width() {
    let mut app = width_app(FIRST);
    pick(&mut app, SECOND);
    assert_eq!(app.ui.tool_options.type_font, SECOND);
    assert_eq!(kept(&app), ["wght"], "new type does not start in the last family's width");
}

#[test]
fn picking_the_same_family_keeps_the_saved_width() {
    let mut app = width_app(FIRST);
    pick(&mut app, FIRST);
    assert_eq!(kept(&app), ["wdth", "wght"]);
}
