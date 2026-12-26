//! #26015: the Workspace page's controls explain themselves, and Tooltips governs their hover text.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

fn page(show_tooltips: bool) -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("prefs.set", json!({"values": {"interface.language": "en", "notifications.showTooltips": show_tooltips}})).unwrap();
        crate::prefs_ui::open_preferences(&mut app, "workspace");
        app
    });
    h.run_steps(5);
    h
}

fn tips(h: &H) -> Vec<String> {
    h.query_all_by_role(Role::Tooltip).filter_map(|node| node.accesskit_node().label()).filter(|label| !label.is_empty()).collect()
}

fn advance_clock(h: &mut H, seconds: f64) {
    let now = h.ctx.input(|input| input.time);
    h.input_mut().time = Some(now + seconds);
    h.step();
    h.input_mut().time = None;
}

#[test]
fn every_workspace_checkbox_has_its_own_tooltip_respecting_the_preference() {
    for show_tooltips in [true, false] {
        let mut h = page(show_tooltips);
        let controls: Vec<_> = h.query_all_by_role(Role::CheckBox).filter_map(|node| node.accesskit_node().label()).collect();
        assert!(controls.len() >= 6, "the Workspace checkboxes: {controls:?}");
        assert!(controls.iter().any(|label| label.eq_ignore_ascii_case("Remember workspace changes")), "the PhotoCraft setting is present");
        let mut seen: Vec<String> = Vec::new();
        for label in controls {
            h.hover_at(egui::pos2(5.0, 995.0));
            h.step();
            advance_clock(&mut h, 0.25);
            assert!(tips(&h).is_empty(), "no tooltip away from {label}");
            let (center, description) = {
                let node = h.get_by_role_and_label(Role::CheckBox, &label);
                (node.rect().center(), node.accesskit_node().description())
            };
            h.hover_at(center);
            h.step();
            advance_clock(&mut h, 0.75);
            h.step();
            let shown = tips(&h);
            if show_tooltips {
                assert_eq!(shown.len(), 1, "{label}: {shown:?}");
                assert!(!seen.contains(&shown[0]), "{label} has its own explanation");
                let described = description.as_deref().map(|d| d.strip_suffix(" Applies at next launch.").unwrap_or(d).trim_end_matches('.'));
                assert_eq!(described, Some(shown[0].trim_end_matches('.')), "{label}: the accessible description explains the setting too");
                seen.push(shown[0].clone());
            } else {
                assert!(shown.is_empty(), "{label}: Tooltips is off, but got {shown:?}");
            }
        }
    }
}
