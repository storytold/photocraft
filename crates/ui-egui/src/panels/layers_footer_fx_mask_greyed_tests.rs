//! #31405: the Layers panel's layer style and mask buttons are greyed with several layers selected and on a layer with
//! Lock All, as in the reference application, and live on one unlocked layer of any kind. The real window, the real
//! pointer.

use egui::Modifiers;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use serde_json::{Value, json};

use crate::layers_panel_nodes::{H, click, harness, name_point};

const STYLE: &str = "Add a layer style";

/// The window on a document with the pixel layer "Pixels", active, over the Background, after the `setup` commands.
fn window(setup: &[(&str, Value)]) -> H {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Pixels"})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    for (id, params) in setup {
        s.execute(id, params.clone()).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    harness(s)
}

/// The history's length and how many layers have a mask.
fn state(h: &H) -> (usize, usize) {
    let st = h.state().session.active().unwrap();
    (st.history.past_len(), st.doc.walk().iter().filter(|(_, _, l)| l.mask.is_some()).count())
}

/// Whether the fx and the mask button are live: each reports so, and a click on it does its work or nothing.
fn live(h: &mut H) -> (bool, bool) {
    let style = h.get_by_role_and_label(Role::Button, STYLE);
    let (style_live, at) = (!style.accesskit_node().is_disabled(), style.rect().center());
    click(h, at, Modifiers::NONE);
    assert_eq!(h.query_all_by_label("Drop Shadow…").next().is_some(), style_live, "the effect list opens only from a live button");
    h.key_press(egui::Key::Escape);
    h.run_steps(4);

    let before = state(h);
    let mask = h
        .query_all_by_role(Role::Button)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with("Add a mask")))
        .expect("the footer shows the mask button");
    let (mask_live, at) = (!mask.accesskit_node().is_disabled(), mask.rect().center());
    click(h, at, Modifiers::NONE);
    let made = usize::from(mask_live);
    assert_eq!(state(h), (before.0 + made, before.1 + made), "one mask from a live button, nothing from a greyed one");
    (style_live, mask_live)
}

#[test]
fn several_selected_layers_grey_both_buttons_until_one_is_left() {
    let mut h = window(&[("type.create", json!({"x": 100, "y": 60, "text": "Hello", "size": 20, "name": "Hello"}))]);
    let (pixels, hello) = (name_point(&h, "Pixels"), name_point(&h, "Hello"));
    click(&mut h, pixels, Modifiers::NONE);
    click(&mut h, hello, Modifiers::COMMAND);
    assert_eq!(h.state().session.active().unwrap().selected_layers().len(), 2);
    assert_eq!(live(&mut h), (false, false), "two layers");
    click(&mut h, pixels, Modifiers::NONE);
    assert_eq!(live(&mut h), (true, true), "one of them again");
}

#[test]
fn lock_all_greys_both_buttons_and_a_partial_lock_does_not() {
    let mut h = window(&[("layer.lockLayers", json!({"all": true}))]);
    assert_eq!(live(&mut h), (false, false), "Lock All");
    h.state_mut().run("layer.lockLayers", json!({"all": false})).unwrap();
    h.run_steps(4);
    assert_eq!(live(&mut h), (true, true), "unlocked again");

    let mut h = window(&[("layer.lockLayers", json!({"pixels": true, "position": true}))]);
    assert_eq!(live(&mut h), (true, true), "partial locks");
}

#[test]
fn a_locked_group_around_the_layer_greys_the_mask_button_its_command_refuses() {
    let mut h = window(&[
        ("layer.new.groupFromLayers", json!({})),
        ("layer.lockLayers", json!({"all": true})),
        ("layer.setExpanded", json!({"all": true, "expanded": true})),
        ("layer.select", json!({"name": "Pixels"})),
    ]);
    assert_eq!(live(&mut h), (true, false));
}

#[test]
fn one_unlocked_layer_of_any_kind_keeps_both_live() {
    let kinds = [
        ("type", vec![("type.create", json!({"x": 100, "y": 60, "text": "Hello", "size": 20}))]),
        ("shape", vec![("shape.create", json!({"kind": "rect", "rect": [140, 20, 40, 40], "fill": "#00ff00"}))]),
        ("smart object", vec![("layer.smartObjects.convertToSmartObject", json!({}))]),
        ("group", vec![("layer.new.groupFromLayers", json!({}))]),
    ];
    for (kind, setup) in kinds {
        assert_eq!(live(&mut window(&setup)), (true, true), "{kind}");
    }
}
