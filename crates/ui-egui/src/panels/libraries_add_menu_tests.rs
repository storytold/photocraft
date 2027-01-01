//! #31324: the + button of the Libraries panel adds what the active layer has to the open library.

use egui::Key;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_engine::preset_store::MemBackend;
use serde_json::json;

use super::libraries_panel_tests::{H, click, enabled, harness, run, shown};

const ADD: &str = "Add elements";

/// An open library, and with `document` a red pixel layer, `Box`, under the black 48 px type layer `Hello`.
fn library(document: bool) -> H {
    let mut h = harness(&MemBackend::default(), document);
    if document {
        run(&mut h, "layer.new.layer", json!({"name": "Box"}));
        run(&mut h, "select.rect", json!({"x": 10, "y": 10, "width": 40, "height": 10}));
        run(&mut h, "edit.fill", json!({"color": "#ff0000"}));
        run(&mut h, "type.create", json!({"text": "Hello", "x": 5, "y": 50, "size": 48, "color": "#000000"}));
    }
    run(&mut h, "tools.setColors", json!({"foreground": "#ff8000"}));
    run(&mut h, "library.create", json!({"name": "Mine"}));
    click(&mut h, Role::ListItem, "Mine");
    h
}

/// The rows of the button's menu, which stays open.
fn rows(h: &mut H) -> Vec<String> {
    let all = |h: &H| h.query_all_by_role(Role::MenuItem).filter_map(|node| node.accesskit_node().label()).collect::<Vec<_>>();
    let menu_bar = all(h);
    click(h, Role::Button, ADD);
    h.run_steps(4);
    all(h).into_iter().filter(|row| !menu_bar.contains(row)).collect()
}

fn pick(h: &mut H, row: &str) {
    click(h, Role::Button, ADD);
    h.run_steps(4);
    h.get_by_role_and_label(Role::MenuItem, row).click();
    h.run_steps(8);
}

fn each(h: &mut H, field: &str) -> Vec<String> {
    let reply = run(h, "library.get", json!({"library": "Mine"}));
    reply["items"].as_array().unwrap().iter().map(|item| item[field].as_str().unwrap().to_owned()).collect()
}

fn names(h: &mut H) -> Vec<String> {
    each(h, "name")
}

fn select(h: &mut H, layer: &str) {
    run(h, "layer.select", json!({"layer": layer}));
}

#[test]
fn the_menu_offers_what_the_layer_has() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = library(true);
    assert_eq!(rows(&mut h), ["Text color", "Foreground color", "Character style", "Graphic", "Add all"]);
    h.key_press(Key::Escape);
    h.run_steps(4);
    select(&mut h, "Box");
    assert_eq!(rows(&mut h), ["Foreground color", "Graphic", "Add all"]);
    h.key_press(Key::Escape);
    h.run_steps(4);
    run(&mut h, "layer.layerStyle.stroke", json!({"size": 3, "color": "#00ff00"}));
    assert_eq!(rows(&mut h), ["Layer effect stroke color", "Foreground color", "Layer style", "Graphic", "Add all"]);
    h.key_press(Key::Escape);
    h.run_steps(4);
    run(&mut h, "layer.new.layer", json!({"name": "Blank"}));
    assert_eq!(rows(&mut h), ["Foreground color"], "it has no picture yet");
    h.key_press(Key::Escape);
    h.run_steps(4);
    for (first, second) in [("Blank", "Box"), ("Box", "Blank")] {
        select(&mut h, first);
        run(&mut h, "layer.select", json!({"layer": second, "mode": "add"}));
        let rows = rows(&mut h);
        assert!(rows.ends_with(&["Graphic".into(), "Add all".into()]), "{second} is active, and Box has a picture: {rows:?}");
        h.key_press(Key::Escape);
        h.run_steps(4);
    }
    // Blank is active and has only the foreground color, the graphic is of both.
    pick(&mut h, "Add all");
    assert_eq!(each(&mut h, "type"), ["color", "graphic"]);
}

/// The library takes assets while the picture is compared with the original, as nothing of that changes the picture.
#[test]
fn it_adds_while_the_picture_is_compared_with_the_original() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = library(true);
    crate::canvas::compare_split::command(h.state_mut(), &json!({"on": true})).unwrap();
    h.run_steps(4);
    pick(&mut h, "Foreground color");
    assert!(crate::canvas::compare_split::on(h.state()));
    assert_eq!(names(&mut h), ["#FF8000"]);
}

#[test]
fn each_row_adds_one_asset_and_add_all_everything() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = library(true);
    let document = |h: &H| {
        let state = h.state().session.active().unwrap();
        (state.doc.layers.clone(), state.history.past_len())
    };
    let before = document(&h);
    pick(&mut h, "Foreground color");
    pick(&mut h, "Add all");
    let font = names(&mut h).remove(3);
    assert_eq!(names(&mut h), ["#FF8000", "#000000", "#FF8000", font.as_str(), "Hello"], "a color can be there twice");
    assert!(before == document(&h), "the document is as it was");
    assert!(["Colors", "Character styles", "Graphics"].iter().all(|title| shown(&h, title)));

    select(&mut h, "Box");
    run(&mut h, "layer.layerStyle.stroke", json!({"size": 3, "color": "#00ff00"}));
    for row in ["Layer effect stroke color", "Layer style", "Graphic"] {
        pick(&mut h, row);
    }
    assert_eq!(names(&mut h)[5..], ["#00FF00", "Box", "Box"]);
    assert_eq!(each(&mut h, "type")[5..], ["color", "layerStyle", "graphic"]);
}

/// With two strokes, one of them hidden, the color is that of the one to see.
#[test]
fn the_stroke_color_is_that_of_a_visible_stroke() {
    let mut h = library(true);
    select(&mut h, "Box");
    for color in ["#00ff00", "#0000ff"] {
        run(&mut h, "layer.layerStyle.stroke", json!({"size": 3, "color": color, "add": true}));
    }
    for hidden in [0, 1] {
        run(&mut h, "layer.setEffectsVisible", json!({"index": hidden, "visible": false}));
        run(&mut h, "library.add", json!({"library": "Mine", "type": "strokeColor"}));
        run(&mut h, "layer.setEffectsVisible", json!({"index": hidden, "visible": true}));
    }
    assert_eq!(names(&mut h), ["#0000FF", "#00FF00"]);
}

/// An empty group has no picture: Add all says so and adds none of the others.
#[test]
fn add_all_adds_everything_or_nothing() {
    let mut h = library(true);
    run(&mut h, "layer.new.group", json!({"name": "Empty"}));
    // An empty group has no graphic, and a layer that is not there has nothing.
    for request in [json!({"library": "Mine", "type": "all"}), json!({"library": "Mine", "type": "all", "layer": "Box", "layers": [999_999]})] {
        assert!(h.state_mut().run("library.add", request).is_err());
        assert_eq!(names(&mut h), Vec::<String>::new());
    }
}

#[test]
fn the_button_needs_a_document() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    assert!(!enabled(&library(false), ADD));
    assert!(enabled(&library(true), ADD));
}
