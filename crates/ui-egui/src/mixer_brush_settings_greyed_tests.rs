//! #17756: Mixer Brush greys Dual Brush, Color Dynamics, Noise and Wet Edges in the Brush Settings
//! page list, and greys the Opacity Jitter row on Transfer. Stored values stay; the pages other
//! tools grey are measured too (#27445, #25421, #28358).

use egui::accesskit::{Role, Toggled};
use egui::vec2;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use photocraft_engine::BrushSettings;
use photocraft_engine::paint::{Control, Dynamic};

use crate::PhotocraftApp;
use crate::panels::brush_sections::section_body;
use crate::state::Tool;
use crate::theme::AppTheme;

/// Pages with an enable box, in the page list's order.
const PANES: [&str; 7] = ["Shape Dynamics", "Scattering", "Texture", "Dual Brush", "Color Dynamics", "Transfer", "Brush Pose"];
/// Switch rows: their one check box is named by the page.
const SWITCHES: [&str; 5] = ["Noise", "Wet Edges", "Build-up", "Smoothing", "Protect Texture"];
/// Pages the Mixer Brush greys (measured in the reference application).
const MIXER_GREYED: [&str; 4] = ["Dual Brush", "Color Dynamics", "Noise", "Wet Edges"];

/// The pages `tool` greys in an RGB document, the Eraser in Brush mode (#27445).
fn greyed_pages(tool: Tool) -> &'static [&'static str] {
    match tool {
        Tool::MixerBrush => &MIXER_GREYED,
        Tool::Move | Tool::ColorReplacement | Tool::SpotHealing => &[
            "Shape Dynamics",
            "Scattering",
            "Texture",
            "Dual Brush",
            "Color Dynamics",
            "Transfer",
            "Brush Pose",
            "Noise",
            "Wet Edges",
            "Build-up",
            "Smoothing",
            "Protect Texture",
        ],
        Tool::Eraser => &["Color Dynamics", "Wet Edges"],
        Tool::CloneStamp => &["Color Dynamics", "Smoothing"],
        Tool::Pencil => &["Wet Edges", "Build-up"],
        Tool::ArtHistoryBrush | Tool::BackgroundEraser | Tool::Blur | Tool::Sharpen | Tool::Smudge | Tool::Healing => &["Build-up"],
        _ => &[],
    }
}

/// The Brush Settings panel as the dock draws it, with the four pages' stored flags on.
fn panel(tool: Tool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.ui.tool = tool;
    app.ui.brush_section = 0;
    let brush = &mut app.session.tools.brush;
    brush.dual_brush.enabled = true;
    brush.color_dynamics.enabled = true;
    brush.noise = true;
    brush.wet_edges = true;
    let mut ready = false;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(900.0, 820.0)).build_ui_state(
        move |ui, app| {
            if !ready {
                PhotocraftApp::setup_context(ui.ctx(), AppTheme::pro_medium());
                ready = true;
                return;
            }
            (crate::panels::registry::entry("brushSettings").expect("the Brush Settings panel").body)(app, ui);
        },
        app,
    );
    h.run_steps(3);
    h
}

/// The page's check box: "Enable {page}" on a pane row, the page's name on a switch row.
fn check_box<'h>(h: &'h Harness<'static, Box<PhotocraftApp>>, page: &str) -> egui_kittest::Node<'h> {
    let label = if SWITCHES.contains(&page) { page.to_owned() } else { format!("Enable {page}") };
    h.query_all_by_role(Role::CheckBox)
        .find(|node| node.accesskit_node().label().as_deref() == Some(label.as_str()))
        .unwrap_or_else(|| panic!("the {label} check box"))
}

#[test]
fn each_tool_greys_its_unused_pages_in_the_list_and_keeps_the_others_live() {
    let mut h = panel(Tool::Brush);
    for tool in Tool::ALL {
        h.state_mut().ui.tool = tool;
        h.run_steps(2);
        for page in PANES.into_iter().chain(SWITCHES) {
            let greyed = greyed_pages(tool).contains(&page);
            assert_eq!(check_box(&h, page).accesskit_node().is_disabled(), greyed, "{tool:?}: {page} greyed");
        }
        for page in ["Dual Brush", "Build-up"] {
            let disabled = h.get_by_label(&format!("Lock: {page}")).accesskit_node().is_disabled();
            assert_eq!(disabled, greyed_pages(tool).contains(&page), "{tool:?}: the {page} lock follows its row");
        }
    }
}

#[test]
fn greyed_pages_ignore_clicks_keep_their_stored_states_and_come_back_on_the_brush_tool() {
    let mut h = panel(Tool::MixerBrush);
    let before = (*h.state().session.tools.brush).clone();
    for page in MIXER_GREYED {
        assert_eq!(check_box(&h, page).accesskit_node().toggled(), Some(Toggled::True), "{page} shows its stored state");
        check_box(&h, page).click();
        h.run_steps(2);
    }
    for page in ["Dual Brush", "Color Dynamics"] {
        h.query_all_by_label(page).find(|n| n.accesskit_node().role() != Role::CheckBox).expect(page).click();
        h.run_steps(2);
    }
    h.get_by_label("Lock: Dual Brush").click();
    h.run_steps(2);
    assert_eq!(*h.state().session.tools.brush, before, "clicks on greyed pages change nothing");
    assert_eq!(h.state().ui.brush_section, 0, "a greyed pane does not open");

    h.state_mut().ui.tool = Tool::Brush;
    h.run_steps(2);
    for page in MIXER_GREYED {
        assert!(!check_box(&h, page).accesskit_node().is_disabled(), "{page} is live on the Brush tool");
        assert_eq!(check_box(&h, page).accesskit_node().toggled(), Some(Toggled::True), "{page} kept its stored state");
    }
    check_box(&h, "Noise").click();
    h.run_steps(2);
    assert!(!h.state().session.tools.brush.noise, "Noise toggles again on the Brush tool");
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
