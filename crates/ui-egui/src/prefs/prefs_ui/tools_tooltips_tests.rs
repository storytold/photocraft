//! #19008: every control on Preferences › Tools explains itself in a tooltip on hover, draws no caption line for it,
//! and no tooltip shows with either Show Tooltips switch off.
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

/// A description or tooltip without the window's restart note and its last full stop.
fn plain(text: &str) -> &str {
    text.strip_suffix("Applies at next launch.").unwrap_or(text).trim_end().trim_end_matches('.')
}

#[test]
fn every_tools_control_has_its_own_tooltip_shown_on_hover_and_no_caption_line() {
    let mut h = harness();
    assert!(tips(&h).is_empty(), "the resting page shows no tooltip: {:?}", tips(&h));
    // A control's tip is its accessible description, so the tree names them all without a hover. The graph's tip
    // shows at the pointer, a surface with no tip part of its own.
    let mut seen: Vec<String> = Vec::new();
    for &which in CONTROLS.iter().filter(|which| **which != GRAPH) {
        let description = control(&h, which).accesskit_node().description().unwrap_or_default();
        let tip = plain(&description).to_string();
        assert!(!tip.is_empty(), "{which:?} has a tooltip");
        assert!(!seen.contains(&tip), "{which:?} has a tooltip of its own, not {tip:?}");
        seen.push(tip);
    }
    // One control of each kind.
    let hovered = [CONTROLS[0], GRAPH, (Role::Button, "Soft"), (Role::ComboBox, "Show Transformation Values"), (Role::SpinButton, "Nudge Bundle Pause (ms)")];
    for which in hovered {
        let (description, shown) = hover(&mut h, which);
        assert_eq!(shown.len(), 1, "{which:?} shows one tooltip: {shown:?}");
        if which == GRAPH {
            let tip = plain(&shown[0]).to_string();
            assert!(!seen.contains(&tip), "the graph has a tooltip of its own, not {tip:?}");
            seen.push(tip);
        } else {
            assert_eq!(description.as_deref().map(plain), Some(plain(&shown[0])), "{which:?}: the tooltip is also the accessible description");
        }
    }
    h.hover_at(AWAY);
    h.step();
    advance_clock(&mut h, 0.25);
    assert!(tips(&h).is_empty(), "no tooltip once the pointer left: {:?}", tips(&h));
    let texts: Vec<String> = h.root().children_recursive().flat_map(|node| [node.accesskit_node().label(), node.accesskit_node().value()]).flatten().collect();
    for tip in &seen {
        assert!(!texts.iter().any(|text| plain(text) == tip), "{tip:?} is hover text only, not a line on the page");
    }

    // Either of the two older switches turns them off.
    h.state_mut().session.edit_prefs(|p| p.interface.show_tooltips = false);
    h.run_steps(3);
    let (_, shown) = hover(&mut h, GRAPH);
    assert!(shown.is_empty(), "the graph shows no tooltip with Interface's switch off: {shown:?}");
    h.state_mut().session.edit_prefs(|p| {
        p.interface.show_tooltips = true;
        p.tools.show_tooltips = false;
    });
    h.run_steps(3);
    for which in hovered {
        let (_, shown) = hover(&mut h, which);
        assert!(shown.is_empty(), "{which:?} shows no tooltip with Tooltips off: {shown:?}");
    }
}
