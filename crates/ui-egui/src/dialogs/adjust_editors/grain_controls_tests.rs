use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, TouchPhase, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use photocraft_doc::Adjustment;
use serde_json::json;

use super::{app_harness, click, history_len, layer};
use crate::PhotocraftApp;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn control<'a>(h: &'a AppHarness, role: Role, label: &'a str) -> Node<'a> {
    h.get_by_role_and_label(Role::TabPanel, "Properties").get_by_role_and_label(role, label)
}

fn settings(h: &AppHarness) -> (f32, f32, f32) {
    let Adjustment::Grain { amount, size, roughness, .. } = layer(h).1 else { panic!("expected a Grain layer") };
    (amount, size, roughness)
}

#[test]
fn grain_controls_default_to_neutral_and_disable_without_amount() {
    let mut h = app_harness("grain", "rgb", 8);
    assert_eq!(settings(&h), (0.0, 25.0, 50.0));
    let mut previous_slider = None;
    for (label, display, disabled) in [("Amount", "0", false), ("Size", "+25", true), ("Roughness", "+50", true)] {
        let field = control(&h, Role::SpinButton, label);
        let slider = control(&h, Role::Slider, label);
        let field_node = field.accesskit_node();
        let slider_node = slider.accesskit_node();
        assert_eq!(field_node.value().as_deref(), Some(display), "{label}");
        assert_eq!(field_node.is_disabled(), disabled, "{label} field");
        assert_eq!(slider_node.is_disabled(), disabled, "{label} slider");
        for node in [field_node, slider_node] {
            assert_eq!(node.min_numeric_value(), Some(0.0), "{label}");
            assert_eq!(node.max_numeric_value(), Some(100.0), "{label}");
        }
        assert!(field.rect().bottom() <= slider.rect().top(), "{label} field sits above its slider");
        if let Some(previous) = previous_slider {
            assert!(previous <= field.rect().top(), "{label} follows the previous slider");
        }
        previous_slider = Some(slider.rect().bottom());
    }

    let before = history_len(&h);
    for label in ["Size", "Roughness"] {
        let point = control(&h, Role::SpinButton, label).rect().center();
        click(&mut h, point);
        h.event(Event::Text("84".into()));
        h.key_press(Key::Enter);
        h.run_steps(2);
        let track = control(&h, Role::Slider, label).rect();
        click(&mut h, track.right_center() - vec2(12.0, 0.0));
        h.hover_at(track.center());
        h.run_steps(1);
        h.event(Event::MouseWheel {
            source: MouseWheelSource::Unknown,
            unit: MouseWheelUnit::Line,
            delta: vec2(0.0, 3.0),
            phase: TouchPhase::Move,
            modifiers: Modifiers::NONE,
        });
        control(&h, Role::SpinButton, label).set_text_value_accesskit("84");
        control(&h, Role::Slider, label).set_value_accesskit(84.0);
        h.run_steps(4);
    }
    assert_eq!(settings(&h), (0.0, 25.0, 50.0));
    assert_eq!(history_len(&h), before);

    let point = control(&h, Role::Slider, "Amount").rect().center();
    click(&mut h, point);
    assert!(settings(&h).0 > 0.0);
    for label in ["Size", "Roughness"] {
        for role in [Role::SpinButton, Role::Slider] {
            assert!(!control(&h, role, label).accesskit_node().is_disabled(), "{label} {role:?}");
        }
    }
    let track = control(&h, Role::Slider, "Size").rect();
    click(&mut h, track.center());
    assert_ne!(settings(&h).1, 25.0);
    assert_eq!(settings(&h).1.fract(), 0.0);

    let point = h.get_by_role_and_label(Role::Button, "Reset to defaults").rect().center();
    click(&mut h, point);
    assert_eq!(settings(&h), (0.0, 25.0, 50.0));
    assert!(control(&h, Role::SpinButton, "Size").accesskit_node().is_disabled());
}

#[test]
fn grain_controls_skip_disabled_fields_after_committing_zero_with_tab() {
    let mut h = app_harness("grain", "rgb", 8);
    h.state_mut().run("layer.setAdjustment", json!({"amount": 40})).unwrap();
    h.run_steps(3);
    let point = control(&h, Role::SpinButton, "Amount").rect().center();
    click(&mut h, point);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text("0".into()));
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(3);
    assert_eq!(settings(&h), (0.0, 25.0, 50.0));
    assert!(h.state().live_adjust.is_none());
    for _ in 0..5 {
        for label in ["Size", "Roughness"] {
            for role in [Role::SpinButton, Role::Slider] {
                assert!(!control(&h, role, label).accesskit_node().is_focused(), "{label} {role:?}");
            }
        }
        h.key_press(Key::Tab);
        h.run_steps(2);
    }
}

#[test]
fn grain_range_tooltips_cover_fields_and_sliders_even_when_disabled() {
    let mut h = app_harness("grain", "rgb", 8);
    for label in ["Amount", "Size", "Roughness"] {
        for role in [Role::SpinButton, Role::Slider] {
            let point = control(&h, role, label).rect().center();
            h.hover_at(point);
            h.run_steps(45);
            assert!(
                h.query_all_by_role(Role::Tooltip).any(|tip| tip.accesskit_node().label().as_deref() == Some("Minimum: 0, Maximum: 100")),
                "{label} {role:?} should show the range"
            );
        }
    }
}

#[test]
fn first_grain_edit_is_one_history_step_and_undo_greys_size_again() {
    let mut h = app_harness("grain", "rgb", 8);
    let before = history_len(&h);
    let point = control(&h, Role::Slider, "Amount").rect().center();
    click(&mut h, point);
    assert!(settings(&h).0 > 0.0);
    assert_eq!(history_len(&h), before + 1);
    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.run_steps(3);
    assert_eq!(settings(&h), (0.0, 25.0, 50.0));
    assert!(control(&h, Role::Slider, "Size").accesskit_node().is_disabled());
}

/// A filter dialog's preview of a large document must not draw the Grain layer on a reduced copy.
#[test]
fn visible_grain_keeps_filter_previews_at_full_resolution() {
    let mut h = app_harness("grain", "rgb", 8);
    h.state_mut().run("layer.setAdjustment", json!({"amount": 40})).unwrap();
    h.state_mut().preview_test_area_multiplier = 10_000;
    let mut doc = (*h.state().session.active().unwrap().doc).clone();
    assert_eq!(crate::proxy::app_factor(h.state(), &doc), 1);
    let id = layer(&h).0;
    doc.layer_mut(id).unwrap().visible = false;
    assert!(crate::proxy::app_factor(h.state(), &doc) > 1);
}
