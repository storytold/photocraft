//! #19893: a single click into the Layers panel's Opacity or Fill value puts a caret there and selects nothing; a
//! double-click still selects the whole value, as in the reference application. The real window, the real pointer.

use egui::Modifiers;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::{PhotocraftApp, state::Tool};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// A document with a Background and a layer at 70 % opacity and fill, that layer active, in the real window.
fn harness() -> AppHarness {
    let mut h = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("layer.setProps", json!({"opacity": 0.7, "fill": 0.7})).unwrap();
        app.ui.tool = Tool::Move;
        app
    });
    h.run_steps(8);
    h
}

/// The (anchor, focus) character positions the focused field reports to assistive technology.
fn selection(h: &AppHarness, name: &str) -> Option<(usize, usize)> {
    let node = h.get_by_role_and_label(Role::SpinButton, name);
    assert!(node.is_focused(), "{name} has the focus");
    node.accesskit_node().text_selection().map(|s| (s.anchor.character_index, s.focus.character_index))
}

fn click_field(h: &mut AppHarness, name: &str, times: usize) {
    let at = h.get_by_role_and_label(Role::SpinButton, name).rect().center();
    for _ in 0..times {
        crate::layers_panel_nodes::click(h, at, Modifiers::NONE);
    }
}

#[test]
fn a_single_click_places_a_caret() {
    for name in ["Opacity", "Fill"] {
        let mut h = harness();
        click_field(&mut h, name, 1);
        let (anchor, focus) = selection(&h, name).expect("the focused field reports its caret");
        assert_eq!(anchor, focus, "a single click in {name} selects nothing");
    }
}

#[test]
fn a_double_click_selects_the_whole_value() {
    for name in ["Opacity", "Fill"] {
        let mut h = harness();
        click_field(&mut h, name, 2);
        let (anchor, focus) = selection(&h, name).expect("the focused field reports its selection");
        assert!(anchor.abs_diff(focus) >= 2, "a double-click in {name} selects the value: {anchor}..{focus}");
    }
}
