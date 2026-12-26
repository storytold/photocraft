//! #27458: Roundness takes 0 to 100 %, the texture's Scale 1 to 1000 % and the Dual Brush's Size 1 to 5000 px, each with
//! the same limits on its field and its slider.

use super::*;
use crate::theme::AppTheme;
use craft::ui::contract::Scroll;
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use serde_json::json;

const TIP_SHAPE: usize = 0;
const TEXTURE: usize = 3;
const DUAL_BRUSH: usize = 4;

struct State {
    app: Box<PhotocraftApp>,
    brush: BrushSettings,
}

type H = Harness<'static, State>;

fn harness(section: usize, brush: BrushSettings) -> H {
    let mut ready = false;
    let state = State { app: PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default()), brush };
    let mut h = Harness::builder().with_context(state.app.ctx().clone()).with_size(vec2(340.0, 1400.0)).build_ui_state(
        move |ui, state: &mut State| {
            if !ready {
                PhotocraftApp::setup_context(ui.ctx(), AppTheme::pro_medium());
                ready = true;
                return;
            }
            // As `BrushSettingsPanel` shows a page: the tip grid fills what the page's other rows leave (#28353).
            Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, _| section_body(&mut state.app, ui, &mut state.brush, section, Tool::Brush));
        },
        state,
    );
    h.run_steps(3);
    h
}

fn field<'h>(h: &'h H, label: &str) -> egui_kittest::Node<'h> {
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().as_deref() == Some(label)).unwrap_or_else(|| panic!("the {label} field"))
}

/// Types `text` into the field called `label` and presses Enter.
fn type_into(h: &mut H, label: &str, text: &str) {
    field(h, label).click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
}

fn dual(size: f32) -> BrushSettings {
    let mut b = BrushSettings::default();
    b.dual_brush.enabled = true;
    b.dual_brush.size = size;
    b
}

fn textured(scale: f32) -> BrushSettings {
    let mut b = BrushSettings::default();
    b.texture.enabled = true;
    b.texture.scale = scale;
    b
}

#[test]
fn roundness_keeps_a_typed_zero_and_paints_a_flat_line_with_it() {
    let mut h = harness(TIP_SHAPE, BrushSettings { size: 40.0, hardness: 1.0, roundness: 0.5, ..Default::default() });
    type_into(&mut h, "Roundness:", "0");
    assert_eq!(h.state().brush.roundness, 0.0);
    assert_eq!(field(&h, "Roundness:").accesskit_node().numeric_value(), Some(0.0), "the field shows it");

    // The painted rows of a horizontal line: about one for the flat tip, about the tip's 40 px for the round one.
    let typed = h.state().brush.clone();
    let rows = |brush: &BrushSettings| {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("tools.setBrush", json!({"brush": brush})).unwrap();
        app.run("paint.stroke", json!({"points": [[40, 50], [160, 50]]})).unwrap();
        let document = app.session.active().unwrap();
        let surface = document.doc.layer(document.active_layer.unwrap()).unwrap().surface().unwrap();
        (0..100).filter(|&y| surface.rgba(100, y)[3] > 0.05).count()
    };
    let (flat, round) = (rows(&typed), rows(&BrushSettings { roundness: 1.0, ..typed.clone() }));
    assert!((1..=4).contains(&flat) && round >= 38, "{flat} rows at 0 %, {round} at 100 %");
}

#[test]
fn roundness_above_one_hundred_percent_becomes_one_hundred() {
    let mut h = harness(TIP_SHAPE, BrushSettings { roundness: 0.5, ..Default::default() });
    type_into(&mut h, "Roundness:", "150");
    assert_eq!(h.state().brush.roundness, 1.0);
}

#[test]
fn texture_scale_becomes_one_percent_for_zero_and_one_thousand_for_more() {
    let mut h = harness(TEXTURE, textured(0.5));
    type_into(&mut h, "Scale", "0");
    assert!((h.state().brush.texture.scale - 0.01).abs() < 1e-6, "{}", h.state().brush.texture.scale);
    type_into(&mut h, "Scale", "2000");
    assert_eq!(h.state().brush.texture.scale, 10.0);
}

/// Not measured, so it stays as it was: a preset's scale below 1 % shows as stored and nothing rewrites it, also not a
/// visit to the field that types nothing.
#[test]
fn a_stored_texture_scale_below_one_percent_shows_as_before_and_stays_stored() {
    for key in [egui::Key::Tab, egui::Key::Enter, egui::Key::Escape] {
        let mut h = harness(TEXTURE, textured(0.004));
        assert_eq!(field(&h, "Scale").accesskit_node().numeric_value(), Some(0.0));
        assert_eq!(h.state().brush.texture.scale, 0.004);
        field(&h, "Scale").click();
        h.run_steps(2);
        h.key_press(key);
        h.run_steps(3);
        assert_eq!(h.state().brush.texture.scale, 0.004, "left with {key:?}");
    }
}

#[test]
fn the_dual_brush_size_takes_one_to_five_thousand_pixels() {
    let mut h = harness(DUAL_BRUSH, dual(30.0));
    for (typed, size) in [("4000", 4000.0), ("6000", 5000.0), ("0", 1.0)] {
        type_into(&mut h, "Size", typed);
        assert_eq!(h.state().brush.dual_brush.size, size, "{typed} typed");
    }
}

#[test]
fn a_five_thousand_pixel_dual_brush_is_shown_and_accepted_by_the_app() {
    let mut h = harness(DUAL_BRUSH, dual(5000.0));
    assert_eq!(field(&h, "Size").accesskit_node().numeric_value(), Some(5000.0));
    let brush = h.state().brush.clone();
    h.state_mut().app.run("tools.setBrush", json!({"brush": brush})).expect("the engine takes the size the panel offers");
}

#[test]
fn each_row_gives_its_field_and_its_slider_the_same_limits() {
    for (section, label, limits) in [(TIP_SHAPE, "Roundness:", (0.0, 100.0)), (TEXTURE, "Scale", (1.0, 1000.0)), (DUAL_BRUSH, "Size", (1.0, 5000.0))] {
        let h = harness(section, BrushSettings::default());
        for role in [Role::SpinButton, Role::Slider] {
            let node =
                h.query_all_by_role(role).find(|n| n.accesskit_node().label().as_deref() == Some(label)).unwrap_or_else(|| panic!("{label}: the {role:?}"));
            let node = node.accesskit_node();
            assert_eq!((node.min_numeric_value(), node.max_numeric_value()), (Some(limits.0), Some(limits.1)), "{label} {role:?}");
        }
    }
}
