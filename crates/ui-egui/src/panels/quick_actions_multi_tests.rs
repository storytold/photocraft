//! #30102: while several pixel layers are selected, Properties shows Remove Background and Select Subject greyed out, as
//! they act on one layer. One pixel layer keeps them enabled, or hidden where they were hidden before.
//!
//! The tests drive the whole window, so the panel's replay between frames is part of what they check.

use egui::accesskit::Role;
use egui::{Key, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use serde_json::{Value, json};

use crate::{PhotocraftApp, Services};

type H = Harness<'static, Box<PhotocraftApp>>;

const ACTIONS: [&str; 2] = ["Remove Background", "Select Subject"];

/// A white 200 x 150 document with two pixel layers, A at the left and B at the right.
fn harness() -> (H, [u64; 2]) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 200, "height": 150, "background": "white"})).unwrap();
    let ids = [("A", 20), ("B", 120)].map(|(name, x)| {
        let id = app.run("layer.new.layer", json!({"name": name})).unwrap()["layer"].as_u64().unwrap();
        app.run("select.rect", json!({"x": x, "y": 40, "width": 50, "height": 60})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": "#2050c0"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        id
    });
    app.sync_views();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1400.0, 1000.0)).with_step_dt(1.0 / 60.0).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        app
    });
    h.run_steps(5);
    (h, ids)
}

/// Selects `ids`; the last one is active.
fn select(h: &mut H, ids: &[u64]) {
    for (i, id) in ids.iter().enumerate() {
        h.state_mut().run("layer.select", json!({"layer": id, "mode": if i == 0 { "replace" } else { "add" }})).unwrap();
    }
    h.run_steps(4);
    assert_eq!(h.state().session.active().unwrap().selected_layers().len(), ids.len());
}

fn run(h: &mut H, id: &str, params: Value) {
    h.state_mut().run(id, params).unwrap();
    h.run_steps(4);
}

fn buttons<'h>(h: &'h H, label: &str) -> Vec<Node<'h>> {
    // The contextual task bar has buttons of the same names on the canvas, left of the panels.
    h.query_all_by_role(Role::Button).filter(|n| n.accesskit_node().label().as_deref() == Some(label) && n.rect().min.x > 1000.0).collect()
}

/// Whether Properties shows the `label` button enabled; `None` while it does not show it.
fn enabled(h: &H, label: &str) -> Option<bool> {
    let found = buttons(h, label);
    assert!(found.len() < 2, "{label} stands once in Properties");
    found.first().map(|n| !n.accesskit_node().is_disabled())
}

fn states(h: &H) -> [Option<bool>; 2] {
    ACTIONS.map(|label| enabled(h, label))
}

/// What a click on the buttons could change.
fn document(h: &H) -> (usize, bool, Vec<bool>) {
    let st = h.state().session.active().unwrap();
    (st.history.past_len(), st.doc.selection.is_some(), st.doc.layers.iter().map(|l| l.mask.is_some()).collect())
}

#[test]
fn several_pixel_layers_grey_both_buttons_and_one_layer_enables_them_again() {
    let (mut h, [a, b]) = harness();
    for (ids, state) in [(&[b][..], true), (&[a, b], false), (&[b, a], false), (&[a], true), (&[a, b], false), (&[b], true)] {
        select(&mut h, ids);
        assert_eq!(states(&h), [Some(state); 2], "{ids:?} selected");
    }
}

#[test]
fn a_click_or_a_key_on_a_greyed_button_does_nothing() {
    let (mut h, [a, b]) = harness();
    select(&mut h, &[a, b]);
    let before = document(&h);
    for label in ACTIONS {
        buttons(&h, label)[0].click();
        h.run_steps(4);
        for key in [Key::Enter, Key::Space] {
            h.key_press(key);
            h.run_steps(4);
        }
        assert_eq!(document(&h), before, "{label}");
        assert!(h.state().session.active_job().is_none(), "{label} started nothing");
    }
}

#[test]
fn lock_all_hides_remove_background_for_one_layer_only() {
    let (mut h, [a, b]) = harness();
    select(&mut h, &[b]);
    run(&mut h, "layer.lockLayers", json!({"all": true}));
    assert_eq!(states(&h), [None, Some(true)], "one locked layer");
    select(&mut h, &[a, b]);
    assert_eq!(states(&h), [Some(false); 2], "the locked layer and another one");
}

/// Not measured, so as before: the Background among the selected layers.
#[test]
fn the_background_among_the_selected_layers_changes_nothing() {
    let (mut h, [a, _]) = harness();
    let background = h.state().session.active().unwrap().doc.layers[0].id.0;
    select(&mut h, &[background, a]);
    assert_eq!(states(&h), [Some(true); 2]);
}

/// The commands behind the buttons, their menu entries and automation keep their own rules.
#[test]
fn the_commands_stay_enabled_with_several_layers() {
    let (mut h, [a, b]) = harness();
    select(&mut h, &[a, b]);
    for id in ["layer.removeBackground", "select.subject"] {
        assert!(crate::menus::is_enabled(h.state(), id), "{id}");
    }
}
