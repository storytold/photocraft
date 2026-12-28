//! Only a group deletion from the Brushes panel waits for an answer (#25338).

use super::*;
use crate::input::shortcut_dispatch::tests::{app_harness, tap};
use egui::{Key, Modifiers, accesskit::Role};
use egui_kittest::kittest::{NodeT, Queryable};

const DELETE: &str = "brush.presets.deleteGroup";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let preset = |name: &str, group: &str| BrushPreset {
        name: name.into(),
        group: group.into(),
        folder: Vec::new(),
        builtin: false,
        brush: Default::default(),
        captures: Default::default(),
    };
    *app.session.tools.presets = Arc::new(vec![preset("Ink", "Kit"), preset("Chalk", "Kit"), preset("Pencil", "Dry Media")]);
    app
}

fn ask() -> egui_kittest::Harness<'static, Box<PhotocraftApp>> {
    let mut app = app();
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.run("window.panel.brushes", json!({})).unwrap();
    let mut h = app_harness(app);
    h.get_by_label("Kit, 2 presets").click_secondary();
    h.run_steps(4);
    h.get_by_role_and_label(Role::MenuItem, "Delete Group").click();
    h.run_steps(4);
    assert_eq!(names(h.state()), ["Ink", "Chalk", "Pencil"], "nothing is deleted before confirmation");
    let dialog = h.get_by_role_and_label(Role::Dialog, "Delete Group");
    assert!(dialog.get_by_role_and_label(Role::Button, "OK").is_focused());
    let question = dialog.get_by_label_contains("“Kit”").accesskit_node().label().unwrap();
    assert_eq!(question, "Delete the group “Kit” and its brushes?");
    // The live region joins announcements with ". " and may mark a repeat with a trailing zero-width space.
    assert!(h.query_all_by_role(Role::Status).filter_map(|n| n.accesskit_node().label()).any(|label| {
        let text = label.strip_suffix('\u{200b}').unwrap_or(&label);
        text.split(". ").any(|message| message == question)
    }));
    h
}

fn names(app: &PhotocraftApp) -> Vec<&str> {
    app.session.tools.presets.iter().map(|p| p.name.as_str()).collect()
}

#[test]
fn cancel_or_escape_keeps_the_group_and_enter_or_ok_deletes_only_that_group() {
    for (key, button, confirm) in [(Key::Escape, "Cancel", false), (Key::Enter, "OK", true)] {
        for keyboard in [true, false] {
            let mut h = ask();
            if keyboard {
                tap(&mut h, key, Modifiers::NONE);
            } else {
                h.get_by_role_and_label(Role::Button, button).click();
                h.run_steps(4);
            }
            assert!(h.state().framework.dialogs.is_empty());
            let expected: &[&str] = if confirm { &["Pencil"] } else { &["Ink", "Chalk", "Pencil"] };
            assert_eq!(names(h.state()), expected);
            assert_eq!(h.state().session.journal.iter().filter(|(id, _)| id == DELETE).count(), usize::from(confirm));
        }
    }
}

#[test]
fn confirming_after_a_preset_change_does_not_delete_the_changed_group() {
    let mut h = ask();
    h.state_mut().session.execute("brush.presets.rename", json!({"name": "Chalk", "newName": "Pastel"})).unwrap();
    tap(&mut h, Key::Enter, Modifiers::NONE);
    assert_eq!(names(h.state()), ["Ink", "Pastel", "Pencil"]);
    assert!(h.state().ui.status_error);
}

#[test]
fn engine_execute_still_deletes_the_group_immediately() {
    let mut app = app();
    let ctx = app.ctx().clone();
    let (request, _reply) = crate::control::ControlRequest::new("engine.execute", json!({"command": DELETE, "params": {"group": "Kit"}}));
    let crate::control::Reply::Done(reply) = crate::control::handle(&mut app, &ctx, &request) else { panic!("expected an immediate reply") };
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(app.framework.dialogs.is_empty());
    assert_eq!(names(&app), ["Pencil"]);
}
