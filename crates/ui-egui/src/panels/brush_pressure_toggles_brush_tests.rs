//! #25342: on the Brush the pressure toggles lock the Control row and tick Shape Dynamics / Transfer, as on the Pencil.

use super::PRESSURE_OVERRIDE_LABEL;
use crate::PhotocraftApp;
use crate::panels::brush_settings::brush_settings;
use crate::state::Tool;
use crate::theme::AppTheme;
use egui::accesskit::{Role, Toggled};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use photocraft_engine::paint::Control;

fn harness(section: usize, tool: Tool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.ui.tool = tool;
    app.ui.brush_section = section;
    let brush = &mut app.session.tools.brush;
    brush.shape_dynamics.enabled = false;
    brush.shape_dynamics.size.control = Control::Fade;
    brush.transfer.enabled = false;
    brush.transfer.opacity.control = Control::Off;
    let mut ready = false;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(900.0, 820.0)).build_ui_state(
        move |ui, app| {
            if !ready {
                PhotocraftApp::setup_context(ui.ctx(), AppTheme::pro_medium());
                ready = true;
                return;
            }
            brush_settings(app, ui);
        },
        app,
    );
    h.run_steps(3);
    h
}

fn combo_value(h: &Harness<'static, Box<PhotocraftApp>>) -> Option<String> {
    h.query_all_by_role(Role::ComboBox).next().and_then(|c| c.accesskit_node().value().map(|v| v.to_string()))
}

fn ticked(h: &Harness<'static, Box<PhotocraftApp>>, label: &str) -> Option<Toggled> {
    h.get_by_role_and_label(Role::CheckBox, label).accesskit_node().toggled()
}

#[test]
fn brush_pressure_size_locks_control_and_ticks_shape_dynamics() {
    let mut h = harness(1, Tool::Brush);
    assert_eq!(combo_value(&h).as_deref(), Some("Fade"));
    assert_eq!(ticked(&h, "Enable Shape Dynamics"), Some(Toggled::False));
    h.state_mut().session.tools.brush.pressure_size = true;
    h.run_steps(2);
    assert_eq!(combo_value(&h).as_deref(), Some("Pen Pressure"));
    assert_eq!(h.query_all_by_label(PRESSURE_OVERRIDE_LABEL).count(), 1);
    assert_eq!(ticked(&h, "Enable Shape Dynamics"), Some(Toggled::True));
    assert!(!h.state().session.tools.brush.shape_dynamics.enabled);
    h.state_mut().session.tools.brush.pressure_size = false;
    h.run_steps(2);
    assert_eq!(combo_value(&h).as_deref(), Some("Fade"));
    assert_eq!(h.query_all_by_label(PRESSURE_OVERRIDE_LABEL).count(), 0);
    assert_eq!(ticked(&h, "Enable Shape Dynamics"), Some(Toggled::False));
}

#[test]
fn brush_pressure_opacity_locks_control_and_ticks_transfer() {
    let mut h = harness(6, Tool::Brush);
    assert_eq!(combo_value(&h).as_deref(), Some("Off"));
    assert_eq!(ticked(&h, "Enable Transfer"), Some(Toggled::False));
    h.state_mut().session.tools.brush.pressure_opacity = true;
    h.run_steps(2);
    assert_eq!(combo_value(&h).as_deref(), Some("Pen Pressure"));
    assert_eq!(h.query_all_by_label(PRESSURE_OVERRIDE_LABEL).count(), 1);
    assert_eq!(ticked(&h, "Enable Transfer"), Some(Toggled::True));
    assert!(!h.state().session.tools.brush.transfer.enabled);
    h.state_mut().session.tools.brush.pressure_opacity = false;
    h.run_steps(2);
    assert_eq!(combo_value(&h).as_deref(), Some("Off"));
    assert_eq!(ticked(&h, "Enable Transfer"), Some(Toggled::False));
}

#[test]
fn pressure_size_enables_minimum_diameter_when_jitter_is_set() {
    let mut h = harness(1, Tool::Brush);
    h.state_mut().session.tools.brush.pressure_size = true;
    h.state_mut().session.tools.brush.shape_dynamics.size.jitter = 0.5;
    h.run_steps(2);
    assert!(
        !h.query_all_by_label("Minimum Diameter").next().expect("Minimum Diameter").accesskit_node().is_disabled(),
        "Minimum Diameter follows Size Jitter while Pressure for Size ticks Shape Dynamics"
    );
}
