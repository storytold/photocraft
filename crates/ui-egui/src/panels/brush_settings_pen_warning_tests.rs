//! #27466: Size Jitter's Control row warns while it is Pen Pressure and no pen has been used.

use super::{NO_PEN_LABEL, PRESSURE_OVERRIDE_LABEL};
use crate::PhotocraftApp;
use crate::panels::region_versions::show_panel;
use crate::state::Tool;
use crate::stylus::PenSample;
use crate::theme::AppTheme;
use egui::Key;
use egui::accesskit::Role;
use egui_kittest::{
    Harness, Node,
    kittest::{NodeT, Queryable},
};
use photocraft_engine::BrushSettings;
use photocraft_engine::paint::Control;

const SHAPE_DYNAMICS: usize = 1;
const TRANSFER: usize = 6;

type Panel = Harness<'static, Box<PhotocraftApp>>;

/// The docked Brush Settings panel on `section`, with the brush changed by `edit`.
fn panel(section: usize, edit: impl FnOnce(&mut BrushSettings)) -> Panel {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.ui.tool = Tool::Brush;
    app.ui.brush_section = section;
    let brush = &mut app.session.tools.brush;
    brush.shape_dynamics.enabled = true;
    brush.transfer.enabled = true;
    edit(brush);
    let mut ready = false;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(900.0, 820.0)).build_ui_state(
        move |ui, app| {
            if !ready {
                PhotocraftApp::setup_context(ui.ctx(), AppTheme::pro_medium());
                ready = true;
                return;
            }
            show_panel(app, ui, "brushSettings");
        },
        app,
    );
    h.run_steps(3);
    h
}

fn size_control(h: &Panel) -> Node<'_> {
    h.query_all_by_role(Role::ComboBox).next().expect("Size Jitter's Control")
}

fn warnings(h: &Panel) -> usize {
    h.query_all_by_label(NO_PEN_LABEL).count()
}

#[test]
fn pen_pressure_warns_left_of_the_control_until_a_pen_is_used() {
    let mut h = panel(SHAPE_DYNAMICS, |b| b.shape_dynamics.size.control = Control::PenPressure);
    assert_eq!(warnings(&h), 1);
    let (icon, control) = (h.get_by_label(NO_PEN_LABEL).rect(), size_control(&h).rect());
    assert!(icon.right() <= control.left() && control.y_range().contains(icon.center().y), "{icon:?} {control:?}");

    h.state().stylus.feed.set(Some(PenSample { pressure: 0.4, ..Default::default() }));
    h.state().stylus.feed.set(None);
    h.run_steps(3);
    assert_eq!(warnings(&h), 0, "a pen was used");
}

/// Picking with the keys adds and removes the icon beside the field, which keeps the focus.
#[test]
fn the_warning_follows_the_picked_control_and_the_field_keeps_the_focus() {
    let mut h = panel(SHAPE_DYNAMICS, |b| b.shape_dynamics.size.control = Control::Fade);
    assert_eq!(warnings(&h), 0);
    let fields: Vec<_> = h.query_all_by_role(Role::ComboBox).map(|field| field.rect()).collect();
    assert_eq!(fields[0].x_range(), fields[2].x_range(), "without the icon the field lines up with Roundness Jitter's");
    size_control(&h).focus();
    h.run_steps(2);
    for (key, control) in [(Key::ArrowDown, Control::PenPressure), (Key::ArrowUp, Control::Fade), (Key::ArrowUp, Control::Off), (Key::ArrowDown, Control::Fade)]
    {
        h.key_press(key);
        h.run_steps(3);
        assert_eq!(h.state().session.tools.brush.shape_dynamics.size.control, control);
        assert_eq!(warnings(&h), usize::from(control == Control::PenPressure), "{control:?}");
        assert!(size_control(&h).accesskit_node().is_focused(), "{control:?}: the field keeps the focus");
    }
}

/// Pressure for Size takes the row over with its own warning, over a saved Pen Pressure too.
#[test]
fn pressure_for_size_shows_its_own_warning_only() {
    let mut h = panel(SHAPE_DYNAMICS, |b| {
        b.shape_dynamics.size.control = Control::PenPressure;
        b.pressure_size = true;
    });
    assert_eq!((warnings(&h), h.query_all_by_label(PRESSURE_OVERRIDE_LABEL).count()), (0, 1));
    let tools = &mut h.state_mut().session.tools;
    tools.brush.pressure_size = false;
    tools.brush_changed();
    h.run_steps(3);
    assert_eq!((warnings(&h), h.query_all_by_label(PRESSURE_OVERRIDE_LABEL).count()), (1, 0));
}

/// Brush Pose with Override Pressure gives a mouse stroke its pressure, so the control works without a pen.
#[test]
fn a_brush_pose_that_sets_the_pressure_needs_no_pen() {
    let mut h = panel(SHAPE_DYNAMICS, |b| {
        b.shape_dynamics.size.control = Control::PenPressure;
        b.pose.enabled = true;
        b.pose.override_pressure = true;
    });
    assert_eq!(warnings(&h), 0);
    let tools = &mut h.state_mut().session.tools;
    tools.brush.pose.enabled = false;
    tools.brush_changed();
    h.run_steps(3);
    assert_eq!(warnings(&h), 1, "without the pose the control needs a pen again");
    let tools = &mut h.state_mut().session.tools;
    tools.brush.pose.enabled = true;
    tools.brush_changed();
    h.run_steps(3);
    assert_eq!(warnings(&h), 0);
    let tools = &mut h.state_mut().session.tools;
    tools.brush.pose.override_pressure = false;
    tools.brush_changed();
    h.run_steps(3);
    assert_eq!(warnings(&h), 1, "a mouse's own full pressure stands");

    h.state_mut().session.prefs.edit(|p| p.tools.use_tablet_pressure = false);
    h.run_steps(3);
    assert_eq!(warnings(&h), 0, "without tablet pressure the pose supplies it");
}

/// What was not measured shows no warning: the other pen controls, and Pen Pressure on the other rows.
#[test]
fn other_controls_and_rows_show_no_warning() {
    for control in [Control::PenTilt, Control::StylusWheel, Control::Rotation] {
        let h = panel(SHAPE_DYNAMICS, |b| b.shape_dynamics.size.control = control);
        assert_eq!(warnings(&h), 0, "{control:?}");
    }
    for section in [SHAPE_DYNAMICS, TRANSFER] {
        let h = panel(section, |b| {
            b.shape_dynamics.size.control = Control::Off;
            b.shape_dynamics.angle.control = Control::PenPressure;
            b.shape_dynamics.roundness.control = Control::PenPressure;
            b.transfer.opacity.control = Control::PenPressure;
            b.transfer.flow.control = Control::PenPressure;
        });
        assert_eq!(warnings(&h), 0, "section {section}");
    }
}
