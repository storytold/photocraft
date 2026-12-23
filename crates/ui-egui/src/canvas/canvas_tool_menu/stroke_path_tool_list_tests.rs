use egui::accesskit::Role;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};

use super::tests::{app, choose_open, work_path};
use crate::{app::framework::BuildApp, state::Tool};

#[test]
fn brush_starts_selected_and_the_first_tool_strokes_with_the_pencil() {
    let mut app = app();
    work_path(&mut app);
    app.ui.tool = Tool::Pen;
    choose_open(&mut app, "path.stroke");
    let mut h = Harness::builder().with_size(egui::vec2(1000.0, 1600.0)).build_app(|ui, app| crate::dialogs::run(app, ui), app);
    h.run_steps(4);
    let tool = h.get_by_role(Role::ComboBox);
    assert_eq!(tool.value().as_deref(), Some("Brush"));
    tool.click();
    h.run_steps(4);
    let rows: Vec<_> = h.query_all_by_role(Role::ListBoxOption).filter_map(|n| n.accesskit_node().label()).collect();
    assert_eq!(rows.first().map(String::as_str), Some("Pencil"), "{rows:?}");
    for (a, b) in [("Pattern Stamp", "Mixer Brush Tool"), ("Mixer Brush Tool", "Healing Brush"), ("Smudge", "Blur"), ("Sponge", "Color Replacement Tool")] {
        assert!(rows.windows(2).any(|pair| pair == [a, b]), "{a} before {b} in {rows:?}");
    }
    h.get_by_role_and_label(Role::ListBoxOption, "Pencil").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(3);
    let (command, args) = h.state().session.journal.last().unwrap();
    assert_eq!(command, "path.stroke");
    assert_eq!(args["tool"], "pencil");
}
