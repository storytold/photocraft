//! #17756: Mixer Brush greys Dual Brush, Color Dynamics, Noise and Wet Edges in the Brush Settings
//! page list, and greys the Opacity Jitter row on Transfer. Stored values stay; other tools keep
//! today's page states.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use photocraft_engine::BrushSettings;
use photocraft_engine::paint::{Control, Dynamic};

use crate::PhotocraftApp;
use crate::panels::brush_panel::{SECTIONS, section_flag, section_usable};
use crate::panels::brush_sections::section_body;
use crate::state::Tool;
use crate::theme::AppTheme;

/// Pages the Mixer Brush greys: Dual Brush, Color Dynamics, Noise, Wet Edges.
const MIXER_GREYED: [usize; 4] = [4, 5, 8, 9];

#[test]
fn mixer_brush_greys_dual_color_noise_and_wet_edges_other_tools_keep_every_page() {
    for (i, (name, _)) in SECTIONS.iter().enumerate() {
        let mixer_greyed = MIXER_GREYED.contains(&i);
        assert_eq!(!section_usable(Tool::MixerBrush, i), mixer_greyed, "Mixer Brush: {name}");
        for tool in Tool::ALL.iter().copied().filter(|t| *t != Tool::MixerBrush) {
            assert!(section_usable(tool, i), "{tool:?} keeps {name} live");
        }
    }
}

#[test]
fn greyed_pages_keep_stored_flags_when_the_mixer_brush_is_active() {
    let mut brush = BrushSettings::default();
    brush.dual_brush.enabled = true;
    brush.color_dynamics.enabled = true;
    brush.noise = true;
    brush.wet_edges = true;
    let before = brush.clone();
    for i in MIXER_GREYED {
        assert!(!section_usable(Tool::MixerBrush, i), "{}", SECTIONS[i].0);
        // A refused page does not clear its flag: the panel keeps the stored value for the Brush tool.
        if let Some(flag) = section_flag(&mut brush, i) {
            assert!(*flag, "{} stays on", SECTIONS[i].0);
        }
    }
    assert_eq!(brush, before);
    assert!(section_usable(Tool::Brush, 4) && section_usable(Tool::Brush, 8));
}

struct TransferState {
    app: Box<PhotocraftApp>,
    brush: BrushSettings,
    tool: Tool,
}

fn transfer_harness(brush: BrushSettings, tool: Tool) -> Harness<'static, TransferState> {
    let mut ready = false;
    let state = TransferState { app: PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default()), brush, tool };
    let mut h = Harness::builder().with_context(state.app.ctx().clone()).with_size(vec2(340.0, 1400.0)).build_ui_state(
        move |ui, state: &mut TransferState| {
            if !ready {
                PhotocraftApp::setup_context(ui.ctx(), AppTheme::pro_medium());
                ready = true;
                return;
            }
            section_body(&mut state.app, ui, &mut state.brush, 6, state.tool);
        },
        state,
    );
    h.run_steps(3);
    h
}

fn spin<'h>(h: &'h Harness<'static, TransferState>, value: f64) -> egui_kittest::Node<'h> {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().numeric_value() == Some(value))
        .unwrap_or_else(|| panic!("a number field showing {value}"))
}

fn opacity_jitter_brush() -> BrushSettings {
    let mut b = BrushSettings::default();
    b.transfer.enabled = true;
    b.transfer.opacity = Dynamic { control: Control::Fade, jitter: 0.13, minimum: 0.17, fade_steps: 119, ..Default::default() };
    b.transfer.flow = Dynamic { control: Control::Fade, jitter: 0.27, minimum: 0.29, fade_steps: 229, ..Default::default() };
    b
}

#[test]
fn opacity_jitter_is_greyed_on_the_mixer_brush_and_keeps_its_values() {
    let mut h = transfer_harness(opacity_jitter_brush(), Tool::Brush);
    let before = h.state().brush.clone();
    for value in [13.0, 17.0, 119.0] {
        assert!(!spin(&h, value).accesskit_node().is_disabled(), "Brush: Opacity Jitter {value} live");
    }
    h.state_mut().tool = Tool::MixerBrush;
    h.run_steps(2);
    for value in [13.0, 17.0, 119.0] {
        assert!(spin(&h, value).accesskit_node().is_disabled(), "Mixer Brush: Opacity Jitter {value} greyed");
    }
    for value in [27.0, 29.0, 229.0] {
        assert!(!spin(&h, value).accesskit_node().is_disabled(), "Mixer Brush: Flow Jitter stays live");
    }
    assert_eq!(h.state().brush.transfer.opacity, before.transfer.opacity, "stored Opacity Jitter stays");
    h.state_mut().tool = Tool::Brush;
    h.run_steps(2);
    for value in [13.0, 17.0, 119.0] {
        assert!(!spin(&h, value).accesskit_node().is_disabled(), "Brush again: Opacity Jitter returns live");
    }
    assert_eq!(h.state().brush, before, "switching tools only changes availability");
}
