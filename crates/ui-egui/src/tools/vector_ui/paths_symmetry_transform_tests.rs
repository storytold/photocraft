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
