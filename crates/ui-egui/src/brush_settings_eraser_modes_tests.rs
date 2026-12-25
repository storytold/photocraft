//! #25421: the Eraser's Brush mode greys Color Dynamics and Wet Edges (#27445). Its Pencil mode greys Color Dynamics, Wet Edges and Build-up in the Brush
//! Settings page list and shows Build-up clear; its Block mode greys every page, clear, and the
//! Brush Tip Shape controls, with the tip's Size and Spacing empty (#26585). The stored flags and
//! values stay, so the Brush mode shows them again.

use egui::accesskit::{Role, Toggled};
use egui::vec2;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};

use crate::PhotocraftApp;
use crate::state::Tool;
use crate::theme::AppTheme;

/// Pages with an enable box, in the page list's order.
const PANES: [&str; 7] = ["Shape Dynamics", "Scattering", "Texture", "Dual Brush", "Color Dynamics", "Transfer", "Brush Pose"];
/// Switch rows: their one check box is named by the page.
const SWITCHES: [&str; 5] = ["Noise", "Wet Edges", "Build-up", "Smoothing", "Protect Texture"];
/// Pages the Eraser greys in Pencil mode (measured in the reference application).
const PENCIL_GREYED: [&str; 3] = ["Color Dynamics", "Wet Edges", "Build-up"];

/// Pages the Eraser greys in Brush mode (#27445).
const BRUSH_GREYED: [&str; 2] = ["Color Dynamics", "Wet Edges"];

/// The Brush Settings panel as the dock draws it for the Eraser, with every page's stored flag on.
fn panel() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.ui.tool = Tool::Eraser;
    app.ui.brush_section = 0;
    let brush = &mut app.session.tools.brush;
    brush.shape_dynamics.enabled = true;
    brush.scattering.enabled = true;
    brush.texture.enabled = true;
    brush.dual_brush.enabled = true;
    brush.color_dynamics.enabled = true;
    brush.transfer.enabled = true;
    brush.pose.enabled = true;
    brush.noise = true;
    brush.wet_edges = true;
    brush.build_up = true;
    brush.smoothing.enabled = true;
    brush.protect_texture = true;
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

fn set_mode(h: &mut Harness<'static, Box<PhotocraftApp>>, mode: &str) {
    h.state_mut().ui.tool_options.eraser_mode = mode.to_owned();
    h.run_steps(2);
}

/// Whether the page's check box ("Enable {page}" on a pane row, the page's name on a switch row) is greyed, and
/// whether it shows ticked.
fn check_box(h: &Harness<'static, Box<PhotocraftApp>>, page: &str) -> (bool, bool) {
    let label = if SWITCHES.contains(&page) { page.to_owned() } else { format!("Enable {page}") };
    let node = h
        .query_all_by_role(Role::CheckBox)
        .find(|node| node.accesskit_node().label().as_deref() == Some(label.as_str()))
        .unwrap_or_else(|| panic!("the {label} check box"));
    let node = node.accesskit_node();
    (node.is_disabled(), node.toggled() == Some(Toggled::True))
}

#[test]
fn pencil_mode_greys_three_pages_and_shows_build_up_clear_and_brush_mode_shows_it_again() {
    let mut h = panel();
    let stored = h.state().session.tools.brush.clone();
    set_mode(&mut h, "pencil");
    for page in PANES.into_iter().chain(SWITCHES) {
        let (greyed, ticked) = check_box(&h, page);
        assert_eq!(greyed, PENCIL_GREYED.contains(&page), "Pencil mode: {page} greyed");
        assert_eq!(ticked, page != "Build-up", "Pencil mode: {page} ticked");
    }
    set_mode(&mut h, "brush");
    for page in PANES.into_iter().chain(SWITCHES) {
        assert_eq!(check_box(&h, page), (BRUSH_GREYED.contains(&page), true), "back in Brush mode: {page} ticked, greyed only when unused");
    }
    assert_eq!(h.state().session.tools.brush, stored, "switching modes keeps the stored brush settings");
}

#[test]
fn block_mode_greys_every_page_clear_and_the_tip_shape_controls() {
    let mut h = panel();
    let stored = h.state().session.tools.brush.clone();
    let size_live = |h: &Harness<'static, Box<PhotocraftApp>>| h.query_all_by_label("Size").any(|node| !node.accesskit_node().is_disabled());
    assert!(size_live(&h), "Brush mode: the tip's Size takes input");
    set_mode(&mut h, "block");
    for page in PANES.into_iter().chain(SWITCHES) {
        assert_eq!(check_box(&h, page), (true, false), "Block mode: {page} greyed and clear");
    }
    assert!(!size_live(&h), "Block mode: the tip's Size is greyed");
    set_mode(&mut h, "brush");
    assert!(size_live(&h), "back in Brush mode the tip's Size takes input again");
    assert_eq!(h.state().session.tools.brush, stored, "switching modes keeps the stored brush settings");
}

/// CodeRabbit: Color Dynamics selected with the Brush keeps its pane when the tool changes to the Eraser, and the pane is
/// greyed: the page's own flag stays on, which is all the pane checks.
#[test]
fn a_greyed_page_selected_before_the_tool_changed_takes_no_input() {
    let mut h = panel();
    h.state_mut().ui.tool = Tool::Brush;
    h.state_mut().ui.brush_section = 5;
    h.run_steps(2);
    let fields =
        |h: &Harness<'static, Box<PhotocraftApp>>| h.query_all_by_label("Hue Jitter").map(|node| node.accesskit_node().is_disabled()).collect::<Vec<_>>();
    assert!(fields(&h).iter().any(|greyed| !greyed), "the Brush: Color Dynamics takes input: {:?}", fields(&h));
    h.state_mut().ui.tool = Tool::Eraser;
    for mode in ["brush", "pencil"] {
        set_mode(&mut h, mode);
        assert!(!fields(&h).is_empty() && fields(&h).iter().all(|greyed| *greyed), "{mode} mode: the retained Color Dynamics pane is greyed: {:?}", fields(&h));
    }
    h.state_mut().ui.tool = Tool::Brush;
    h.run_steps(2);
    assert!(fields(&h).iter().any(|greyed| !greyed), "back on the Brush the pane takes input again");
}

/// CodeRabbit: the Mixer Brush greys the same rows, but its retained pane keeps taking input, as before this change.
#[test]
fn the_mixer_brush_keeps_a_retained_pane_live() {
    let mut h = panel();
    h.state_mut().ui.tool = Tool::MixerBrush;
    h.state_mut().ui.brush_section = 5;
    h.run_steps(3);
    let greyed: Vec<bool> = h.query_all_by_label("Hue Jitter").map(|node| node.accesskit_node().is_disabled()).collect();
    assert!(greyed.iter().any(|greyed| !greyed), "the Mixer Brush's Color Dynamics pane takes input: {greyed:?}");
}

/// The number field and the slider of the row `label`: whether each is greyed, and the value it shows.
fn tip_row(h: &Harness<'static, Box<PhotocraftApp>>, label: &str) -> [(bool, Option<f64>); 2] {
    [Role::SpinButton, Role::Slider].map(|role| {
        let node = h
            .query_all_by_role(role)
            .find(|node| node.accesskit_node().label().is_some_and(|name| name.starts_with(label)))
            .unwrap_or_else(|| panic!("the {label} {role:?}"));
        let node = node.accesskit_node();
        (node.is_disabled(), node.numeric_value())
    })
}

/// #26585: Block mode has no tip, so Size and Spacing show no value on both pages that hold a tip; the other modes
/// show the stored values.
#[test]
fn block_mode_shows_size_and_spacing_empty_and_the_other_modes_show_the_stored_values() {
    let mut h = panel();
    let brush = &mut h.state_mut().session.tools.brush;
    (brush.size, brush.spacing, brush.spacing_enabled) = (40.0, 0.3, true);
    (brush.dual_brush.size, brush.dual_brush.spacing) = (70.0, 0.6);
    let stored = h.state().session.tools.brush.clone();
    for (page, size, spacing) in [(0, 40.0, 30.0), (4, 70.0, 60.0)] {
        h.state_mut().ui.brush_section = page;
        for mode in ["brush", "block", "pencil", "block", "brush"] {
            set_mode(&mut h, mode);
            for (label, value) in [("Size", size), ("Spacing", spacing)] {
                let expected = if mode == "block" { (true, None) } else { (false, Some(value)) };
                assert_eq!(tip_row(&h, label), [expected; 2], "{mode} mode, page {page}: {label}'s field and slider");
            }
        }
    }
    assert_eq!(h.state().session.tools.brush, stored, "switching modes keeps the stored brush settings");
}
