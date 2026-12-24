use craft::behavior::{Codec, Reader};
use egui::{Event, Key, Modifiers, PointerButton};

use super::*;
use crate::adjust_editors::adjust_grain_input::GrainCodec;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn grain() -> AppHarness {
    let mut h = app_harness("grain", "rgb", 8);
    let (id, _) = layer(&h);
    h.state_mut().run("layer.setAdjustment", json!({"layer": id.0, "amount": 42, "size": 28, "roughness": 55})).unwrap();
    h.run_steps(3);
    h
}

fn stored(h: &AppHarness) -> [f32; 3] {
    let Adjustment::Grain { amount, size, roughness, .. } = layer(h).1 else { panic!("expected a Grain layer") };
    [amount, size, roughness]
}

fn key(h: &mut AppHarness, key: Key, modifiers: Modifiers) {
    h.key_press_modifiers(modifiers, key);
    h.run_steps(3);
}

fn type_text(h: &mut AppHarness, text: &str) {
    h.event(Event::Text(text.to_owned()));
    h.run_steps(3);
}

#[test]
fn decimal_comma_and_scientific_input_round_and_clamp() {
    let codec = GrainCodec(Reader::new().decimal(',').unit("%", 1.0));
    for (text, expected) in [("12,5", 13.0), ("0,5", 1.0), ("50%", 50.0), ("+9", 9.0), ("1,25e1", 13.0), ("999", 100.0), ("-999", 0.0)] {
        assert_eq!(codec.parse(text, &42.0), Ok(expected), "{text}");
    }
    for text in ["", "1e", "NaN", "1e999", "abc"] {
        assert!(codec.parse(text, &42.0).is_err(), "{text}");
    }
}

#[test]
fn typing_previews_valid_prefixes_and_escape_restores_the_layer() {
    let mut h = grain();
    let before = history_len(&h);
    let amount = h.get_by_role_and_label(Role::SpinButton, "Amount").rect().center();
    click(&mut h, amount);
    type_text(&mut h, "1");
    assert_eq!(h.state().live_adjust.as_ref().unwrap().1["amount"], 1.0);
    type_text(&mut h, "e");
    assert_eq!(h.state().live_adjust.as_ref().unwrap().1["amount"], 1.0);
    type_text(&mut h, "2");
    assert_eq!(h.state().live_adjust.as_ref().unwrap().1["amount"], 100.0);
    assert_eq!(stored(&h)[0], 42.0);
    key(&mut h, Key::Escape, Modifiers::NONE);
    assert!(h.state().live_adjust.is_none());
    assert_eq!(stored(&h)[0], 42.0);
    assert_eq!(history_len(&h), before);
}

#[test]
fn tab_commits_and_selects_each_next_field_then_wraps_to_amount() {
    let mut h = grain();
    let amount = h.get_by_role_and_label(Role::SpinButton, "Amount").rect().center();
    click(&mut h, amount);
    for (text, committed, next) in [("+9", [9.0, 28.0, 55.0], "Size"), ("50%", [9.0, 50.0, 55.0], "Roughness"), ("999", [9.0, 50.0, 100.0], "Amount")] {
        type_text(&mut h, text);
        assert!(h.state().live_adjust.is_some(), "{text} previews before Tab");
        key(&mut h, Key::Tab, Modifiers::NONE);
        assert!(h.get_by_role_and_label(Role::SpinButton, next).accesskit_node().is_focused(), "focus moved to {next}");
        assert_eq!(stored(&h), committed);
    }
    type_text(&mut h, "-5");
    key(&mut h, Key::Enter, Modifiers::NONE);
    assert_eq!(stored(&h), [0.0, 50.0, 100.0]);
}

#[test]
fn tab_without_edits_reaches_the_sliders_and_leaves_the_fields() {
    let mut h = grain();
    let amount = h.get_by_role_and_label(Role::SpinButton, "Amount").rect().center();
    click(&mut h, amount);
    let fields = ["Amount", "Size", "Roughness"];
    for label in fields {
        assert!(h.get_by_role_and_label(Role::SpinButton, label).accesskit_node().is_focused(), "{label}");
        key(&mut h, Key::Tab, Modifiers::NONE);
        assert!(h.get_by_role_and_label(Role::Slider, label).accesskit_node().is_focused(), "{label} slider");
        key(&mut h, Key::Tab, Modifiers::NONE);
    }
    let focused = h.root().children_recursive().find(|node| node.accesskit_node().is_focused()).expect("Tab moved focus to another control");
    for label in fields {
        for role in [Role::SpinButton, Role::Slider] {
            assert_ne!(focused.accesskit_node().id(), h.get_by_role_and_label(role, label).accesskit_node().id(), "Tab stayed on {label} {role:?}");
        }
    }
}

#[test]
fn wheel_carries_partial_notches_and_previews_whole_values() {
    let mut h = grain();
    let amount = h.get_by_role_and_label(Role::SpinButton, "Amount").rect().center();
    click(&mut h, amount);
    assert!(h.get_by_role_and_label(Role::SpinButton, "Amount").accesskit_node().is_focused());
    h.hover_at(amount);
    h.run_steps(2);
    let turn = |h: &mut AppHarness, lines, modifiers| {
        h.event_modifiers(
            Event::MouseWheel {
                source: egui::MouseWheelSource::Wheel,
                unit: egui::MouseWheelUnit::Line,
                delta: vec2(0.0, lines),
                phase: egui::TouchPhase::Move,
                modifiers,
            },
            modifiers,
        );
        h.run_steps(3);
    };
    let settle = (craft::behavior::GESTURE_GAP * 60.0).ceil() as usize + 4;
    let history = history_len(&h);
    turn(&mut h, 0.5, Modifiers::NONE);
    assert!(h.state().live_adjust.is_none());
    turn(&mut h, 0.5, Modifiers::NONE);
    assert_eq!(h.state().live_adjust.as_ref().unwrap().1["amount"], 43.0);
    h.run_steps(settle);
    assert_eq!(stored(&h), [43.0, 28.0, 55.0]);
    assert_eq!(history_len(&h), history + 1);
    turn(&mut h, 1.0, Modifiers::ALT);
    assert_eq!(h.state().live_adjust.as_ref().unwrap().1["amount"], 44.0);
    h.run_steps(settle);
    assert_eq!(stored(&h), [44.0, 28.0, 55.0]);
}

#[test]
fn arrow_steps_use_shift_only_and_stop_at_the_bounds() {
    let mut h = grain();
    let roughness = h.get_by_role_and_label(Role::SpinButton, "Roughness").rect().center();
    click(&mut h, roughness);
    for (button, modifiers, expected) in [
        (Key::ArrowUp, Modifiers::NONE, 56.0),
        (Key::ArrowDown, Modifiers::SHIFT, 46.0),
        (Key::ArrowUp, Modifiers::CTRL, 47.0),
        (Key::PageUp, Modifiers::NONE, 47.0),
    ] {
        key(&mut h, button, modifiers);
        assert_eq!(stored(&h)[2], expected, "{button:?} {modifiers:?}");
    }
    key(&mut h, Key::A, Modifiers::COMMAND);
    type_text(&mut h, "99");
    assert_eq!(h.state().live_adjust.as_ref().unwrap().1["roughness"], 99.0);
    key(&mut h, Key::ArrowUp, Modifiers::SHIFT);
    assert_eq!(stored(&h)[2], 100.0);
    key(&mut h, Key::ArrowUp, Modifiers::NONE);
    assert_eq!(stored(&h)[2], 100.0);

    let history = history_len(&h);
    key(&mut h, Key::A, Modifiers::COMMAND);
    type_text(&mut h, "99");
    key(&mut h, Key::ArrowUp, Modifiers::NONE);
    assert_eq!(stored(&h)[2], 100.0, "stepping a draft back to the stored value keeps it there");
    assert_eq!(history_len(&h), history);
}

fn scrub(h: &mut AppHarness, label: &str, distance: f32, modifiers: Modifiers) {
    let from = label_rect(h, label).unwrap().center();
    let to = from + vec2(distance, 0.0);
    h.hover_at(from);
    h.run_steps(1);
    h.event(Event::ModifiersChanged(modifiers));
    h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers });
    h.run_steps(1);
    h.hover_at(to - vec2(distance.signum(), 0.0));
    h.run_steps(1);
    h.hover_at(to);
    h.run_steps(2);
    h.event(Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers });
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(3);
}

#[test]
fn label_scrubs_keep_fine_travel_and_reset_only_the_clicked_control() {
    let mut h = grain();
    let (id, _) = layer(&h);
    h.state_mut().run("layer.setAdjustment", json!({"layer": id.0, "size": 6})).unwrap();
    h.run_steps(3);
    scrub(&mut h, "Size", 10.0, Modifiers::NONE);
    assert_eq!(stored(&h), [42.0, 16.0, 55.0]);
    scrub(&mut h, "Size", 8.0, Modifiers::SHIFT);
    assert_eq!(stored(&h)[1], 96.0);
    scrub(&mut h, "Size", 20.0, Modifiers::ALT);
    assert_eq!(stored(&h)[1], 98.0);
    scrub(&mut h, "Size", 12.0, Modifiers::NONE);
    assert_eq!(stored(&h)[1], 100.0);
    let caption = label_rect(&h, "Size").unwrap().center();
    click(&mut h, caption);
    click(&mut h, caption);
    assert_eq!(stored(&h), [42.0, 25.0, 55.0]);
}

#[test]
fn slider_track_click_thumb_reset_and_drag_change_only_amount() {
    let mut h = grain();
    let track = h.get_by_role_and_label(Role::Slider, "Amount").rect();
    click(&mut h, track.center());
    assert_eq!(stored(&h), [50.0, 28.0, 55.0]);
    click(&mut h, track.center());
    assert_eq!(stored(&h), [0.0, 28.0, 55.0]);
    drag(&mut h, track.left_center() + vec2(5.0, 0.0), track.right_center() + vec2(25.0, 0.0));
    assert_eq!(stored(&h), [100.0, 28.0, 55.0]);
}
