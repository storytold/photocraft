//! #31405: the Layers panel's layer style and mask buttons are greyed with several layers selected and on a layer with
//! Lock All, as in the reference application, and live on one unlocked layer of any kind.

use craft::layers::ui::tree::LayerTree;
use egui::Modifiers;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use serde_json::{Value, json};

use super::PhotoLayers;
use crate::PhotocraftApp;
use crate::layers_panel_nodes::{H, click, harness, name_point};

const STYLE: &str = "Add a layer style";

/// A document with the pixel layer "Pixels", active, over the Background, after the `setup` commands.
fn session(setup: &[(&str, Value)]) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Pixels"})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    for (id, params) in setup {
        s.execute(id, params.clone()).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    s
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

/// The buttons follow the selection in the window; which layer greys them is `footer`'s, asked below.
#[test]
fn several_selected_layers_grey_both_buttons_until_one_is_left() {
    let mut h = harness(session(&[("type.create", json!({"x": 100, "y": 60, "text": "Hello", "size": 20, "name": "Hello"}))]));
    let (pixels, hello) = (name_point(&h, "Pixels"), name_point(&h, "Hello"));
    click(&mut h, pixels, Modifiers::NONE);
    click(&mut h, hello, Modifiers::COMMAND);
    assert_eq!(h.state().session.active().unwrap().selected_layers().len(), 2);
    assert_eq!(live(&mut h), (false, false), "two layers");
    click(&mut h, pixels, Modifiers::NONE);
    assert_eq!(live(&mut h), (true, true), "one of them again");
}

/// Lock All greys both, that of a group around the layer the mask button only; a partial lock and the layer's kind
/// grey neither. The mask button is live exactly where its command adds a mask.
#[test]
fn lock_all_greys_the_buttons_and_no_partial_lock_or_layer_kind_does() {
    let locked_group = vec![("layer.new.groupFromLayers", json!({})), ("layer.lockLayers", json!({"all": true})), ("layer.select", json!({"name": "Pixels"}))];
    let cases = [
        ("Lock All", vec![("layer.lockLayers", json!({"all": true}))], (false, false)),
        ("partial locks", vec![("layer.lockLayers", json!({"pixels": true, "position": true}))], (true, true)),
        ("a locked group around it", locked_group, (true, false)),
        ("type", vec![("type.create", json!({"x": 100, "y": 60, "text": "Hello", "size": 20}))], (true, true)),
        ("shape", vec![("shape.create", json!({"kind": "rect", "rect": [140, 20, 40, 40], "fill": "#00ff00"}))], (true, true)),
        ("smart object", vec![("layer.smartObjects.convertToSmartObject", json!({}))], (true, true)),
        ("group", vec![("layer.new.groupFromLayers", json!({}))], (true, true)),
    ];
    for (case, setup, want) in cases {
        let mut app = PhotocraftApp::new(session(&setup), Default::default());
        let st = app.session.active().unwrap();
        let footer = PhotoLayers::new(&app, st, &Default::default(), false, None).footer();
        assert_eq!((footer.style_enabled, footer.mask_label.is_some()), want, "{case}");
        let command = crate::layer_menu_ui::mask_button_command(st.active_layer.and_then(|id| st.doc.layer(id)), false, false).unwrap();
        assert_eq!(app.run(command, json!({})).is_ok(), want.1, "{case}: {command}");
    }
}
