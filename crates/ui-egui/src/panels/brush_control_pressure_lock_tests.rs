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
use photocraft_engine::paint::{Control, ResponseCurve};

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
fn pencil_pressure_overrides_hide_the_saved_response_curve_until_released() {
    for (section, id, stored, label) in [(1, "brush-size-ctl", Control::Fade, "Fade"), (6, "brush-opacity-ctl", Control::PenPressure, "Pen Pressure")] {
        let opacity = section == 6;
        let mut h = harness(section, Tool::Pencil);
        let brush = &mut h.state_mut().session.tools.brush;
        brush.transfer.enabled = true;
        let dynamic = if opacity { &mut brush.transfer.opacity } else { &mut brush.shape_dynamics.size };
        dynamic.control = stored;
        dynamic.curve = ResponseCurve::new(&[[0.0, 0.0], [0.4, 0.7], [1.0, 1.0]]);
        h.run_steps(3);

        h.get_by_role_and_label(Role::Button, "Response curve").click();
        h.run_steps(3);
        let has_button = |h: &Harness<'static, Box<PhotocraftApp>>, name| {
            h.query_all_by_role(Role::Button).any(|node| node.accesskit_node().label().as_deref() == Some(name))
        };
        assert!(h.state().ui.brush_curves_open.contains(id));
        assert!(has_button(&h, "Soft"), "{id}: the saved curve opens before the override");
        let saved = (*h.state().session.tools.brush).clone();

        let mut overridden = saved.clone();
        overridden.pressure_size = !opacity;
        overridden.pressure_opacity = opacity;
        h.state_mut().session.tools.brush.pressure_size = !opacity;
        h.state_mut().session.tools.brush.pressure_opacity = opacity;
        h.run_steps(3);
        assert_controller(&h, "Pen Pressure", true);
        assert!(!has_button(&h, "Response curve"), "{id}: the curve opener is hidden");
        assert!(!has_button(&h, "Soft"), "{id}: the open editor is hidden");
        assert!(h.state().ui.brush_curves_open.contains(id));
        assert_eq!(*h.state().session.tools.brush, overridden, "{id}: opening the panel did not alter the preset");

        h.state_mut().session.tools.brush.pressure_size = false;
        h.state_mut().session.tools.brush.pressure_opacity = false;
        h.run_steps(3);
        assert_controller(&h, label, false);
        assert!(has_button(&h, "Response curve"), "{id}: the saved control exposes its curve again");
        assert!(has_button(&h, "Soft"), "{id}: the saved curve reopens");
        assert_eq!(*h.state().session.tools.brush, saved);
        h.get_by_role_and_label(Role::Button, "Linear").click();
        h.run_steps(3);
        let brush = &h.state().session.tools.brush;
        let curve = if opacity { &brush.transfer.opacity.curve } else { &brush.shape_dynamics.size.curve };
        assert!(curve.is_linear(), "{id}: the restored curve is editable");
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
    let mut h = harness(1, Tool::CloneStamp);
    h.state_mut().session.tools.brush.pressure_size = true;
    h.run_steps(2);
    assert_controller(&h, "Fade", false);
}

#[test]
fn pressure_overrides_disable_the_minimum_that_painting_ignores() {
    for (section, label, stored) in
        [(1, "Minimum Diameter", Control::Fade), (1, "Minimum Diameter", Control::Off), (6, "Minimum", Control::Fade), (6, "Minimum", Control::Off)]
    {
        let opacity = section == 6;
        let mut h = harness(section, Tool::Pencil);
        let brush = &mut h.state_mut().session.tools.brush;
        brush.transfer.enabled = true;
        if opacity {
            brush.transfer.opacity.control = stored;
            brush.transfer.opacity.jitter = 0.5;
        } else {
            brush.shape_dynamics.size.control = stored;
            brush.shape_dynamics.size.jitter = 0.0;
        }
        h.run_steps(3);
        let disabled = |h: &Harness<'static, Box<PhotocraftApp>>| h.query_all_by_label(label).next().expect(label).accesskit_node().is_disabled();
        assert_eq!(disabled(&h), stored == Control::Off, "{label} follows the saved {stored:?}");

        h.state_mut().session.tools.brush.pressure_size = !opacity;
        h.state_mut().session.tools.brush.pressure_opacity = opacity;
        h.run_steps(3);
        assert!(disabled(&h), "{label} is disabled while the toggle overrides the row (saved {stored:?})");

        if !opacity {
            h.state_mut().session.tools.brush.shape_dynamics.size.jitter = 0.5;
            h.run_steps(3);
            assert!(!disabled(&h), "active Size Jitter still uses Minimum Diameter (saved {stored:?})");

            h.state_mut().session.tools.brush.shape_dynamics.enabled = false;
            h.run_steps(3);
            assert!(!disabled(&h), "Pressure for Size applies Shape Dynamics jitters even when stored enabled is false (#35771)");

            h.state_mut().session.tools.brush.pressure_size = false;
            h.run_steps(3);
            assert!(disabled(&h), "disabled Shape Dynamics without Pressure for Size does not use the jitter floor");

            h.state_mut().session.tools.brush.shape_dynamics.enabled = true;
            h.state_mut().session.tools.brush.pressure_size = true;
            h.run_steps(3);
        }

        h.state_mut().session.tools.brush.pressure_size = false;
        h.state_mut().session.tools.brush.pressure_opacity = false;
        h.run_steps(3);
        assert_eq!(disabled(&h), stored == Control::Off, "{label} follows the saved {stored:?} again");
    }
}
