//! #27802: after a pick in the Layers panel's filter dropdowns Tab moves the focus to the next control and the panels
//! stay, as they do in the reference application; from the canvas and from the blend-mode dropdown Tab still hides them.

use craft::layers::ui::filter::{EffectKind, FilterBy};
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::layers_panel_nodes::click;
use crate::shortcut_dispatch::tests::{app_harness, tap};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// The type select, named after the type it shows.
const KIND_FILTER_TYPE: &str = "Kind filter type";
const EFFECT_FILTER_TYPE: &str = "Effect filter type";
/// The effect select beside it, and the active layer's blend-mode select below.
const EFFECT: &str = "Filter effect";
const BLEND_MODE: &str = "Blend Mode";
/// The filter's on/off switch, after the effect select.
const SWITCH: &str = "Turn layer filtering on or off";

/// The app with one document and the Layers panel's filter row shown.
fn harness() -> AppHarness {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("layer.new.layer", json!({"name": "Layer 1"})).unwrap();
    app.ui.layers_settings.show_filters = true;
    let mut h = app_harness(app);
    h.run_steps(4);
    h
}

fn panels_shown(h: &AppHarness) -> bool {
    h.query_all_by_label("Layers").next().is_some()
}

/// The names of the dropdowns that have the keyboard focus.
fn focused_dropdowns(h: &AppHarness) -> Vec<String> {
    h.query_all_by_role(Role::ComboBox).filter(|node| node.is_focused()).filter_map(|node| node.accesskit_node().label()).collect()
}

/// Opens the type dropdown with a click and picks Effect with Down, Down and Enter.
fn pick_effect_with_the_keys(h: &mut AppHarness) {
    let field = h.get_by_role_and_label(Role::ComboBox, KIND_FILTER_TYPE).rect();
    click(h, field.center(), Modifiers::NONE);
    for key in [Key::ArrowDown, Key::ArrowDown, Key::Enter] {
        tap(h, key, Modifiers::NONE);
    }
    assert_eq!(h.state().ui.layer_filter.by, FilterBy::Effect, "the keys picked Effect");
    assert_eq!(focused_dropdowns(h), [EFFECT_FILTER_TYPE], "the type dropdown keeps the focus after the pick");
}

/// Opens the dropdown `field` with a click and clicks its entry `entry`.
fn pick_with_the_mouse(h: &mut AppHarness, field: &str, entry: &str) {
    let at = h.get_by_role_and_label(Role::ComboBox, field).rect().center();
    click(h, at, Modifiers::NONE);
    let row = h.query_all_by_label(entry).find(|node| node.accesskit_node().role() != Role::ComboBox);
    let at = row.unwrap_or_else(|| panic!("the open list has {entry}")).rect().center();
    click(h, at, Modifiers::NONE);
}

#[test]
fn tab_after_a_keyboard_pick_goes_to_the_effect_dropdown_and_keeps_the_panels() {
    let mut h = harness();
    pick_effect_with_the_keys(&mut h);

    tap(&mut h, Key::Tab, Modifiers::NONE);
    assert!(panels_shown(&h), "the panels stay");
    assert_eq!(focused_dropdowns(&h), [EFFECT], "the effect dropdown has the focus");

    tap(&mut h, Key::Tab, Modifiers::SHIFT);
    assert!(panels_shown(&h), "Shift+Tab keeps the panels too");
    assert_eq!(focused_dropdowns(&h), [EFFECT_FILTER_TYPE], "Shift+Tab goes back to the type dropdown");
}

#[test]
fn tab_after_a_mouse_pick_in_either_filter_dropdown_keeps_the_panels() {
    let mut h = harness();
    pick_with_the_mouse(&mut h, KIND_FILTER_TYPE, "Effect");
    assert_eq!(h.state().ui.layer_filter.by, FilterBy::Effect, "the mouse picked Effect");
    tap(&mut h, Key::Tab, Modifiers::NONE);
    assert!(panels_shown(&h), "Tab from the type dropdown keeps the panels");
    assert_eq!(focused_dropdowns(&h), [EFFECT], "Tab goes from the type dropdown to the effect dropdown");

    pick_with_the_mouse(&mut h, EFFECT, "Stroke");
    assert_eq!(h.state().ui.layer_filter.effect, EffectKind::Stroke, "the mouse picked Stroke");
    tap(&mut h, Key::Tab, Modifiers::NONE);
    assert!(panels_shown(&h), "Tab from the effect dropdown keeps the panels");
    assert!(h.get_by_label(SWITCH).is_focused(), "Tab goes from the effect dropdown to the filter's switch");
}

#[test]
fn tab_after_a_keyboard_pick_in_the_effect_dropdown_goes_to_the_switch_and_keeps_the_panels() {
    let mut h = harness();
    pick_with_the_mouse(&mut h, KIND_FILTER_TYPE, "Effect");
    assert_eq!(h.state().ui.layer_filter.by, FilterBy::Effect, "the mouse picked Effect");

    let field = h.get_by_role_and_label(Role::ComboBox, EFFECT).rect();
    click(&mut h, field.center(), Modifiers::NONE);
    for key in [Key::ArrowDown, Key::ArrowDown, Key::Enter] {
        tap(&mut h, key, Modifiers::NONE);
    }
    assert_eq!(h.state().ui.layer_filter.effect, EffectKind::InnerShadow, "the keys picked Inner Shadow");
    assert_eq!(focused_dropdowns(&h), [EFFECT], "the effect dropdown keeps the focus after the pick");

    tap(&mut h, Key::Tab, Modifiers::NONE);
    assert!(panels_shown(&h), "the panels stay");
    assert!(h.get_by_label(SWITCH).is_focused(), "Tab goes from the effect dropdown to the filter's switch");
}

#[test]
fn tab_after_escape_in_either_filter_dropdown_keeps_the_panels() {
    let mut h = harness();
    pick_with_the_mouse(&mut h, KIND_FILTER_TYPE, "Effect");
    assert_eq!(h.state().ui.layer_filter.by, FilterBy::Effect, "the mouse picked Effect");

    let field = h.get_by_role_and_label(Role::ComboBox, EFFECT_FILTER_TYPE).rect();
    click(&mut h, field.center(), Modifiers::NONE);
    tap(&mut h, Key::Escape, Modifiers::NONE);
    tap(&mut h, Key::Tab, Modifiers::NONE);
    assert!(panels_shown(&h), "Tab after Escape in the type dropdown keeps the panels");
    assert_eq!(focused_dropdowns(&h), [EFFECT], "Tab goes from the type dropdown to the effect dropdown");

    let field = h.get_by_role_and_label(Role::ComboBox, EFFECT).rect();
    click(&mut h, field.center(), Modifiers::NONE);
    tap(&mut h, Key::Escape, Modifiers::NONE);
    tap(&mut h, Key::Tab, Modifiers::NONE);
    assert!(panels_shown(&h), "Tab after Escape in the effect dropdown keeps the panels");
    assert!(h.get_by_label(SWITCH).is_focused(), "Tab goes from the effect dropdown to the filter's switch");
}

#[test]
fn tab_after_a_pick_in_the_blend_mode_dropdown_still_hides_the_panels() {
    let mut h = harness();
    pick_with_the_mouse(&mut h, BLEND_MODE, "Multiply");
    tap(&mut h, Key::Tab, Modifiers::NONE);
    assert!(!panels_shown(&h), "Tab hides the panels");
}

#[test]
fn tab_from_the_canvas_after_a_keyboard_pick_hides_the_panels() {
    let mut h = harness();
    pick_effect_with_the_keys(&mut h);

    let canvas = h.state().last_canvas_rect.center();
    click(&mut h, canvas, Modifiers::NONE);
    tap(&mut h, Key::Tab, Modifiers::NONE);
    assert!(!panels_shown(&h), "Tab hides the panels");
    tap(&mut h, Key::Tab, Modifiers::NONE);
    assert!(panels_shown(&h), "Tab shows them again");
}
