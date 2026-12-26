//! #19892: with the Background layer active the Layers panel's Opacity and Fill fields are greyed; a click or a
//! double-click on them takes no focus, so the next Tab hides the panels as usual, as in the reference
//! application. The real window, the real keys.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::{PhotocraftApp, state::Tool};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// A document with only its Background (active), in the real window.
fn harness() -> AppHarness {
    let mut h = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
        app.ui.tool = Tool::Move;
        app
    });
    h.run_steps(8);
    h
}

fn field_focused(h: &AppHarness, name: &str) -> bool {
    h.get_by_role_and_label(Role::SpinButton, name).is_focused()
}

/// Whether the dock (the Layers panel's footer) shows.
fn panels_shown(h: &AppHarness) -> bool {
    h.query_all_by_label_contains("Create a new layer").next().is_some()
}

fn click_field(h: &mut AppHarness, name: &str) {
    let at = h.get_by_role_and_label(Role::SpinButton, name).rect().center();
    crate::layers_panel_nodes::click(h, at, Modifiers::NONE);
}

fn tab(h: &mut AppHarness) {
    h.key_press(Key::Tab);
    h.run_steps(6);
}

#[test]
fn greyed_fields_take_no_focus_and_tab_hides_the_panels() {
    let mut h = harness();
    for name in ["Opacity", "Fill"] {
        assert!(h.get_by_role_and_label(Role::SpinButton, name).accesskit_node().is_disabled(), "{name} is greyed on the Background");
        // The second click makes a double-click of the first.
        for clicks in 1..=2 {
            click_field(&mut h, name);
            assert!(!field_focused(&h, name), "{clicks} click(s) on the greyed {name} take no focus");
        }
        tab(&mut h);
        assert!(!panels_shown(&h), "the next Tab hides the panels after the clicks on {name}");
        tab(&mut h);
        assert!(panels_shown(&h), "Tab again shows them");
    }
}
