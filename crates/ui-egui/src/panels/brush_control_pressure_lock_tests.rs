//! #17767: Pencil pressure toggles force the displayed controller without editing its preset.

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
    brush.shape_dynamics.enabled = true;
    brush.shape_dynamics.size.control = Control::Fade;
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

fn assert_controller(h: &Harness<'static, Box<PhotocraftApp>>, label: &str, locked: bool) {
    let combo = h.query_all_by_role(Role::ComboBox).next().expect("the first Control dropdown");
    let node = combo.accesskit_node();
    assert_eq!(node.value().as_deref(), Some(label));
    assert_eq!(node.is_disabled(), locked);
    assert_eq!(h.query_all_by_label(PRESSURE_OVERRIDE_LABEL).count(), usize::from(locked));
    if locked {
        assert!(h.get_by_label(PRESSURE_OVERRIDE_LABEL).rect().right() <= combo.rect().left());
    }
}

#[test]
fn size_pressure_locks_the_visible_control_and_restores_fade_or_off() {
    for (stored, label) in [(Control::Fade, "Fade"), (Control::Off, "Off")] {
        let mut h = harness(1, Tool::Pencil);
        h.state_mut().session.tools.brush.shape_dynamics.size.control = stored;
        h.run_steps(2);
        assert_controller(&h, label, false);
        h.state_mut().session.tools.brush.pressure_size = true;
        h.run_steps(2);
        assert_controller(&h, "Pen Pressure", true);
        h.query_all_by_role(Role::ComboBox).next().unwrap().click();
        h.run_steps(2);
        assert_eq!(h.query_all_by_role(Role::ListBoxOption).count(), 0);
        assert_eq!(h.state().session.tools.brush.shape_dynamics.size.control, stored);
        h.state_mut().session.tools.brush.pressure_size = false;
        h.run_steps(2);
        assert_controller(&h, label, false);
    }
}

#[test]
fn opacity_pressure_temporarily_checks_transfer_without_overwriting_it() {
    for transfer in [false, true] {
        let mut h = harness(6, Tool::Pencil);
        h.state_mut().session.tools.brush.transfer.enabled = transfer;
        h.state_mut().session.tools.brush.pressure_opacity = true;
        let before = (*h.state().session.tools.brush).clone();
        h.run_steps(2);
        assert_controller(&h, "Pen Pressure", true);
        let checkbox = h.get_by_role_and_label(Role::CheckBox, "Enable Transfer");
        assert_eq!(checkbox.accesskit_node().toggled(), Some(Toggled::True));
        checkbox.click();
        h.run_steps(2);
        assert_eq!(*h.state().session.tools.brush, before);
        assert_eq!(h.get_by_role_and_label(Role::CheckBox, "Enable Transfer").accesskit_node().toggled(), Some(Toggled::True));

        h.state_mut().session.tools.brush.pressure_opacity = false;
        h.run_steps(2);
        let expected = if transfer { Toggled::True } else { Toggled::False };
        assert_eq!(h.get_by_role_and_label(Role::CheckBox, "Enable Transfer").accesskit_node().toggled(), Some(expected));
        assert_eq!(h.query_all_by_role(Role::ComboBox).next().unwrap().accesskit_node().value().as_deref(), Some("Off"));
        assert!(h.query_all_by_label(PRESSURE_OVERRIDE_LABEL).next().is_none());
    }
}

#[test]
fn switching_away_from_loaded_rotation_hides_the_curve_in_the_selection_frame() {
    let mut h = harness(6, Tool::Pencil);
    let app = h.state_mut();
    app.session.tools.brush.transfer.enabled = true;
    app.session.tools.brush.transfer.opacity.control = Control::Rotation;
    app.ui.brush_curves_open.insert("brush-opacity-ctl");
    h.run_steps(3);
    assert!(h.query_all_by_role(Role::Button).any(|node| node.accesskit_node().label().as_deref() == Some("Soft")));

    h.query_all_by_role(Role::ComboBox).next().unwrap().click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, "Off").click();
    h.step();
    assert_eq!(h.state().session.tools.brush.transfer.opacity.control, Control::Off);
    assert!(!h.query_all_by_role(Role::Button).any(|node| node.accesskit_node().label().as_deref() == Some("Soft")));
}

#[test]
fn manual_pen_pressure_does_not_switch_on_the_options_bar_toggle() {
    let mut h = harness(1, Tool::Pencil);
    h.query_all_by_role(Role::ComboBox).next().unwrap().click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, "Pen Pressure").click();
    h.run_steps(3);
    assert_controller(&h, "Pen Pressure", false);
    assert!(!h.state().session.tools.brush.pressure_size);
    assert_eq!(h.state().session.tools.brush.shape_dynamics.size.control, Control::PenPressure);
}

#[test]
fn other_tools_keep_their_saved_control_editable() {
    let mut h = harness(1, Tool::Brush);
    h.state_mut().session.tools.brush.pressure_size = true;
    h.run_steps(2);
    assert_controller(&h, "Fade", false);
}
