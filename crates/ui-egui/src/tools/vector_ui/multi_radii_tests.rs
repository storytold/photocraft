//! #31453: a corner radius typed in Properties with several live rectangles selected changes all of them in one History
//! step, and a rectangle selected with an ellipse shows no radius fields.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{LayerContent, LayerId, LiveShape};
use serde_json::json;

use super::shape_properties;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The shape page of Properties over a document with one live shape per entry of `shapes`; the first `selected` are selected, the
/// first one active.
fn panel(shapes: &[(&str, [f64; 4])], selected: usize) -> (H, Vec<LayerId>) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    let ids: Vec<LayerId> = (0..)
        .zip(shapes)
        .map(|(i, (kind, radii))| {
            let mut p = json!({"kind": kind, "rect": [20 + i * 180, 100, 160, 200]});
            if *kind == "rect" {
                p["radii"] = json!(radii);
            }
            LayerId(app.run("shape.create", p).unwrap()["layer"].as_u64().unwrap())
        })
        .collect();
    let picked: Vec<u64> = ids[..selected].iter().rev().map(|id| id.0).collect();
    app.run("layer.select", json!({"layer": picked[0], "mode": "replace"})).unwrap();
    for id in &picked[1..] {
        app.run("layer.select", json!({"layer": id, "mode": "add"})).unwrap();
    }
    assert_eq!(app.session.active().unwrap().active_layer, Some(ids[0]));
    app.sync_views();
    let active = ids[0];
    let mut h =
        Harness::builder().with_context(app.ctx().clone()).with_size(vec2(400.0, 1400.0)).build_ui_state(move |ui, app| shape_properties(app, ui, active), app);
    h.run_steps(4);
    (h, ids)
}

fn has_field(h: &H, label: &str) -> bool {
    h.query_all_by_role(Role::SpinButton).any(|n| n.accesskit_node().label().as_deref() == Some(label))
}

/// Types `text` into the field `label`, then Tabs out of it.
fn type_into(h: &mut H, label: &str, text: &str) {
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().as_deref() == Some(label)).expect(label).click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    for c in text.chars() {
        h.event(egui::Event::Text(c.into()));
        h.run_steps(1);
    }
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
}

fn radii(h: &H, ids: &[LayerId]) -> Vec<[f64; 4]> {
    let doc = &h.state().session.active().unwrap().doc;
    let of = |id: &LayerId| match &doc.layer(*id).unwrap().content {
        LayerContent::Shape(sh) => match &sh.live {
            Some(LiveShape::Rect { radii, .. }) => *radii,
            _ => panic!("a live rectangle"),
        },
        _ => panic!("a shape layer"),
    };
    ids.iter().map(of).collect()
}

fn steps(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

#[test]
fn a_typed_radius_changes_every_selected_rectangle_in_one_step() {
    // The third rectangle is not selected.
    let start = [("rect", [0.0; 4]), ("rect", [3.0, 6.0, 9.0, 12.0]), ("rect", [2.0; 4])];
    let (mut h, ids) = panel(&start, 2);
    let before = steps(&h);
    type_into(&mut h, "Corner radius", "30");
    assert_eq!(radii(&h, &ids), [[30.0; 4], [30.0; 4], [2.0; 4]]);
    assert_eq!(steps(&h), before + 1, "one History step");
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(radii(&h, &ids), start.map(|(_, r)| r), "one undo takes it back from both");
}

#[test]
fn one_corners_field_leaves_the_other_corners_of_each_rectangle() {
    let (mut h, ids) = panel(&[("rect", [8.0, 8.0, 8.0, 0.0]), ("rect", [1.0, 2.0, 3.0, 4.0])], 2);
    type_into(&mut h, "Bottom Left", "8");
    assert_eq!(radii(&h, &ids), [[8.0; 4], [1.0, 2.0, 3.0, 8.0]]);
}

#[test]
fn the_shown_rectangles_own_radius_typed_again_reaches_the_others() {
    let (mut h, ids) = panel(&[("rect", [5.0; 4]), ("rect", [0.0; 4])], 2);
    type_into(&mut h, "Corner radius", "5");
    assert_eq!(radii(&h, &ids), [[5.0; 4], [5.0; 4]]);
}

#[test]
fn a_corners_field_sets_one_corner_also_to_the_radius_the_others_have() {
    // "5" is also the first key of "50".
    for (label, i) in [("Top Left", 0), ("Top Right", 1), ("Bottom Right", 2), ("Bottom Left", 3)] {
        for text in ["5", "50"] {
            let (mut h, ids) = panel(&[("rect", [5.0; 4]), ("rect", [1.0, 2.0, 3.0, 4.0])], 2);
            type_into(&mut h, label, text);
            let mut want = [[5.0; 4], [1.0, 2.0, 3.0, 4.0]];
            for corners in &mut want {
                corners[i] = text.parse().unwrap();
            }
            assert_eq!(radii(&h, &ids), want, "{label}: {text}");
        }
    }
}

#[test]
fn the_corner_radius_field_sets_all_corners_also_to_the_radius_three_have() {
    let (mut h, ids) = panel(&[("rect", [8.0, 8.0, 8.0, 0.0]), ("rect", [1.0, 2.0, 3.0, 4.0])], 2);
    type_into(&mut h, "Corner radius", "8");
    assert_eq!(radii(&h, &ids), [[8.0; 4], [8.0; 4]]);
}

#[test]
fn an_arrow_step_leaves_whole_radii() {
    let (mut h, ids) = panel(&[("rect", [0.0; 4]), ("rect", [1.0, 2.0, 3.0, 4.0])], 2);
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().as_deref() == Some("Top Right")).unwrap().click();
    h.run_steps(1);
    h.key_press(egui::Key::ArrowUp);
    h.run_steps(3);
    assert_eq!(radii(&h, &ids), [[0.0, 1.0, 0.0, 0.0], [1.0, 1.0, 3.0, 4.0]]);
}

#[test]
fn a_locked_rectangle_keeps_its_radius() {
    let (mut h, ids) = panel(&[("rect", [0.0; 4]), ("rect", [0.0; 4])], 2);
    h.state_mut().run("layer.setProps", json!({"layer": ids[1].0, "locks": {"all": true}})).unwrap();
    h.run_steps(2);
    type_into(&mut h, "Corner radius", "12");
    assert_eq!(radii(&h, &ids), [[12.0; 4], [0.0; 4]]);
}

#[test]
fn a_rectangle_and_an_ellipse_show_no_radius_fields() {
    let (one, _) = panel(&[("rect", [0.0; 4]), ("ellipse", [0.0; 4])], 1);
    assert!(has_field(&one, "Corner radius"), "one rectangle keeps them");
    for shapes in [["rect", "ellipse"], ["ellipse", "rect"]] {
        let (both, _) = panel(&shapes.map(|kind| (kind, [0.0; 4])), 2);
        for label in ["Corner radius", "Top Left", "Top Right", "Bottom Left", "Bottom Right"] {
            assert!(!has_field(&both, label), "{shapes:?}: {label}");
        }
    }
}
