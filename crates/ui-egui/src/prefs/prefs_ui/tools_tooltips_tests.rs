//! #19008: every control on Preferences › Tools explains itself in a tooltip on hover, draws no caption line for it,
//! and either Show Tooltips switch off hides those tooltips.
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The pressure curve's graph: the innermost group named after the editor.
const GRAPH: (Role, &str) = (Role::Group, "Pressure Curve");

/// The page's controls by role and label, as the accessibility tree names them.
/// Show Tooltips is not among them: #17388 made it the Notifications page's one Tooltips switch.
const CONTROLS: &[(Role, &str)] = &[
    (Role::CheckBox, "Use Shift Key for Tool Switch"),
    (Role::CheckBox, "Zoom Clicked Point to Center"),
    (Role::CheckBox, "Enable Flick Panning"),
    (Role::CheckBox, "Vary Round Brush Hardness based on HUD vertical movement"),
    (Role::CheckBox, "Disable brush opacity based on HUD vertical movement"),
    (Role::CheckBox, "Snap Vector Tools and Transforms to Pixel Grid"),
    (Role::ComboBox, "Show Transformation Values"),
    (Role::CheckBox, "Show Reference Point when using Transform"),
    (Role::CheckBox, "Show highlight on rollover"),
    (Role::CheckBox, "Overscroll"),
    (Role::CheckBox, "Double Click Layer Mask Launches Select and Mask Workspace"),
    (Role::ComboBox, "Right click with painting tools"),
    (Role::CheckBox, "Use tablet pressure"),
    (Role::CheckBox, "Disable touch drawing"),
    (Role::CheckBox, "Use Paintbrush Tip to Erase While Using a Stylus Eraser"),
    #[cfg(target_os = "windows")]
    (Role::CheckBox, "Use WinTab"),
    GRAPH,
    (Role::Button, "Linear"),
    (Role::Button, "Soft"),
    (Role::Button, "Hard"),
    (Role::CheckBox, "Bundle Arrow-Key Nudges"),
    (Role::SpinButton, "Nudge Bundle Pause (ms)"),
    (Role::CheckBox, "Enable Gestures"),
];

/// Where the pointer rests away from every control: outside the Preferences window.
const AWAY: egui::Pos2 = egui::pos2(5.0, 995.0);

fn harness() -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.background_jobs = false;
        crate::prefs_ui::open_preferences(&mut app, "tools");
        app
    });
    h.run_steps(5);
    h
}

fn tips(h: &H) -> Vec<String> {
    h.query_all_by_role(Role::Tooltip).filter_map(|node| node.accesskit_node().label()).filter(|label| !label.is_empty()).collect()
}

/// Advance the input clock while keeping the pointer stationary.
fn advance_clock(h: &mut H, seconds: f64) {
    let now = h.ctx.input(|input| input.time);
    h.input_mut().time = Some(now + seconds);
    h.step();
    h.input_mut().time = None;
}

/// The control's node; the graph is the smallest of the groups that carry the editor's name.
fn control<'h>(h: &'h H, (role, label): (Role, &'h str)) -> egui_kittest::Node<'h> {
    if (role, label) == GRAPH {
        let area = |node: &egui_kittest::Node<'_>| node.rect().area();
        return h.query_all_by_role_and_label(role, label).min_by(|a, b| area(a).total_cmp(&area(b))).expect("the pressure graph is on the page");
    }
    h.get_by_role_and_label(role, label)
}

/// Moves the pointer away until no tooltip shows, brings the control into the page's view, rests the pointer on it
/// past the tooltip delay, and returns its description and the tooltips shown.
fn hover(h: &mut H, which: (Role, &str)) -> (Option<String>, Vec<String>) {
    h.hover_at(AWAY);
    h.step();
    // Let the previous tooltip's grace period expire before testing the next control.
    advance_clock(h, 0.25);
    assert!(tips(h).is_empty(), "{which:?}: no tooltip away from the controls: {:?}", tips(h));
    control(h, which).scroll_to_me();
    h.run_steps(4);
    let (center, description) = {
        let node = control(h, which);
        let rect = node.rect();
        assert!(rect.height() > 0.0 && rect.max.y <= 1000.0, "{which:?} is in view after scrolling: {rect:?}");
        (rect.center(), node.accesskit_node().description())
    };
    h.hover_at(center);
    h.step();
    advance_clock(h, 0.75);
    h.step();
    (description, tips(h))
}

#[test]
fn every_tools_control_shows_its_own_tooltip_and_no_caption_line() {
    let mut h = harness();
    assert!(tips(&h).is_empty(), "the resting page shows no tooltip: {:?}", tips(&h));
    let mut seen: Vec<String> = Vec::new();
    for &which in CONTROLS {
        let (description, shown) = hover(&mut h, which);
        assert_eq!(shown.len(), 1, "{which:?} shows one tooltip: {shown:?}");
        assert!(!seen.contains(&shown[0]), "{which:?} has a tooltip of its own, not {:?}", shown[0]);
        // The graph's tip shows at the pointer, a surface with no tip part of its own; every other control carries
        // its tip as its accessible description.
        if which != GRAPH {
            // A setting that takes effect at the next launch has the window's restart note after its tooltip text.
            let described = description.as_deref().map(|d| {
                let d = d.strip_suffix(" Applies at next launch.").unwrap_or(d);
                d.trim_end_matches('.')
            });
            let tip = shown[0].trim_end_matches('.');
            assert_eq!(described, Some(tip), "{which:?}: the tooltip is also the accessible description");
        }
        seen.push(shown[0].clone());
    }
    h.hover_at(AWAY);
    h.step();
    advance_clock(&mut h, 0.25);
    assert!(tips(&h).is_empty(), "no tooltip once the pointer left: {:?}", tips(&h));
    for sentence in &seen {
        let drawn: Vec<_> = h.query_all_by_label(sentence).map(|node| node.accesskit_node().role()).collect();
        assert!(drawn.is_empty(), "{sentence:?} is hover text only, not a line on the page: {drawn:?}");
    }
}

#[test]
fn either_show_tooltips_switch_off_hides_the_tools_tooltips() {
    let mut h = harness();
    let sample = [CONTROLS[9], CONTROLS[11], GRAPH, (Role::Button, "Soft"), (Role::SpinButton, "Nudge Bundle Pause (ms)")];
    for (interface_on, tools_on) in [(false, true), (true, false), (true, true)] {
        h.state_mut().session.edit_prefs(|p| {
            p.interface.show_tooltips = interface_on;
            p.tools.show_tooltips = tools_on;
        });
        h.run_steps(3);
        for which in sample {
            let (_, shown) = hover(&mut h, which);
            assert_eq!(!shown.is_empty(), interface_on && tools_on, "{which:?}: Interface {interface_on}, Tools {tools_on}: {shown:?}");
        }
    }
}
