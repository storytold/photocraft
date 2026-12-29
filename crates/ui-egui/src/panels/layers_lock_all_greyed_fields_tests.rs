//! #31168: with a Lock All layer active the Layers panel's blend mode, Opacity and Fill are greyed and take neither
//! clicks nor typing, as in the reference application. Lock All off makes them live again; a partial lock leaves
//! them live. The real window, the real pointer and keys.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::layers_panel_nodes::{H, click, opacity_fill_harness};

const FIELDS: [(Role, &str); 3] = [(Role::ComboBox, "Blend Mode"), (Role::SpinButton, "Opacity"), (Role::SpinButton, "Fill")];

fn set_locks(h: &mut H, locks: Value) {
    h.state_mut().run("layer.setProps", json!({"locks": locks})).unwrap();
    h.run_steps(4);
}

fn assert_disabled(h: &H, want: bool, when: &str) {
    for (role, name) in FIELDS {
        assert_eq!(h.get_by_role_and_label(role, name).accesskit_node().is_disabled(), want, "{name} {when}");
    }
}

/// The active layer's blend mode, opacity and fill, and the History's length.
fn layer_and_history(h: &H) -> (photocraft_doc::BlendMode, f32, f32, usize) {
    let st = h.state().session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    (layer.blend, layer.opacity, layer.fill_opacity, st.history.past_len())
}

/// Double-click the field and type 40, Enter.
fn type_40(h: &mut H, name: &str) {
    let at = h.get_by_role_and_label(Role::SpinButton, name).rect().center();
    click(h, at, Modifiers::NONE);
    click(h, at, Modifiers::NONE);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text("40".into()));
    h.run_steps(3);
    h.key_press(Key::Enter);
    h.run_steps(4);
}

#[test]
fn lock_all_greys_the_fields_and_partial_locks_leave_them_live() {
    let mut h = opacity_fill_harness();
    assert_disabled(&h, false, "on an unlocked layer");
    set_locks(&mut h, json!({"all": true}));
    assert_disabled(&h, true, "with Lock All on");

    let before = layer_and_history(&h);
    for name in ["Opacity", "Fill"] {
        let at = h.get_by_role_and_label(Role::SpinButton, name).rect().center();
        click(&mut h, at, Modifiers::NONE);
        click(&mut h, at, Modifiers::NONE);
        assert!(!h.get_by_role_and_label(Role::SpinButton, name).is_focused(), "the greyed {name} takes no focus");
        // Without a focused field the digits are the Move tool's opacity keys, which leave the locked layer alone too.
        for (key, digit) in [(Key::Num4, "4"), (Key::Num0, "0")] {
            h.key_press(key);
            h.event(egui::Event::Text(digit.into()));
            h.run_steps(2);
        }
        assert_eq!(layer_and_history(&h), before, "typing at the greyed {name} changes nothing");
    }
    let at = h.get_by_role_and_label(Role::ComboBox, "Blend Mode").rect().center();
    click(&mut h, at, Modifiers::NONE);
    assert!(h.query_all_by_label("Darken").next().is_none(), "the greyed blend mode opens no list");
    assert_eq!(layer_and_history(&h), before, "the locked layer is unchanged");

    // Lock All off, one partial lock at a time. Opacity goes back to 100% with each lock, so a refused edit cannot pass
    // on the value an earlier lock's typing left; the last lock stays on while Fill takes typing again.
    for lock in ["position", "pixels", "transparency"] {
        let mut locks = json!({"all": false, "position": false, "pixels": false, "transparency": false});
        locks[lock] = json!(true);
        h.state_mut().run("layer.setProps", json!({"locks": locks, "opacity": 1.0})).unwrap();
        h.run_steps(4);
        assert_disabled(&h, false, lock);
        assert!((layer_and_history(&h).1 - 1.0).abs() < 1e-3, "Opacity starts at 100% with {lock} locked");
        type_40(&mut h, "Opacity");
        assert!((layer_and_history(&h).1 - 0.4).abs() < 1e-3, "Opacity takes typing with {lock} locked");
    }
    type_40(&mut h, "Fill");
    let (_, _, fill, _) = layer_and_history(&h);
    assert!((fill - 0.4).abs() < 1e-3, "Fill takes typing again: {fill}");
    let at = h.get_by_role_and_label(Role::ComboBox, "Blend Mode").rect().center();
    click(&mut h, at, Modifiers::NONE);
    assert!(h.query_all_by_label("Darken").next().is_some(), "the blend mode opens its list again");
}
