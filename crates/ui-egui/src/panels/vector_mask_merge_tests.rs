//! #31391: Density and Feather changes in a row on one vector mask in Properties › Masks are one
//! history step, like the reference application, arrow keys and track clicks included. Another field,
//! another layer, a save, selecting another layer, or any other edit in between starts a new step. The pixel mask and a shape layer's path keep one step per gesture.

use super::*;
use egui::{pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerContent;
use serde_json::json;

type H = Harness<'static, Box<PhotocraftApp>>;

#[derive(Clone, Copy, Debug)]
enum Kind {
    Pixel,
    Vector,
    Shape,
}

fn session_for(kind: Kind) -> photocraft_engine::Session {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    match kind {
        Kind::Pixel => {
            session.execute("layer.new.layer", json!({})).unwrap();
            session.execute("layer.layerMask.revealAll", json!({})).unwrap();
        }
        Kind::Vector => {
            session.execute("layer.new.layer", json!({})).unwrap();
            session.execute("layer.vectorMask.revealAll", json!({})).unwrap();
        }
        Kind::Shape => {
            session.execute("shape.create", json!({"kind": "rect", "rect": [16, 16, 32, 32]})).unwrap();
        }
    }
    session
}

fn frames(h: &mut H, n: usize) {
    for _ in 0..n {
        let ctx = h.ctx.clone();
        h.state_mut().framework_before_input(&ctx);
        h.step();
        h.state_mut().framework_before_input(&ctx);
        crate::shortcuts::handle(h.state_mut(), &ctx);
    }
}

fn harness_of(session: photocraft_engine::Session, kind: Kind) -> H {
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    app.ui.mask_target = matches!(kind, Kind::Pixel);
    app.ui.vector_mask_target = matches!(kind, Kind::Vector);
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(800.0, 1600.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| super::super::properties::panel(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    frames(&mut h, 4);
    h
}

fn harness(kind: Kind) -> H {
    harness_of(session_for(kind), kind)
}

fn history(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

/// The Density and Feather of the active layer's mask, vector mask or shape.
fn values(h: &H, kind: Kind) -> (f32, f32) {
    let s = h.state().session.active().unwrap();
    let layer = s.doc.layer(s.active_layer.unwrap()).unwrap();
    match kind {
        Kind::Pixel => layer.mask.as_ref().map(|m| (m.density, m.feather)).unwrap(),
        Kind::Vector => layer.vector_mask.as_ref().map(|m| (m.density, m.feather)).unwrap(),
        Kind::Shape => match &layer.content {
            LayerContent::Shape(sh) => (sh.density, sh.feather),
            _ => panic!("not a shape"),
        },
    }
}

/// Drags the slider named `label` through `fractions` of its track; with `escape` the Escape key is
/// pressed before the release.
fn drag(h: &mut H, label: &str, fractions: &[f32], escape: bool) {
    let r = h
        .query_all_by_role(egui::accesskit::Role::Slider)
        .find(|n| n.accesskit_node().label().as_deref() == Some(label))
        .unwrap_or_else(|| panic!("no {label} slider"))
        .rect();
    let pos = |f: f32| pos2(r.left() + 7.0 + (r.width() - 14.0) * f, r.center().y);
    let start = pos(fractions[0]);
    h.hover_at(start);
    frames(h, 1);
    h.event(egui::Event::PointerButton { pos: start, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    frames(h, 1);
    for &f in &fractions[1..] {
        h.hover_at(pos(f));
        frames(h, 1);
    }
    if escape {
        h.key_press(egui::Key::Escape);
        frames(h, 1);
    }
    h.event(egui::Event::PointerButton {
        pos: pos(*fractions.last().unwrap()),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    frames(h, 3);
}

fn undo(h: &mut H) {
    h.state_mut().run("edit.undo", json!({})).unwrap();
    frames(h, 2);
}

#[test]
fn density_drags_in_a_row_on_a_vector_mask_are_one_step() {
    let mut h = harness(Kind::Vector);
    let before = history(&h);
    drag(&mut h, "Density", &[1.0, 0.8, 0.6], false);
    drag(&mut h, "Density", &[0.6, 0.4], false);
    drag(&mut h, "Density", &[0.4, 0.2], false);
    assert!((values(&h, Kind::Vector).0 - 0.2).abs() < 0.02, "density {}", values(&h, Kind::Vector).0);
    assert_eq!(history(&h), before + 1, "three drags, one step");
    undo(&mut h);
    assert_eq!(values(&h, Kind::Vector).0, 1.0, "one Undo returns to the value before the first change");
    assert_eq!(history(&h), before);
}

#[test]
fn feather_drags_in_a_row_on_a_vector_mask_are_one_step() {
    let mut h = harness(Kind::Vector);
    let before = history(&h);
    drag(&mut h, "Feather", &[0.0, 0.1], false);
    drag(&mut h, "Feather", &[0.1, 0.2], false);
    assert!(values(&h, Kind::Vector).1 > 1.0, "feather {}", values(&h, Kind::Vector).1);
    assert_eq!(history(&h), before + 1);
    undo(&mut h);
    assert_eq!(values(&h, Kind::Vector).1, 0.0);
}

#[test]
fn switching_field_or_making_another_edit_starts_a_new_step() {
    let mut h = harness(Kind::Vector);
    let before = history(&h);
    drag(&mut h, "Density", &[1.0, 0.8], false);
    drag(&mut h, "Feather", &[0.0, 0.1], false);
    assert_eq!(history(&h), before + 2, "a feather change after a density change is its own step");
    drag(&mut h, "Density", &[0.8, 0.6], false);
    assert_eq!(history(&h), before + 3, "back to density is a new step");
    // Any other edit in between ends the merging.
    h.state_mut().run("layer.setProps", json!({"opacity": 0.5})).unwrap();
    frames(&mut h, 2);
    let mid = history(&h);
    drag(&mut h, "Density", &[0.6, 0.4], false);
    assert_eq!(history(&h), mid + 1, "an edit in between: a new step");
    // So does an Undo.
    undo(&mut h);
    drag(&mut h, "Density", &[0.6, 0.3], false);
    drag(&mut h, "Density", &[0.3, 0.2], false);
    assert_eq!(history(&h), mid + 1, "after the Undo the next two drags are one step again");
}

#[test]
fn a_change_on_another_layers_vector_mask_is_its_own_step() {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    let mut ids = Vec::new();
    for _ in 0..2 {
        session.execute("layer.new.layer", json!({})).unwrap();
        session.execute("layer.vectorMask.revealAll", json!({})).unwrap();
        let s = session.active().unwrap();
        ids.push(s.active_layer.unwrap().0);
    }
    let mut h = harness_of(session, Kind::Vector);
    let before = history(&h);
    drag(&mut h, "Density", &[1.0, 0.7], false);
    assert_eq!(history(&h), before + 1);
    h.state_mut().session.execute("layer.select", json!({"layer": ids[0]})).unwrap();
    let after_select = history(&h);
    frames(&mut h, 3);
    drag(&mut h, "Density", &[1.0, 0.5], false);
    assert_eq!(history(&h), after_select + 1, "the other layer's mask edit is its own step");
    let density_of = |h: &H, id: u64| {
        let s = h.state().session.active().unwrap();
        s.doc.layer(photocraft_doc::LayerId(id)).unwrap().vector_mask.as_ref().unwrap().density
    };
    assert!((density_of(&h, ids[1]) - 0.7).abs() < 0.02);
    assert!((density_of(&h, ids[0]) - 0.5).abs() < 0.02);
}

#[test]
fn escape_during_a_drag_restores_the_value_from_before_that_drag() {
    let mut h = harness(Kind::Vector);
    drag(&mut h, "Density", &[1.0, 0.8, 0.5], false);
    let steps = history(&h);
    drag(&mut h, "Density", &[0.5, 0.4, 0.2], true);
    assert!((values(&h, Kind::Vector).0 - 0.5).abs() < 0.02, "density {} after a cancelled drag", values(&h, Kind::Vector).0);
    assert_eq!(history(&h), steps, "the cancelled drag adds no step");
    undo(&mut h);
    assert_eq!(values(&h, Kind::Vector).0, 1.0);
}

/// Today's behaviour, unchanged: the pixel mask and a shape layer's path take one step per drag.
#[test]
fn pixel_mask_and_shape_path_keep_one_step_per_drag() {
    for kind in [Kind::Pixel, Kind::Shape] {
        let mut h = harness(kind);
        let before = history(&h);
        drag(&mut h, "Density", &[1.0, 0.8, 0.5], false);
        drag(&mut h, "Density", &[0.5, 0.4, 0.25], false);
        assert_eq!(history(&h), before + 2, "{kind:?}: one step per drag");
        undo(&mut h);
        assert!((values(&h, kind).0 - 0.5).abs() < 0.02, "{kind:?}");
    }
}

/// An Undo ends the merging even when the step that is left carries the same key.
#[test]
fn an_undo_between_two_density_changes_keeps_them_apart() {
    let mut h = harness(Kind::Vector);
    drag(&mut h, "Density", &[1.0, 0.8], false);
    h.state_mut().run("layer.setProps", json!({"opacity": 0.5})).unwrap();
    frames(&mut h, 2);
    undo(&mut h);
    let steps = history(&h);
    drag(&mut h, "Density", &[0.8, 0.6], false);
    assert_eq!(history(&h), steps + 1);
    undo(&mut h);
    assert!((values(&h, Kind::Vector).0 - 0.8).abs() < 0.02, "one Undo returns to 0.8, not 1.0: {}", values(&h, Kind::Vector).0);
}

/// A change after the document was saved still marks it modified.
#[test]
fn a_change_after_a_save_marks_the_document_modified() {
    let mut h = harness(Kind::Vector);
    drag(&mut h, "Density", &[1.0, 0.8], false);
    {
        let st = h.state_mut().session.active_mut().unwrap();
        st.saved_revision = st.revision;
        assert!(!st.is_dirty());
    }
    drag(&mut h, "Density", &[0.8, 0.6], false);
    assert!(h.state().session.active().unwrap().is_dirty());
}

/// The number field named `label` (Density or Feather), with or without its caption's colon.
fn field_rect(h: &H, label: &str) -> egui::Rect {
    h.query_all_by_role(egui::accesskit::Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("no {label} field"))
        .rect()
}

fn click(h: &mut H, at: egui::Pos2) {
    h.hover_at(at);
    frames(h, 1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        frames(h, 1);
    }
    frames(h, 2);
}

/// Arrow keys in the number field are one-shot changes with no gesture; in a row they still share a step.
#[test]
fn arrow_keys_in_the_density_field_in_a_row_are_one_step() {
    let mut h = harness(Kind::Vector);
    let before = history(&h);
    let at = field_rect(&h, "Density").center();
    click(&mut h, at);
    for _ in 0..3 {
        h.key_press(egui::Key::ArrowDown);
        frames(&mut h, 3);
    }
    assert!((values(&h, Kind::Vector).0 - 0.97).abs() < 0.001, "density {}", values(&h, Kind::Vector).0);
    assert_eq!(history(&h), before + 1, "three arrow presses, one step");
    undo(&mut h);
    assert_eq!(values(&h, Kind::Vector).0, 1.0, "one Undo returns to 100 %");
}

/// A click on the track after a drag is a one-shot change; it joins the drag's step.
#[test]
fn a_track_click_after_a_drag_joins_its_step() {
    let mut h = harness(Kind::Vector);
    let before = history(&h);
    drag(&mut h, "Density", &[1.0, 0.7], false);
    let r = h.query_all_by_role(egui::accesskit::Role::Slider).find(|n| n.accesskit_node().label().as_deref() == Some("Density")).unwrap().rect();
    click(&mut h, pos2(r.left() + 7.0 + (r.width() - 14.0) * 0.3, r.center().y));
    assert!((values(&h, Kind::Vector).0 - 0.7).abs() > 0.05, "the click moved the value: {}", values(&h, Kind::Vector).0);
    assert_eq!(history(&h), before + 1, "a drag and a track click, one step");
    undo(&mut h);
    assert_eq!(values(&h, Kind::Vector).0, 1.0);
}

/// A save ends the run: one Undo after a change made after the save returns to the saved value.
#[test]
fn a_save_ends_the_run() {
    let mut h = harness(Kind::Vector);
    drag(&mut h, "Density", &[1.0, 0.8], false);
    {
        let st = h.state_mut().session.active_mut().unwrap();
        st.saved_revision = st.revision;
    }
    let saved = history(&h);
    let value = values(&h, Kind::Vector).0;
    drag(&mut h, "Density", &[0.8, 0.6], false);
    assert_eq!(history(&h), saved + 1, "the change after the save is its own step");
    undo(&mut h);
    assert_eq!(values(&h, Kind::Vector).0, value, "one Undo returns to the saved value");
}

/// Selecting another layer and back ends the run, as in the other merging controls.
#[test]
fn selecting_another_layer_and_back_ends_the_run() {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    let mut ids = Vec::new();
    for _ in 0..2 {
        session.execute("layer.new.layer", json!({})).unwrap();
        session.execute("layer.vectorMask.revealAll", json!({})).unwrap();
        ids.push(session.active().unwrap().active_layer.unwrap().0);
    }
    let mut h = harness_of(session, Kind::Vector);
    drag(&mut h, "Density", &[1.0, 0.7], false);
    for id in [ids[0], ids[1]] {
        h.state_mut().session.execute("layer.select", json!({"layer": id})).unwrap();
        frames(&mut h, 3);
    }
    let back = history(&h);
    drag(&mut h, "Density", &[0.7, 0.4], false);
    assert_eq!(history(&h), back + 1, "the change after the layer switch is its own step");
    undo(&mut h);
    assert!((values(&h, Kind::Vector).0 - 0.7).abs() < 0.02, "one Undo returns to 0.7: {}", values(&h, Kind::Vector).0);
}
