//! #19890: a value typed into the Layers panel's Opacity or Fill field changes nothing until Tab or Enter, and
//! Escape leaves the layer and the History as they were, as in the reference application. The real window, the
//! real keys.

use egui::Key;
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

/// The active layer's (opacity, fill) and the History's state count.
fn layer_and_history(h: &AppHarness) -> (f32, f32, usize) {
    let st = h.state().session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    (layer.opacity, layer.fill_opacity, st.history.past_len())
}

fn last_state(h: &AppHarness) -> Option<String> {
    h.state().session.active().unwrap().history.entries().last().cloned()
}

/// Clicks into the field `name`, selects its whole value and types `text`.
fn type_into(h: &mut AppHarness, name: &str, text: &str) {
    let at = h.get_by_role_and_label(Role::SpinButton, name).rect().center();
    crate::layers_panel_nodes::click(h, at, egui::Modifiers::NONE);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_steps(2);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(3);
}

#[test]
fn typing_changes_nothing_and_escape_leaves_no_state() {
    for name in ["Opacity", "Fill"] {
        let mut h = harness();
        let before = layer_and_history(&h);
        type_into(&mut h, name, "30");
        assert_eq!(layer_and_history(&h), before, "typing in {name} changes neither the layer nor the History");
        h.key_press(Key::Escape);
        h.run_steps(4);
        assert_eq!(layer_and_history(&h), before, "Escape in {name} leaves the value and the History as they were");
    }
}

#[test]
fn tab_and_enter_commit_one_named_state() {
    for (name, finish, state) in [("Opacity", Key::Enter, "Master Opacity Change"), ("Fill", Key::Tab, "Fill Opacity Change")] {
        let mut h = harness();
        let (opacity, fill, steps) = layer_and_history(&h);
        type_into(&mut h, name, "30");
        h.key_press(finish);
        h.run_steps(4);
        let (opacity_after, fill_after, steps_after) = layer_and_history(&h);
        let changed = if name == "Opacity" { (opacity_after, fill_after) } else { (fill_after, opacity_after) };
        let kept = if name == "Opacity" { fill } else { opacity };
        assert!((changed.0 - 0.3).abs() < 1e-3 && changed.1 == kept, "{finish:?} applies the typed {name} only");
        assert_eq!(steps_after, steps + 1, "{finish:?} in {name} adds one state");
        assert_eq!(last_state(&h).as_deref(), Some(state));
    }
}
