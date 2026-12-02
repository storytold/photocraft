//! #17757: Transfer's Flow and Opacity menus omit Rotation while loaded Rotation controls keep painting.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::BrushSettings;
use photocraft_engine::paint::{self, BrushPreset, Control, Stroke, StrokePoint};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;
use crate::theme::AppTheme;

const FIVE: [&str; 5] = ["Off", "Fade", "Pen Pressure", "Pen Tilt", "Stylus Wheel"];

struct State {
    app: Box<PhotocraftApp>,
    brush: BrushSettings,
}

fn harness(section: usize, brush: BrushSettings) -> Harness<'static, State> {
    let mut ready = false;
    let state = State { app: PhotocraftApp::new(photocraft_engine::Session::new(), Default::default()), brush };
    let mut h = Harness::builder().with_context(state.app.ctx().clone()).with_size(egui::vec2(340.0, 1400.0)).build_ui_state(
        move |ui, state: &mut State| {
            if !ready {
                PhotocraftApp::setup_context(ui.ctx(), AppTheme::pro_medium());
                ready = true;
                return;
            }
            crate::panels::brush_sections::section_body(&mut state.app, ui, &mut state.brush, section, Tool::MixerBrush);
        },
        state,
    );
    h.run_steps(3);
    h
}

/// The choices of one Control row, in visual order, with its popup closed afterwards.
fn entries(h: &mut Harness<'static, State>, index: usize) -> Vec<String> {
    h.query_all_by_role(Role::ComboBox).nth(index).expect("the Control row").click();
    h.run_steps(3);
    let mut rows: Vec<_> =
        h.query_all_by_role(Role::ListBoxOption).map(|node| (node.rect().top(), node.accesskit_node().label().unwrap_or_default())).collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    let names = rows.into_iter().map(|(_, label)| label).collect();
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    names
}

#[test]
fn opacity_and_flow_offer_only_the_five_measured_controls() {
    for control in [Control::Off, Control::Rotation, Control::Direction] {
        let mut brush = BrushSettings::default();
        brush.transfer.opacity.control = control;
        brush.transfer.flow.control = control;
        let mut h = harness(6, brush);
        assert_eq!(entries(&mut h, 0), FIVE);
        assert_eq!(entries(&mut h, 1), FIVE);
        assert_eq!(h.state().brush.transfer.opacity.control, control, "opening the menu leaves the saved setting alone");
        assert_eq!(h.state().brush.transfer.flow.control, control);
    }
}

#[test]
fn wetness_mix_angle_and_unmeasured_controls_keep_their_entries() {
    let mut six = FIVE.to_vec();
    six.push("Rotation");
    let mut transfer = harness(6, BrushSettings::default());
    assert_eq!(entries(&mut transfer, 2), six);
    assert_eq!(entries(&mut transfer, 3), six);
    let mut shape = harness(1, BrushSettings::default());
    assert_eq!(entries(&mut shape, 0), six, "Size Jitter keeps its entries");
    let mut angle = six.clone();
    angle.extend(["Initial Direction", "Direction"]);
    assert_eq!(entries(&mut shape, 1), angle);
    let mut color = harness(5, BrushSettings::default());
    assert_eq!(entries(&mut color, 0), six, "Foreground/Background Jitter keeps its entries");
}

#[test]
fn rotation_loaded_by_command_or_preset_keeps_the_same_dabs_after_the_menu_opens() {
    let mut brush = BrushSettings::default();
    brush.transfer.enabled = true;
    brush.transfer.opacity.control = Control::Rotation;
    brush.transfer.flow.control = Control::Rotation;
    for preset in [false, true] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        if preset {
            let loaded: BrushPreset = serde_json::from_value(json!({"name": "Legacy Rotation", "brush": brush})).unwrap();
            std::sync::Arc::make_mut(&mut *app.session.tools.presets).push(loaded);
            app.run("tools.setBrush", json!({"preset": "Legacy Rotation"})).unwrap();
        } else {
            app.run("tools.setBrush", json!({"brush": brush})).unwrap();
        }
        let loaded = (*app.session.tools.brush).clone();
        let mut h = harness(6, loaded.clone());
        assert_eq!(entries(&mut h, 0), FIVE);
        assert_eq!(entries(&mut h, 1), FIVE);
        assert_eq!(h.state().brush, loaded);
        for rotation in [90.0, 180.0, 270.0] {
            let points = vec![StrokePoint { rotation, ..StrokePoint::new(16.0, 16.0, 1.0) }];
            let before = paint::dabs(&Stroke { brush: loaded.clone(), points: points.clone() });
            let after = paint::dabs(&Stroke { brush: h.state().brush.clone(), points });
            assert_eq!(after, before, "preset={preset}, rotation={rotation}");
            let dab = after.first().expect("the loaded brush still paints");
            assert_eq!(dab.opacity, rotation / 360.0);
            assert_eq!(dab.alpha, rotation / 360.0);
        }
    }
}
