use egui::accesskit::Role;
use egui::{Key, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{Adjustment, LayerContent, LayerId};
use serde_json::{Value, json};

use super::{app_harness, click, drag, history_len, layer, sliders};
use crate::PhotocraftApp;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn grain_values(h: &AppHarness) -> (f32, f32, f32) {
    let (_, adjustment) = layer(h);
    match adjustment {
        Adjustment::Grain { amount, size, roughness, .. } => (amount, size, roughness),
        other => panic!("expected Grain, got {other:?}"),
    }
}

fn other_grain_params(h: &AppHarness) -> Value {
    let mut params = photocraft_engine::adjust_params::to_params(&layer(h).1);
    let fields = params.as_object_mut().unwrap();
    for key in ["amount", "size", "roughness"] {
        fields.remove(key);
    }
    params
}

fn neutral_grain() -> AppHarness {
    let mut h = app_harness("grain", "rgb", 8);
    h.state_mut().run("layer.setAdjustment", json!({"amount": 0, "size": 25, "roughness": 50, "monochrome": false})).unwrap();
    h.run_steps(4);
    h
}

fn open_flyout(h: &mut AppHarness) {
    let panel = h.get_by_role_and_label(Role::TabPanel, "Properties");
    let menu = panel.get_by_role_and_label(Role::Button, "Panel Menu").rect().center();
    click(h, menu);
}

#[test]
fn grain_properties_groups_field_edits_and_separates_bottom_reset() {
    let mut h = neutral_grain();
    let history = history_len(&h);
    let defaults = grain_values(&h);
    assert!(h.get_by_role_and_label(Role::Button, "Reset to defaults").accesskit_node().is_disabled());

    h.get_by_role_and_label(Role::SpinButton, "Amount").click();
    h.run_steps(1);
    h.key_press(Key::ArrowUp);
    h.run_steps(4);
    assert!(grain_values(&h).0 > defaults.0);

    let tracks = sliders(&h);
    for track in &tracks[1..3] {
        drag(&mut h, track.center() - vec2(track.width() * 0.2, 0.0), track.center() + vec2(track.width() * 0.25, 0.0));
    }
    let modified = grain_values(&h);
    assert_ne!(modified.1, defaults.1);
    assert_ne!(modified.2, defaults.2);
    assert_eq!(history_len(&h), history + 1);
    assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("Modify Grain Layer"));

    let other_params = other_grain_params(&h);
    let reset = h.get_by_role_and_label(Role::Button, "Reset to defaults");
    assert!(!reset.accesskit_node().is_disabled());
    reset.scroll_to_me();
    h.run_steps(2);
    let at = h.get_by_role_and_label(Role::Button, "Reset to defaults").rect().center();
    click(&mut h, at);
    assert_eq!(grain_values(&h), (0.0, 25.0, 50.0));
    assert_eq!(other_grain_params(&h), other_params);
    assert_eq!(history_len(&h), history + 2);
    assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("Reset Grain"));
    assert!(h.get_by_role_and_label(Role::Button, "Reset to defaults").accesskit_node().is_disabled());

    h.get_by_role_and_label(Role::SpinButton, "Amount").click();
    h.run_steps(1);
    h.key_press(Key::ArrowUp);
    h.run_steps(4);
    assert!(grain_values(&h).0 > defaults.0);
    assert_eq!(history_len(&h), history + 3);
    assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("Modify Grain Layer"));

    for expected in [defaults, modified, defaults] {
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(grain_values(&h), expected);
    }
    for expected in [modified, defaults] {
        h.state_mut().run("edit.redo", json!({})).unwrap();
        assert_eq!(grain_values(&h), expected);
        assert_eq!(other_grain_params(&h), other_params);
    }
}

#[test]
fn grain_properties_flyout_resets_hidden_nondefault_values_and_clears_preview() {
    let mut h = neutral_grain();
    open_flyout(&mut h);
    assert!(h.get_by_role_and_label(Role::MenuItem, "Reset Grain").accesskit_node().is_disabled());
    h.key_press(Key::Escape);
    h.run_steps(4);

    h.state_mut().run("layer.setAdjustment", json!({"size": 70})).unwrap();
    h.run_steps(4);
    let before = grain_values(&h);
    let other_params = other_grain_params(&h);
    let history = history_len(&h);
    let id = layer(&h).0;
    h.state_mut().live_adjust = Some((id, json!({"amount": 30, "size": 70, "roughness": 50})));

    open_flyout(&mut h);
    let row = h.get_by_role_and_label(Role::MenuItem, "Reset Grain");
    assert!(!row.accesskit_node().is_disabled(), "Size can require Reset while Amount is zero");
    let at = row.rect().center();
    click(&mut h, at);
    assert_eq!(grain_values(&h), (0.0, 25.0, 50.0));
    assert_eq!(other_grain_params(&h), other_params);
    assert!(h.state().live_adjust.is_none());
    assert_eq!(history_len(&h), history + 1);
    assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("Reset Grain"));
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(grain_values(&h), before);
    assert_eq!(other_grain_params(&h), other_params);
}

#[test]
fn grain_reset_command_targets_a_named_layer_and_keeps_a_separate_history_step() {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    let background = session.active().unwrap().active_layer.unwrap();
    let added = session.execute("layer.newAdjustmentLayer.grain", json!({"amount": 0})).unwrap();
    let grain = LayerId(added["layer"].as_u64().unwrap());
    session.execute("layer.setAdjustment", json!({"amount": 44, "coalesce": "consecutive"})).unwrap();
    session.execute("layer.select", json!({"layer": background.0})).unwrap();
    let history = session.active().unwrap().history.past_len();

    assert!(session.execute("layer.resetGrain", json!({})).is_err(), "the active layer is a Background");
    session.execute("layer.resetGrain", json!({"layer": grain.0, "coalesce": "consecutive"})).unwrap();
    assert!(session.execute("layer.resetGrain", json!({"layer": grain.0})).is_err(), "Grain is already reset");
    let state = session.active().unwrap();
    assert_eq!(state.active_layer, Some(background));
    assert_eq!(state.history.past_len(), history + 1);
    assert_eq!(state.history.undo_label(), Some("Reset Grain"));
    assert!(matches!(state.doc.layer(grain).unwrap().content, LayerContent::Adjustment(Adjustment::Grain { amount: 0.0, size: 25.0, roughness: 50.0, .. })));
}
