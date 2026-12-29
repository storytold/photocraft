//! The Paragraph panel's five number fields show their name when the pointer rests on their icon or on their value
//! (#31467), and no tooltip covers a field while a value is typed into it.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::vertical_align_buttons_tests::new_app;
use crate::PhotocraftApp;
use crate::app::framework::BuildApp;
use crate::state::Tool;

const FIELDS: [&str; 5] = ["Indent left margin", "Indent right margin", "Indent first line", "Add space before paragraph", "Add space after paragraph"];

fn panel() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = new_app(Tool::Move);
    app.run("type.create", json!({"text": "One\nTwo\nThree", "x": 300, "y": 80})).unwrap();
    let mut h = Harness::builder().with_size(egui::vec2(440.0, 900.0)).build_app(|ui, app| super::character_panel(app, ui, true), app);
    h.run_steps(4);
    h
}

/// The tooltips shown after the pointer rests on `at`, on the harness clock.
fn tooltips_at(h: &mut Harness<'static, Box<PhotocraftApp>>, at: egui::Pos2) -> Vec<String> {
    h.hover_at(at);
    h.run_steps(45);
    h.query_all_by_role(Role::Tooltip).filter_map(|node| node.accesskit_node().label()).collect()
}

#[test]
fn every_number_field_shows_its_name_over_its_icon_and_its_value() {
    let mut h = panel();
    for name in FIELDS {
        let rect = h.get_by_label(name).rect();
        for (place, at) in [("icon", rect.left_center() + egui::vec2(8.0, 0.0)), ("value", rect.center())] {
            // Away from every field first, so the tooltip of the previous place is gone.
            let away = egui::pos2(1.0, 1.0);
            assert!(!tooltips_at(&mut h, away).iter().any(|tip| tip == name), "{name} is not shown away from the field");
            let tips = tooltips_at(&mut h, at);
            assert!(tips.iter().any(|tip| tip == name), "{name} shows over its {place}: {tips:?}");
        }
    }
}

/// Whether the name of `field` shows as a tooltip once the tooltip delay has passed on the harness clock.
fn shows(h: &mut Harness<'static, Box<PhotocraftApp>>, field: &str) -> bool {
    h.run_steps(45);
    h.query_all_by_role(Role::Tooltip).any(|node| node.accesskit_node().label().is_some_and(|tip| tip == field))
}

#[test]
fn no_tooltip_shows_while_a_value_is_typed() {
    let mut h = panel();
    h.get_by_label(FIELDS[3]).click();
    h.run_steps(3);
    h.get_by_label(FIELDS[3]).type_text("5");
    assert!(!shows(&mut h, FIELDS[3]), "with the pointer on the field");
}

#[test]
fn no_tooltip_shows_while_a_value_is_typed_after_the_pointer_left() {
    let mut h = panel();
    h.get_by_label(FIELDS[3]).click();
    h.run_steps(3);
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_steps(3);
    h.get_by_label(FIELDS[3]).type_text("5");
    assert!(!shows(&mut h, FIELDS[3]), "with the pointer away from the field");
}

#[test]
fn no_tooltip_shows_while_a_value_is_typed_after_tab() {
    let mut h = panel();
    h.get_by_label(FIELDS[0]).click();
    h.run_steps(3);
    h.hover_at(egui::pos2(1.0, 1.0));
    h.key_press(egui::Key::Tab);
    assert!(shows(&mut h, FIELDS[1]), "Tab brings the keyboard to the next field, which shows its name");
    // Typed at the focus: the shown tooltip has the field's name too, so the name finds two nodes.
    h.event(egui::Event::Text("5".to_owned()));
    assert!(!shows(&mut h, FIELDS[1]), "typing hides it");
}
