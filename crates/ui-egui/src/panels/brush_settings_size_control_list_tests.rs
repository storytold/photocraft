//! #27448: Size Jitter's Control list has five entries, without Rotation. A brush that stores Rotation or a direction
//! there keeps it, paints the same and can still edit its response curve; the other Control lists stay as they were.

use super::*;
use crate::theme::AppTheme;
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use photocraft_engine::paint::{Stroke, StrokePoint, dabs};

const SHAPE_DYNAMICS: usize = 1;
const FIVE: [&str; 5] = ["Off", "Fade", "Pen Pressure", "Pen Tilt", "Stylus Wheel"];
const SIX: [&str; 6] = ["Off", "Fade", "Pen Pressure", "Pen Tilt", "Stylus Wheel", "Rotation"];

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
            section_body(&mut state.app, ui, &mut state.brush, section, Tool::Brush);
        },
        state,
    );
    h.run_steps(3);
    h
}

/// The entries of the pane's Control list number `index`, top to bottom, with the list closed again.
fn controls(h: &mut H, index: usize) -> Vec<String> {
    let list = h.query_all_by_role(Role::ComboBox).filter(|n| n.accesskit_node().label().as_deref() == Some("Control:")).nth(index);
    list.expect("the Control list").click();
    h.run_steps(3);
    let mut rows: Vec<_> = h.query_all_by_role(Role::ListBoxOption).map(|n| (n.rect().top(), n.accesskit_node().label().unwrap_or_default())).collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    rows.into_iter().map(|(_, label)| label).collect()
}

fn size_control(control: Control) -> BrushSettings {
    let mut b = BrushSettings::default();
    b.shape_dynamics.enabled = true;
    b.shape_dynamics.size.control = control;
    b
}

#[test]
fn size_jitter_offers_five_controls_whatever_the_brush_stores() {
    for control in [Control::Off, Control::PenPressure, Control::Rotation, Control::InitialDirection, Control::Direction] {
        let mut h = harness(SHAPE_DYNAMICS, size_control(control));
        assert_eq!(controls(&mut h, 0), FIVE, "with {control:?} stored");
        assert_eq!(h.state().brush, size_control(control), "opening the list keeps {control:?}");
    }
}

#[test]
fn the_other_control_lists_keep_their_entries() {
    let mut shape = harness(SHAPE_DYNAMICS, BrushSettings::default());
    let eight: Vec<&str> = SIX.into_iter().chain(["Initial Direction", "Direction"]).collect();
    assert_eq!(controls(&mut shape, 1), eight, "Angle Jitter");
    assert_eq!(controls(&mut shape, 2), SIX, "Roundness Jitter");
    let mut scattering = harness(2, BrushSettings::default());
    assert_eq!(controls(&mut scattering, 0), SIX, "Scatter");
    assert_eq!(controls(&mut scattering, 1), SIX, "Count Jitter");
    let mut each_tip = BrushSettings::default();
    each_tip.texture.each_tip = true;
    assert_eq!(controls(&mut harness(3, each_tip), 0), SIX, "Depth Jitter");
    assert_eq!(controls(&mut harness(5, BrushSettings::default()), 0), SIX, "Foreground/Background Jitter");
}

#[test]
fn the_closed_list_still_names_a_stored_control_it_does_not_offer() {
    for (control, name) in [(Control::Rotation, "Rotation"), (Control::InitialDirection, "Initial Direction"), (Control::Direction, "Direction")] {
        let h = harness(SHAPE_DYNAMICS, size_control(control));
        let list = h.query_all_by_role(Role::ComboBox).find(|n| n.accesskit_node().label().as_deref() == Some("Control:")).expect("the size control");
        assert_eq!(list.accesskit_node().value().as_deref(), Some(name));
    }
}

#[test]
fn a_control_picked_over_a_stored_rotation_replaces_it() {
    let mut h = harness(SHAPE_DYNAMICS, size_control(Control::Rotation));
    h.query_all_by_role(Role::ComboBox).next().expect("the size control").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, "Pen Tilt").click();
    h.run_steps(3);
    assert_eq!(h.state().brush, size_control(Control::PenTilt));
}

#[test]
fn a_stored_rotation_still_drives_the_size_of_the_dabs() {
    let mut h = harness(SHAPE_DYNAMICS, size_control(Control::Rotation));
    controls(&mut h, 0);
    let radius = |rotation: f32| {
        let points = vec![StrokePoint { rotation, ..StrokePoint::new(16.0, 16.0, 1.0) }];
        dabs(&Stroke { brush: h.state().brush.clone(), points }).first().expect("a dab").radius
    };
    let full = h.state().brush.size / 2.0;
    assert!((radius(180.0) - full * 0.5).abs() < 0.01, "half a turn gives half the size: {} of {full}", radius(180.0));
    assert!((radius(270.0) - full * 0.75).abs() < 0.01, "three quarters of a turn: {} of {full}", radius(270.0));
}

#[test]
fn a_stored_rotation_keeps_its_response_curve_editable() {
    let mut h = harness(SHAPE_DYNAMICS, size_control(Control::Rotation));
    let toggle = |h: &mut H| {
        h.query_all_by_role(Role::Button)
            .find(|n| n.accesskit_node().label().as_deref() == Some("Response curve"))
            .expect("the size control's curve button")
            .click();
        h.run_steps(3);
    };
    let before = h.state().brush.shape_dynamics.size.curve;
    toggle(&mut h);
    h.get_by_role_and_label(Role::Button, "Soft").click();
    h.run_steps(3);
    let size = &h.state().brush.shape_dynamics.size;
    assert_ne!(size.curve, before, "the editor changes the stored curve");
    assert_eq!(size.control, Control::Rotation);
    toggle(&mut h);
    assert!(h.query_by_role_and_label(Role::Button, "Soft").is_none(), "the button closes the editor again");
}
