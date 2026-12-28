//! #25968: every control on Preferences › Performance explains itself in a tooltip on hover, draws no caption line for
//! it.
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The page's controls by role and label, as the accessibility tree names them. GPU Backend is in the dialog of Advanced
/// Settings….
const CONTROLS: &[(Role, &str)] = &[
    (Role::SpinButton, "Let PhotoCraft Use:"),
    (Role::Slider, "Let PhotoCraft Use:"),
    (Role::Button, "Use Less Memory"),
    (Role::Button, "Use More Memory"),
    (Role::SpinButton, "History States:"),
    (Role::SpinButton, "Cache Levels:"),
    (Role::ComboBox, "Cache Tile Size:"),
    (Role::CheckBox, "Low Resolution Previews"),
    (Role::CheckBox, "Low-Latency Drawing (vsync off, applies at next launch)"),
    (Role::SpinButton, "GPU Memory (MB, 0 = Automatic)"),
    (Role::SpinButton, "Effect Cache (MB)"),
    (Role::CheckBox, "Use Graphics Processor"),
    (Role::Button, "Advanced Settings…"),
    (Role::CheckBox, "Multithreaded compositing"),
    (Role::CheckBox, "Foreground Composite Caching"),
    (Role::Button, "Web / UI Design"),
    (Role::Button, "Default / Photos"),
    (Role::Button, "Huge Pixel Dimensions"),
];

/// Where the pointer rests away from every control: outside the Preferences window.
const AWAY: egui::Pos2 = egui::pos2(5.0, 995.0);

/// Preferences open on the Performance page.
fn harness() -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.background_jobs = false;
        crate::prefs_ui::open_preferences(&mut app, "performance");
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

/// Moves the pointer away until no tooltip shows, brings the control into the page's view, rests the pointer on it
/// past the tooltip delay, and returns its description and the tooltips shown.
fn hover(h: &mut H, (role, label): (Role, &str)) -> (Option<String>, Vec<String>) {
    h.hover_at(AWAY);
    h.step();
    advance_clock(h, 0.25);
    assert!(tips(h).is_empty(), "{label}: no tooltip away from the controls: {:?}", tips(h));
    h.get_by_role_and_label(role, label).scroll_to_me();
    h.run_steps(4);
    let (center, description) = {
        let node = h.get_by_role_and_label(role, label);
        let rect = node.rect();
        assert!(rect.height() > 0.0 && rect.max.y <= 1000.0, "{label} is in view after scrolling: {rect:?}");
        (rect.center(), node.accesskit_node().description())
    };
    h.hover_at(center);
    h.step();
    advance_clock(h, 0.75);
    h.step();
    (description, tips(h))
}

#[test]
fn every_performance_control_has_a_tooltip_and_no_caption_line() {
    let mut h = harness();
    let mut seen: Vec<String> = Vec::new();
    for &(role, label) in CONTROLS {
        // A combo box's value may stand in its description; it is hovered below.
        if role != Role::ComboBox {
            let tip = h.get_by_role_and_label(role, label).accesskit_node().description().unwrap_or_default();
            assert!(!tip.trim().is_empty(), "{label} explains itself");
            if label == "Foreground Composite Caching" {
                assert_eq!(tip, "Cache layers above the active layer, for potentially improved compositing performance.");
            }
            seen.push(tip);
        }
    }
    // One control the window draws from its rule and one PhotoCraft draws itself.
    for which in [(Role::ComboBox, "Cache Tile Size:"), (Role::Button, "Advanced Settings…")] {
        let (description, shown) = hover(&mut h, which);
        assert_eq!(shown.len(), 1, "{which:?} shows one tooltip: {shown:?}");
        if which.0 != Role::ComboBox {
            let words = |text: &str| text.trim_end_matches('.').to_owned();
            assert_eq!(description.as_deref().map(words), Some(words(&shown[0])), "{which:?}: the tooltip is also the accessible description");
        }
        seen.push(shown[0].clone());
    }
    let (description, shown) = hover(&mut h, (Role::CheckBox, "Foreground Composite Caching"));
    let help = "Cache layers above the active layer, for potentially improved compositing performance.";
    assert_eq!(description.as_deref(), Some(help));
    assert_eq!(shown, [help]);

    h.hover_at(AWAY);
    h.step();
    advance_clock(&mut h, 0.25);
    for sentence in &seen {
        let drawn: Vec<_> = h.query_all_by_label(sentence).map(|node| node.accesskit_node().role()).collect();
        assert!(drawn.is_empty(), "{sentence:?} is hover text only, not a line on the page: {drawn:?}");
    }

    h.get_by_role_and_label(Role::Button, "Advanced Settings…").click();
    h.run_steps(4);
    let (_, shown) = hover(&mut h, (Role::ComboBox, "GPU Backend"));
    assert_eq!(shown.len(), 1, "GPU Backend in the dialog: {shown:?}");
}

/// Every Linux-only Performance row the window draws from its rule has a tip in the table, so the page is covered on
/// Linux too, where these rows show (the harness above runs on every platform and lists only the rows all of them
/// show). The GPU adapter is drawn by `custom_rows` with its own tip.
#[test]
fn the_linux_only_rows_drawn_from_their_rules_have_a_tip_in_the_table() {
    for path in photocraft_engine::prefs::LINUX_ONLY.iter().filter(|path| **path != "performance.gpuAdapter") {
        let key = path.strip_prefix("performance.").expect("a Performance row");
        assert!(super::PERFORMANCE_HELP.iter().any(|(k, _)| *k == key), "{path} has no entry in PERFORMANCE_HELP");
    }
}
