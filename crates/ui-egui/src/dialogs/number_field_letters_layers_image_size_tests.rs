//! #19862: a letter typed into the Layers panel's Opacity or Fill field, or into Image Size's Width, Height or
//! Resolution, never reaches the field, as in the reference application: the text stays as it was and nothing marks
//! it invalid. Digits still type, and Image Size still takes the unit text it reads. Edit › Fill's and Edit › Stroke's
//! Opacity are covered in `number_field_letter_filter_tests.rs` (#22627).

use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::layers_panel_nodes::{H, opacity_fill_harness};

/// The number field labelled `name` (a trailing colon aside).
fn field<'a>(h: &'a H, name: &str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == name))
        .unwrap_or_else(|| panic!("the {name} field"))
}

/// The text the field labelled `name` shows.
fn text(h: &H, name: &str) -> String {
    field(h, name).accesskit_node().value().unwrap_or_default().to_string()
}

/// Types `typed` one character at a time where the caret or selection is.
fn type_text(h: &mut H, typed: &str) {
    for c in typed.chars() {
        h.event(egui::Event::Text(c.to_string()));
        h.run_steps(1);
    }
    h.run_steps(2);
}

/// The active layer's opacity (`fill` false) or fill.
fn layer_value(h: &H, fill: bool) -> f32 {
    let st = h.state().session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    if fill { layer.fill_opacity } else { layer.opacity }
}

#[test]
fn layers_panel_opacity_and_fill_drop_a_typed_letter() {
    for (name, fill) in [("Opacity", false), ("Fill", true)] {
        let mut h = opacity_fill_harness();
        let before = text(&h, name);
        assert!(before.contains("70"), "{name} opens at 70: {before:?}");
        let at = field(&h, name).rect().center();
        crate::layers_panel_nodes::click(&mut h, at, Modifiers::NONE);
        h.key_press(Key::End);
        h.run_steps(1);
        // At the caret: main showed `70q %` with a red frame.
        type_text(&mut h, "q");
        assert_eq!(text(&h, name), before, "{name}: q never reaches the field");
        // Over the selected value: main showed `q %`.
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.run_steps(1);
        type_text(&mut h, "q");
        assert!(!text(&h, name).contains('q'), "{name}: no q over the selection: {:?}", text(&h, name));
        // Digits around a letter still type.
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.run_steps(1);
        type_text(&mut h, "4q2");
        h.key_press(Key::Enter);
        h.run_steps(4);
        assert!((layer_value(&h, fill) - 0.42).abs() < 1e-4, "{name}: 4q2 commits 42 %: {}", layer_value(&h, fill));
    }
}

/// A document of 600 x 400 px at 100 ppi with Image Size open, hosted with its alerts.
fn image_size() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 600, "height": 400, "resolution": 100})).unwrap();
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    super::open(&mut app, super::IMAGE_COMMAND).expect("Image Size opens");
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(1200.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    h.run_steps(4);
    h
}

/// Clicks into the field labelled `name`, selects its text and types `typed`, staying in the field.
fn type_over(h: &mut H, name: &str, typed: &str) {
    let at = field(h, name).rect().center();
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    type_text(h, typed);
}

fn ok(h: &mut H) {
    h.key_press(Key::Tab);
    h.run_steps(4);
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(6);
}

fn doc_width(h: &H) -> u32 {
    h.state().session.active().unwrap().doc.size.width
}

#[test]
fn image_size_fields_drop_a_typed_letter() {
    for name in ["Width", "Height", "Resolution"] {
        let mut h = image_size();
        let before = text(&h, name);
        type_over(&mut h, name, "q");
        assert!(!text(&h, name).contains('q'), "{name}: no q in {:?} (was {before:?})", text(&h, name));
    }

    let mut h = image_size();
    type_over(&mut h, "Width", "3q00");
    assert_eq!(text(&h, "Width"), "300", "the digits around the letter stay");
    ok(&mut h);
    assert_eq!(doc_width(&h), 300, "3q00 in Width reads 300");
}

#[test]
fn image_size_still_takes_the_unit_text_it_reads() {
    let mut h = image_size();
    type_over(&mut h, "Width", "300 px");
    assert!(text(&h, "Width").contains("px"), "the unit text stays: {:?}", text(&h, "Width"));
    ok(&mut h);
    assert_eq!(doc_width(&h), 300, "300 px in Width reads 300");
}
