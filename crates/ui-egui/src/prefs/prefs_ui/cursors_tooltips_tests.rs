//! #16833: every control on Preferences › Cursors shows its own tooltip on hover, and nothing extra at rest.
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The page's controls: the group they sit in, their role (`None`: the only node with that label) and their label.
const CONTROLS: [(&str, Option<Role>, &str); 11] = [
    ("Painting Cursors", Some(Role::RadioButton), "Standard"),
    ("Painting Cursors", Some(Role::RadioButton), "Precise"),
    ("Painting Cursors", Some(Role::RadioButton), "Normal Brush Tip"),
    ("Painting Cursors", Some(Role::RadioButton), "Full Size Brush Tip"),
    ("Painting Cursors", Some(Role::CheckBox), "Show Crosshair in Brush Tip"),
    ("Painting Cursors", Some(Role::CheckBox), "Show Only Crosshair While Painting"),
    ("Painting Cursors", Some(Role::CheckBox), "No Cursor While Painting"),
    ("Other Cursors", Some(Role::RadioButton), "Standard"),
    ("Other Cursors", Some(Role::RadioButton), "Precise"),
    ("Brush Preview", None, "Brush Preview Color"),
    ("Painting Cursors", Some(Role::ComboBox), "Brush Tip Outline"),
];

fn harness(show_tooltips: bool) -> H {
    // These tests wait for tooltips, so the virtual clock can advance 50 ms per frame.
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_step_dt(0.05).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.background_jobs = false;
        app.run("prefs.set", json!({"values": {"interface.showTooltips": show_tooltips}})).unwrap();
        crate::prefs_ui::open_preferences(&mut app, "cursors");
        app
    });
    h.run_steps(5);
    h
}

fn tips(h: &H) -> Vec<String> {
    h.query_all_by_role(Role::Tooltip).filter_map(|node| node.accesskit_node().label()).filter(|label| !label.is_empty()).collect()
}

/// Rests the pointer on the control long enough for the tooltip delay; returns its description and the tips shown.
fn hover(h: &mut H, (group, role, label): (&str, Option<Role>, &str)) -> (Option<String>, Vec<String>) {
    let (center, description) = {
        let group = h.get_by_role_and_label(Role::Group, group);
        let node = match role {
            Some(role) => group.get_by_role_and_label(role, label),
            None => group.get_by_label(label),
        };
        (node.rect().center(), node.accesskit_node().description())
    };
    h.hover_at(egui::pos2(5.0, 995.0));
    h.run_steps(4);
    h.hover_at(center);
    // Leave at least 600 ms after hover settles, with time for the tooltip to appear.
    h.run_steps(17);
    (description, tips(h))
}

#[test]
fn every_control_shows_its_own_tooltip_on_hover_and_none_at_rest() {
    let mut h = harness(true);
    assert!(tips(&h).is_empty(), "the resting page shows no tooltip: {:?}", tips(&h));
    let mut seen: Vec<String> = Vec::new();
    for control in CONTROLS {
        let (description, shown) = hover(&mut h, control);
        assert_eq!(shown.len(), 1, "{control:?} shows one tooltip: {shown:?}");
        assert_eq!(description.as_deref(), Some(shown[0].as_str()), "{control:?}: the tooltip is also the accessible description");
        assert!(!seen.contains(&shown[0]), "{control:?} has a tooltip of its own, not {:?}", shown[0]);
        seen.push(shown[0].clone());
    }
}

#[test]
fn show_tooltips_off_hides_the_cursors_tooltips() {
    let mut h = harness(false);
    for control in [CONTROLS[0], CONTROLS[4], CONTROLS[9]] {
        let (_, shown) = hover(&mut h, control);
        assert!(shown.is_empty(), "{control:?} shows no tooltip with Show Tooltips off: {shown:?}");
    }
}
