//! #31325: a click on a color, a layer style or a character style in the Libraries panel applies it to the selected layer.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton};
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_doc::{Effect, Layer, LayerContent};
use photocraft_engine::preset_store::{MemBackend, PresetStoreExt as _};
use serde_json::json;

use super::libraries_panel_tests::{H, click, harness_at, run, tile};
use crate::color_picker_ui::testing::set_color;

/// An open library with the color `Sea` (#2980b9), the layer style `Outline` (a green stroke) and the character style `Title`
/// (48 px, black). The document has the pixel layer `Box`, which wears a red stroke, under the type layer `Hello` (20 px, orange).
fn library(document: bool) -> H {
    library_at(document, 0.25)
}

fn library_at(document: bool, seconds: f32) -> H {
    let mut h = harness_at(&MemBackend::default(), true, seconds);
    run(&mut h, "library.create", json!({"name": "Mine"}));
    run(&mut h, "library.add", json!({"library": "Mine", "type": "color", "color": "#2980b9", "name": "Sea"}));
    run(&mut h, "layer.new.layer", json!({"name": "Styled"}));
    run(&mut h, "layer.layerStyle.stroke", json!({"size": 5, "color": "#00ff00"}));
    run(&mut h, "library.add", json!({"library": "Mine", "type": "layerStyle", "name": "Outline"}));
    run(&mut h, "type.create", json!({"text": "Title", "x": 5, "y": 50, "size": 48, "color": "#000000"}));
    run(&mut h, "library.add", json!({"library": "Mine", "type": "characterStyle", "name": "Title"}));
    run(&mut h, "file.close", json!({}));
    if document {
        run(&mut h, "file.new", json!({"width": 80, "height": 60}));
        run(&mut h, "layer.new.layer", json!({"name": "Box"}));
        run(&mut h, "select.rect", json!({"x": 10, "y": 10, "width": 40, "height": 10}));
        run(&mut h, "edit.fill", json!({"color": "#ffffff"}));
        run(&mut h, "select.deselect", json!({}));
        run(&mut h, "layer.layerStyle.stroke", json!({"size": 2, "color": "#ff0000"}));
        run(&mut h, "type.create", json!({"text": "Hello", "x": 5, "y": 40, "size": 20, "color": "#ff8000"}));
    }
    run(&mut h, "tools.setColors", json!({"foreground": "#ffffff", "background": "#ffff00"}));
    click(&mut h, Role::ListItem, "Mine");
    h
}

fn select(h: &mut H, layer: &str) {
    run(h, "layer.select", json!({"layer": layer}));
}

fn press(h: &mut H, name: &str, button: PointerButton, modifiers: Modifiers) {
    let at = tile(h, name).center();
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button, pressed, modifiers });
        h.run_steps(1);
    }
}

fn pick(h: &mut H, name: &str) {
    press(h, name, PointerButton::Primary, Modifiers::NONE);
    h.run_steps(4);
}

/// The rows of the menu a right click on `name` opens.
fn menu(h: &mut H, name: &str) -> Vec<String> {
    let all = |h: &H| h.query_all_by_role(Role::MenuItem).filter_map(|node| node.accesskit_node().label()).collect::<Vec<_>>();
    let menu_bar = all(h).len();
    press(h, name, PointerButton::Secondary, Modifiers::NONE);
    h.run_steps(4);
    all(h).split_off(menu_bar)
}

fn choose(h: &mut H, name: &str, row: &str) {
    menu(h, name);
    // The menu bar can have a menu of that name, too.
    h.get_all_by_role_and_label(Role::MenuItem, row).next_back().unwrap().click();
    h.run_steps(6);
}

fn colors(h: &H) -> [[u8; 3]; 2] {
    let tools = &h.state().session.tools;
    [tools.foreground, tools.background].map(|c| [c[0], c[1], c[2]].map(|v| (v * 255.0).round() as u8))
}

const WHITE: [u8; 3] = [255; 3];
const YELLOW: [u8; 3] = [255, 255, 0];
const SEA: [u8; 3] = [0x29, 0x80, 0xb9];

fn layer(h: &H, name: &str) -> Layer {
    let doc = &h.state().session.active().unwrap().doc;
    doc.layers.iter().find(|layer| layer.name == name).unwrap().clone()
}

/// The size of the type layer `name`, and its color.
fn text(h: &H, name: &str) -> (f32, [u8; 3]) {
    let LayerContent::Text(text) = layer(h, name).content else { panic!("a type layer") };
    let runs = text.char_runs();
    let style = &runs[0].style;
    assert_eq!(runs.len(), 1);
    (style.size_pt, style.color.to_rgb().map(|v| (v * 255.0).round() as u8))
}

/// How many history states there are, and what the last is called.
fn history(h: &H) -> (usize, String) {
    let history = &h.state().session.active().unwrap().history;
    (history.past_len(), history.undo_label().unwrap_or_default().to_owned())
}

#[test]
fn a_color_goes_to_the_foreground_and_to_selected_type() {
    let mut h = library(true);
    select(&mut h, "Box");
    let (before, states) = (layer(&h, "Box"), history(&h));
    pick(&mut h, "Sea");
    assert_eq!(colors(&h), [SEA, YELLOW]);
    assert!(before == layer(&h, "Box") && states == history(&h), "a pixel layer takes no color");

    run(&mut h, "tools.setColors", json!({"foreground": "#ffffff"}));
    select(&mut h, "Hello");
    let (states, _) = history(&h);
    press(&mut h, "Sea", PointerButton::Primary, Modifiers::ALT);
    h.run_steps(4);
    assert_eq!(colors(&h), [SEA, YELLOW], "Alt leaves the background alone too");
    assert_eq!((text(&h, "Hello"), history(&h)), ((20.0, SEA), (states + 1, "Set color".into())));
    pick(&mut h, "Sea");
    assert_eq!(history(&h).0, states + 1, "nothing is left to change");

    let mut h = library(false);
    pick(&mut h, "Sea");
    assert_eq!(colors(&h), [SEA, YELLOW]);
}

/// Applying changes the picture, so a comparison with the original holds it back.
#[test]
fn nothing_is_applied_while_the_picture_is_compared_with_the_original() {
    let mut h = library(true);
    select(&mut h, "Hello");
    crate::canvas::compare_split::command(h.state_mut(), &json!({"on": true})).unwrap();
    h.run_steps(4);
    let before = (text(&h, "Hello"), colors(&h), history(&h));
    pick(&mut h, "Sea");
    assert!(crate::canvas::compare_split::on(h.state()));
    assert_eq!((text(&h, "Hello"), colors(&h), history(&h)), before);
}

/// The arrow keys go through the assets, Space uses the one they are on. A screen reader's click is a click.
#[test]
fn the_keyboard_selects_without_applying_and_space_applies() {
    let mut h = library(false);
    run(&mut h, "library.add", json!({"library": "Mine", "type": "color", "color": "#010203", "name": "Night"}));
    pick(&mut h, "Night");
    h.key_press(Key::ArrowLeft);
    h.run_steps(4);
    assert_eq!(colors(&h)[0], [1, 2, 3]);
    h.key_press(Key::Space);
    h.run_steps(4);
    assert_eq!(colors(&h)[0], SEA);

    let night = |node: &egui_kittest::Node<'_>| node.accesskit_node().label().is_some_and(|label| label.starts_with("Night"));
    h.get_by_role_and_label(Role::TabPanel, "Libraries").query_all_by_role(Role::ListItem).find(night).unwrap().click_accesskit();
    h.run_steps(4);
    assert_eq!(colors(&h)[0], [1, 2, 3]);
}

#[test]
fn a_double_click_edits_the_color_here_and_in_the_library() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    // Fast enough for two clicks to be a double click.
    let mut h = library_at(true, 1.0 / 60.0);
    // The foreground's own picker would fill it.
    run(&mut h, "shape.create", json!({"kind": "rect", "rect": [50, 40, 20, 10], "fill": "#ff0000"}));
    h.state_mut().ui.tool = crate::state::Tool::Rectangle;
    let shape = |h: &H| h.state().session.active().unwrap().doc.layers.last().unwrap().content.clone();
    let filled = shape(&h);
    let stored = |h: &mut H| run(h, "library.get", json!({"library": "Mine"}))["items"][0]["hex"].as_str().unwrap().to_owned();
    for (button, hex) in [("Cancel", "#2980b9"), ("OK", "#102030")] {
        press(&mut h, "Sea", PointerButton::Primary, Modifiers::NONE);
        press(&mut h, "Sea", PointerButton::Primary, Modifiers::NONE);
        h.run_steps(20);
        let picker = *h.state().color_targets.keys().next().expect("the picker is open");
        set_color(h.state_mut(), picker, "#102030");
        h.get_by_role_and_label(Role::Button, button).click();
        h.run_steps(20);
        assert_eq!(stored(&mut h), hex, "{button}");
    }
    assert_eq!(colors(&h), [[0x10, 0x20, 0x30], YELLOW]);
    assert!(filled == shape(&h));
}

/// The picker shows colors in RGB, but a color keeps its own values, also those no screen can show.
#[test]
fn ok_without_a_change_leaves_a_color_as_it_is() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = library(true);
    let colors = [("Ink", json!({"model": "cmyk", "values": [100, 0, 50, 0]})), ("Deep", json!({"model": "lab", "values": [40, 90, -100]}))];
    for (name, color) in colors.into_iter().chain([("Mist", json!({"model": "gray", "values": [30]}))]) {
        run(&mut h, "library.add", json!({"library": "Mine", "type": "color", "color": color, "name": name}));
        let asset = |h: &H| {
            let libraries = h.state().session.libraries().unwrap();
            let library = libraries.list().unwrap().found.remove(0).id;
            libraries.items(&library).unwrap().found.into_iter().find(|item| item.name == name).unwrap().asset
        };
        let before = asset(&h);
        choose(&mut h, name, "Edit");
        h.run_steps(20);
        h.get_by_role_and_label(Role::Button, "OK").click();
        h.run_steps(20);
        assert!(h.state().color_targets.is_empty() && asset(&h) == before, "{name}");
    }
}

#[test]
fn the_menus_start_with_what_the_asset_can_do() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = library(true);
    for (name, rows) in [("Sea", &["Set color", "Apply color overlay", "Edit"][..]), ("Title", &["Apply character style"]), ("Outline", &["Apply layer style"])]
    {
        assert_eq!(menu(&mut h, name), rows);
        h.key_press(Key::Escape);
        h.run_steps(6);
    }
    assert_eq!(colors(&h), [WHITE, YELLOW], "a right click applies nothing");
}

#[test]
fn a_color_overlay_keeps_the_stroke() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = library(true);
    select(&mut h, "Box");
    let ((states, _), stroke) = (history(&h), layer(&h, "Box").effects.items);
    choose(&mut h, "Sea", "Apply color overlay");
    let effects = layer(&h, "Box").effects.items;
    let overlay = effects.iter().find_map(|effect| if let Effect::ColorOverlay { common, color } = effect { Some((common, color)) } else { None }).unwrap();
    assert!(effects.len() == 2 && effects.contains(&stroke[0]));
    assert_eq!((overlay.0.opacity, overlay.1.to_rgba8()[..3].to_vec()), (1.0, SEA.to_vec()));
    assert_eq!(history(&h), (states + 1, "Apply color overlay".into()));
    assert_eq!(colors(&h), [WHITE, YELLOW]);
}

#[test]
fn a_layer_style_replaces_the_effects() {
    let mut h = library(true);
    select(&mut h, "Box");
    run(&mut h, "layer.layerStyle.colorOverlay", json!({"color": "#123456"}));
    let (states, _) = history(&h);
    pick(&mut h, "Outline");
    let effects = layer(&h, "Box").effects.items;
    assert!(matches!(&effects[..], [Effect::Stroke(stroke)] if stroke.size == 5.0), "{effects:?}");
    assert_eq!(history(&h), (states + 1, "Apply Style".into()));
}

/// The document has no such style, and gets none.
#[test]
fn a_character_style_sets_the_size_and_the_color() {
    let mut h = library(true);
    select(&mut h, "Hello");
    let (states, _) = history(&h);
    assert_eq!(text(&h, "Hello"), (20.0, [255, 128, 0]));
    pick(&mut h, "Title");
    assert_eq!(text(&h, "Hello"), (48.0, [0; 3]));
    assert_eq!(history(&h), (states + 1, "Apply character style".into()));
}
