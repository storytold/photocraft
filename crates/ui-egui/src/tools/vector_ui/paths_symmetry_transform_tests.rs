//! #31596: Make Symmetry Path in a Paths row's menu opens the transform box, and with the Move tool says first that the tool
//! does not paint with symmetry.

use craft::draw::ui::paths::PathsEvent;
use craft::ui::dialog::DialogId;

use super::paths_panel::{MAKE_SYMMETRY_PATH, apply};
use super::*;
use crate::dialogs::alerts::alerts;
use crate::direct_select::PathRef;
use crate::symmetry_ui::{UNSUPPORTED_TOOL_PREF, in_box};

/// A document with the saved paths "Path 1" and "Path 2", and `tool` picked.
fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 200, "height": 200})).unwrap();
    for name in ["Path 1", "Path 2"] {
        app.session.execute("path.set", json!({"name": name, "path": {"subpaths": [{"knots": [[20, 20], [120, 160]]}]}})).unwrap();
    }
    app.sync_views();
    app.ui.tool = tool;
    app
}

fn make(app: &mut PhotocraftApp, row: usize) {
    apply(app, PathsEvent::menu(PathRef::Saved(row), MAKE_SYMMETRY_PATH));
}

fn answer(app: &mut PhotocraftApp, id: DialogId, skip: bool) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "skip", json!(skip)).unwrap();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

fn source(app: &PhotocraftApp) -> Option<&str> {
    app.session.active()?.symmetry.as_ref()?.path_source()
}

/// The history's length and its last state.
fn last_state(app: &PhotocraftApp) -> (usize, Option<String>) {
    let history = &app.session.active().unwrap().history;
    (history.past_len(), history.undo_label().map(str::to_owned))
}

#[test]
fn the_move_tool_shows_the_message_and_then_the_box() {
    let mut app = app(Tool::Move);
    make(&mut app, 0);
    let open = alerts(&app);
    assert_eq!(open.len(), 1, "one message");
    assert!(!in_box(&app), "no box behind the message");
    answer(&mut app, open[0], false);
    assert!(in_box(&app) && alerts(&app).is_empty());

    app.ui.transform = None;
    make(&mut app, 1);
    assert_eq!(alerts(&app).len(), 1, "an unticked box shows it again");
}

#[test]
fn a_painting_tool_opens_the_box_without_a_message() {
    for tool in [Tool::Brush, Tool::Pencil, Tool::Eraser] {
        let mut app = app(tool);
        make(&mut app, 0);
        assert!(alerts(&app).is_empty() && in_box(&app), "{tool:?}");
    }
}

/// Which tools besides the Move tool show the message was not measured, so they keep what they did.
#[test]
fn other_tools_only_make_the_symmetry() {
    let mut app = app(Tool::MixerBrush);
    make(&mut app, 0);
    assert!(alerts(&app).is_empty() && !in_box(&app));
    assert_eq!(source(&app), Some("Path 1"));
}

#[test]
fn a_ticked_box_keeps_the_message_away_until_the_reset() {
    let mut app = app(Tool::Move);
    make(&mut app, 0);
    let id = alerts(&app)[0];
    answer(&mut app, id, true);
    assert!(in_box(&app));
    crate::transform_tool::cancel(&mut app);

    make(&mut app, 1);
    assert!(alerts(&app).is_empty() && in_box(&app), "the box opens directly");
    crate::transform_tool::cancel(&mut app);
    assert!(!crate::dialogs::alerts::dismissed(&app, UNSUPPORTED_TOOL_PREF), "the Mixer Brush keeps its own message");

    app.run(photocraft_engine::prefs::RESET_WARNING_DIALOGS, json!({})).unwrap();
    make(&mut app, 0);
    assert_eq!(alerts(&app).len(), 1, "back after the reset");
}

#[test]
fn enter_and_escape_leave_an_unmoved_path_as_the_symmetry_in_one_state() {
    let ends: [fn(&mut PhotocraftApp); 2] = [crate::transform_tool::commit, crate::transform_tool::cancel];
    for end in ends {
        let mut app = app(Tool::Brush);
        let before = last_state(&app).0;
        let path = |app: &PhotocraftApp| photocraft_engine::symmetry_cmds::box_path(&app.session).and_then(|path| path.control_bounds());
        make(&mut app, 0);
        let placed = path(&app);
        assert!(placed.is_some());
        end(&mut app);
        assert!(!in_box(&app));
        assert_eq!((source(&app), path(&app)), (Some("Path 1"), placed));
        assert_eq!(last_state(&app), (before + 1, Some("Symmetry Path".to_owned())));
    }
}

/// The row clicked in the Paths panel has the key focus. One Enter or Escape ends the box all the same, and Delete with
/// the Pen reaches the clicked path (#5702).
#[test]
fn one_key_ends_the_box_and_delete_removes_the_path_while_the_list_has_the_focus() {
    use crate::shortcut_dispatch::tests::{app_harness, tap};
    use egui_kittest::kittest::Queryable;
    let click = |h: &mut egui_kittest::Harness<'static, Box<PhotocraftApp>>, name: &str| {
        let row = h.query_all_by_label(name).map(|node| node.rect()).find(|rect| rect.is_positive()).expect("the row").center();
        for pressed in [true, false] {
            h.event(egui::Event::PointerMoved(row));
            h.event(egui::Event::PointerButton { pos: row, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
            h.run_steps(2);
        }
        assert!(h.ctx.memory(|memory| memory.focused()).is_some(), "the list has the focus");
    };
    let mut h = app_harness(app(Tool::Brush));
    h.state_mut().run("path.set", json!({"name": "work", "path": {"subpaths": [{"knots": [[20, 20], [120, 160]]}]}})).unwrap();
    crate::panels::panel_docking::show_panel(h.state_mut(), "paths", Some(true)).unwrap();
    h.run_steps(5);
    for (index, name, key) in [(0, "Path 1", egui::Key::Enter), (1, "Path 2", egui::Key::Escape)] {
        click(&mut h, name);
        make(h.state_mut(), index);
        h.run_steps(3);
        assert!(in_box(h.state()) && h.ctx.memory(|memory| memory.focused()).is_some(), "the list has the focus");
        tap(&mut h, key, egui::Modifiers::NONE);
        h.run_steps(3);
        assert!(h.state().ui.transform.is_none(), "{key:?}");
        assert_eq!(source(h.state()), Some(name));
    }
    h.state_mut().ui.tool = Tool::Pen;
    click(&mut h, "Work Path");
    assert_eq!(h.state().ui.selected_path.as_deref(), Some("work"));
    tap(&mut h, egui::Key::Delete, egui::Modifiers::NONE);
    h.run_steps(3);
    assert!(h.state().session.active().unwrap().doc.work_path.is_none(), "{}", h.state().ui.status);
}

/// Escape answers OK: it keeps a ticked box and opens the transform box.
#[test]
fn escape_answers_the_message_like_ok() {
    let mut app = app(Tool::Move);
    let ctx = app.ctx().clone();
    make(&mut app, 0);
    let id = alerts(&app)[0];
    app.framework.dialogs.set_json_field(&ctx, id, "skip", json!(true)).unwrap();
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    assert!(in_box(&app));
    assert!(crate::dialogs::alerts::dismissed(&app, crate::symmetry_ui::UNSUPPORTED_PATH_PREF));
}

/// The other messages with "Don't show again" keep their Escape, which drops a ticked box.
#[test]
fn escape_on_another_message_keeps_no_tick() {
    const OTHER: &str = "test.anotherMessage";
    let mut app = app(Tool::Move);
    let ctx = app.ctx().clone();
    let id = crate::dialogs::alerts::alert_once(&mut app, "No pixels are selected.", OTHER).unwrap();
    app.framework.dialogs.set_json_field(&ctx, id, "skip", json!(true)).unwrap();
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    assert!(!crate::dialogs::alerts::dismissed(&app, OTHER));
}

/// A layer in the transform box leaves no room for the path's, so the message that announces it stays away.
#[test]
fn no_message_where_no_box_can_open() {
    let mut app = app(Tool::Move);
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#cc6644"})).unwrap();
    let ctx = app.ctx().clone();
    crate::transform_tool::begin(&mut app, &ctx).unwrap();
    make(&mut app, 0);
    assert!(alerts(&app).is_empty() && !in_box(&app) && app.ui.transform.is_some());
    assert_eq!(source(&app), Some("Path 1"));
}

/// The path of the box still open is replaced: its box closes and one over the new path opens.
#[test]
fn another_path_takes_over_the_open_box() {
    let mut app = app(Tool::Brush);
    make(&mut app, 0);
    let first = app.ui.transform.as_ref().unwrap().id;
    make(&mut app, 1);
    assert_eq!(source(&app), Some("Path 2"));
    assert!(in_box(&app) && app.ui.transform.as_ref().unwrap().id != first);
}

/// A path that cannot become the symmetry leaves the open box as it is.
#[test]
fn a_refused_path_keeps_the_open_box() {
    let mut app = app(Tool::Brush);
    make(&mut app, 0);
    let first = app.ui.transform.as_ref().unwrap().id;
    crate::symmetry_ui::make_from_panel(&mut app, "No such path");
    assert_eq!(app.ui.transform.as_ref().map(|open| open.id), Some(first));
    assert_eq!(source(&app), Some("Path 1"));
}
