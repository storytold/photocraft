use egui::{Key, accesskit::Role};
use egui_kittest::{Harness, kittest::Queryable};

use super::{
    pen_dialogs,
    tests::{app, choose_open, dialog_open, work_path},
};
use crate::{PhotocraftApp, app::framework::BuildApp, state::Tool};

fn dialog(subpath: bool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = app();
    work_path(&mut app);
    app.ui.tool = Tool::Pen;
    if subpath {
        pen_dialogs::open_subpaths(&mut app, "path.stroke", "work", &[0], false);
    } else {
        choose_open(&mut app, "path.stroke");
    }
    let mut h = Harness::builder().with_size(egui::vec2(900.0, 700.0)).build_app(|ui, app| crate::dialogs::run(app, ui), app);
    h.run_steps(4);
    h
}

#[test]
fn stroke_tabs_from_tool_through_pressure_to_ok_and_escape_cancels() {
    for subpath in [false, true] {
        let mut h = dialog(subpath);
        assert!(h.get_by_role(Role::ComboBox).is_focused());
        for label in ["Simulate Pressure", "OK"] {
            h.key_press(Key::Tab);
            h.run_steps(3);
            assert!(h.get_by_label(label).is_focused(), "{label}, cancel focused = {}", h.get_by_label("Cancel").is_focused());
        }
        h.key_press(Key::Escape);
        h.run_steps(3);
        assert!(!dialog_open(h.state()));
        assert!(!h.state().session.journal.iter().any(|(id, _)| id == "path.stroke"));
    }
}

#[test]
fn enter_confirms_a_closed_tool_list_but_only_commits_an_open_choice() {
    for expanded in [false, true] {
        let mut h = dialog(false);
        if expanded {
            h.get_by_role(Role::ComboBox).click();
            h.run_steps(3);
            assert!(h.query_by_role(Role::ListBox).is_some());
        }
        h.key_press(Key::Enter);
        h.run_steps(3);
        assert!(h.query_by_role(Role::ListBox).is_none());
        assert_eq!(dialog_open(h.state()), expanded);
        assert_eq!(h.state().session.journal.iter().any(|(id, _)| id == "path.stroke"), !expanded);
    }
}
