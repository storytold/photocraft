use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_color::BlendMode;
use photocraft_doc::LayerId;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::layers_panel_nodes::{click, layer_id};

type Panel = Harness<'static, Box<PhotocraftApp>>;

fn panel(filter: Value) -> (Panel, LayerId, LayerId) {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    session.execute("layer.new.layer", json!({"name": "Drawing"})).unwrap();
    session.execute("layer.new.layer", json!({"name": "Guide"})).unwrap();
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    let drawing = layer_id(&app, "Drawing");
    let guide = layer_id(&app, "Guide");
    let filter = super::patched(&app.ui.layer_filter, &filter).unwrap();
    super::apply(&mut app, filter).unwrap();
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(420.0, 480.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| super::super::layers::layers(app, ui), app);
    h.run_steps(4);
    (h, drawing, guide)
}

fn select(h: &mut Panel, id: LayerId, mode: &str) {
    h.state_mut().run("layer.select", json!({"layer": id.0, "mode": mode})).unwrap();
    h.run_steps(2);
}

fn field<'a>(h: &'a Panel, label: &str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("the {label} spin button"))
}

fn type_percent(h: &mut Panel, label: &str, text: &str) {
    let at = field(h, label).rect().center();
    click(h, at, Modifiers::NONE);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(Key::Enter);
    h.run_steps(4);
}

#[test]
fn typing_opacity_edits_a_hidden_target_then_disables_the_property_row() {
    let (mut h, drawing, _) = panel(json!({"by": "name", "name": "Guide"}));
    select(&mut h, drawing, "replace");
    assert!(!field(&h, "Opacity").accesskit_node().is_disabled());
    let steps = h.state().session.active().unwrap().history.past_len();

    type_percent(&mut h, "Opacity", "40");

    let st = h.state().session.active().unwrap();
    assert!((st.doc.layer(drawing).unwrap().opacity - 0.4).abs() < 1e-6);
    assert_eq!(st.history.past_len(), steps + 1);
    assert!(st.selected_layers().is_empty(), "the edited layer is outside the filter");
    assert!(st.active_layer.is_none());
    assert!(field(&h, "Opacity").accesskit_node().is_disabled());
}

#[test]
fn a_scrub_back_to_the_shown_value_still_commits_a_change_to_other_targets() {
    check_mixed_opacity_scrub(false);
}

#[test]
fn an_opacity_scrub_after_undo_uses_its_start_even_when_redo_is_kept() {
    check_mixed_opacity_scrub(true);
}

fn check_mixed_opacity_scrub(non_linear: bool) {
    let (mut h, drawing, guide) = panel(json!({"by": "name", "name": "Guide"}));
    h.state_mut().run("layer.setProps", json!({"layer": drawing.0, "opacity": 0.5})).unwrap();
    if non_linear {
        h.state_mut().run("history.options", json!({"allowNonLinearHistory": true})).unwrap();
        h.state_mut().run("layer.setProps", json!({"layer": drawing.0, "opacity": 1.0})).unwrap();
        h.state_mut().run("edit.undo", json!({})).unwrap();
        let st = h.state().session.active().unwrap();
        assert_eq!(st.doc.layer(drawing).unwrap().opacity, 0.5);
        assert!(st.history.can_redo(), "redo holds the same values the scrub will commit");
    }
    select(&mut h, guide, "replace");
    select(&mut h, drawing, "add");
    let steps = h.state().session.active().unwrap().history.row_ids().count();
    let start = h
        .query_all_by_role(Role::Label)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Opacity"))
        .expect("the Opacity caption")
        .rect()
        .center();
    h.hover_at(start);
    h.run_steps(1);
    h.event(Event::PointerButton { pos: start, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for step in 1..=4 {
        h.hover_at(start - vec2(9.0 * step as f32, 0.0));
        h.run_steps(1);
    }
    let st = h.state().session.active().unwrap();
    assert!(st.doc.layer(guide).unwrap().opacity < 1.0, "the scrub changes opacity before release");
    assert!(st.selected_layers().contains(&drawing), "the hidden target stays selected while scrubbing");

    let end = start + vec2(24.0, 0.0);
    h.hover_at(end);
    h.run_steps(2);
    let st = h.state().session.active().unwrap();
    assert_eq!(st.doc.layer(guide).unwrap().opacity, 1.0, "the topmost layer, whose value the field shows, is back at its starting value");
    assert!(st.selected_layers().contains(&drawing));

    h.event(Event::PointerButton { pos: end, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(4);

    let st = h.state().session.active().unwrap();
    assert_eq!(st.doc.layer(drawing).unwrap().opacity, 1.0, "the other layer's opacity changed");
    assert_eq!(st.history.row_ids().count(), steps + 1);
    assert_eq!(st.selected_layers(), &[guide], "the committed edit drops the hidden target");
}

#[test]
fn typing_fill_changes_both_targets_and_keeps_only_the_listed_one_selected() {
    let (mut h, drawing, guide) = panel(json!({"by": "name", "name": "Guide"}));
    select(&mut h, guide, "replace");
    select(&mut h, drawing, "add");
    let steps = h.state().session.active().unwrap().history.past_len();

    type_percent(&mut h, "Fill", "65");

    let st = h.state().session.active().unwrap();
    for id in [drawing, guide] {
        assert!((st.doc.layer(id).unwrap().fill_opacity - 0.65).abs() < 1e-6);
    }
    assert_eq!(st.history.past_len(), steps + 1);
    assert_eq!(st.selected_layers(), &[guide]);
    assert_eq!(st.active_layer, Some(guide));
    assert!(!field(&h, "Fill").accesskit_node().is_disabled());
}

#[test]
fn a_blend_preview_preserves_selection_until_the_pick_is_applied() {
    let (mut h, drawing, _) = panel(json!({"by": "mode", "mode": "Normal"}));
    select(&mut h, drawing, "replace");
    let steps = h.state().session.active().unwrap().history.past_len();
    let blend = h.get_by_role_and_label(Role::ComboBox, "Blend Mode").rect().center();
    click(&mut h, blend, Modifiers::NONE);
    let multiply = h.get_by_label("Multiply").rect().center();
    h.hover_at(multiply);
    h.run_steps(2);
    let st = h.state().session.active().unwrap();
    assert_eq!(st.selected_layers(), &[drawing]);
    assert_eq!(st.history.past_len(), steps);

    click(&mut h, multiply, Modifiers::NONE);

    let st = h.state().session.active().unwrap();
    assert_eq!(st.doc.layer(drawing).unwrap().blend, BlendMode::Multiply);
    assert_eq!(st.history.past_len(), steps + 1);
    assert!(st.selected_layers().is_empty(), "the new blend mode no longer matches the filter");
}

#[test]
fn a_property_edit_preserves_selection_with_no_filter() {
    let (mut h, drawing, _) = panel(json!({}));
    select(&mut h, drawing, "replace");
    type_percent(&mut h, "Opacity", "40");

    let st = h.state().session.active().unwrap();
    assert!((st.doc.layer(drawing).unwrap().opacity - 0.4).abs() < 1e-6);
    assert_eq!(st.selected_layers(), &[drawing]);
}

#[test]
fn entering_the_same_opacity_keeps_a_hidden_target_selected() {
    let (mut h, drawing, _) = panel(json!({"by": "name", "name": "Guide"}));
    select(&mut h, drawing, "replace");
    let steps = h.state().session.active().unwrap().history.past_len();
    type_percent(&mut h, "Opacity", "100");

    let st = h.state().session.active().unwrap();
    assert_eq!(st.selected_layers(), &[drawing]);
    assert_eq!(st.history.past_len(), steps);
}
