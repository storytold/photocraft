//! The Paragraph panel's five number fields show their name when the pointer rests on their icon or on their value
//! (#31467), and no tooltip covers a field while a value is typed into it.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::super::vertical_align_buttons_tests::new_app;
use crate::PhotocraftApp;
use crate::app::framework::BuildApp;
use crate::state::Tool;

const FIELDS: [&str; 5] = ["Indent left margin", "Indent right margin", "Indent first line", "Add space before paragraph", "Add space after paragraph"];

fn panel() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = new_app(Tool::Move);
    app.run("type.create", json!({"text": "One\nTwo\nThree", "x": 300, "y": 80})).unwrap();
    let mut h = Harness::builder().with_size(egui::vec2(440.0, 900.0)).build_app(|ui, app| super::super::character_panel(app, ui, true), app);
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

#[test]
fn no_tooltip_shows_while_a_value_is_typed() {
    let mut h = panel();
    let field = h.get_by_label(FIELDS[3]);
    field.click();
    h.run_steps(3);
    h.get_by_label(FIELDS[3]).type_text("5");
    h.run_steps(45);
    let tips: Vec<String> = h.query_all_by_role(Role::Tooltip).filter_map(|node| node.accesskit_node().label()).collect();
    assert!(!tips.iter().any(|tip| tip == FIELDS[3]), "no tooltip covers the field while typing: {tips:?}");
}
