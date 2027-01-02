//! Loading a selection in the Paths panel leaves the selection, but no path outline (#31559).

use super::paths_panel::apply;
use super::*;
use crate::direct_select::PathRef;
use craft::behavior::geometry::SelectionOperation;
use craft::draw::ui::paths::{PathsEvent, PathsFooterButton};
use craft::keymap::Mods;

/// A saved path called "layer" and a Work Path, both spanning x 24..56. The old selection spans x 8..40.
fn app(key: PathRef) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width":64, "height":64})).unwrap();
    let path = json!({"subpaths":[{"knots":[[24,0],[56,0],[56,64],[24,64]]}]});
    app.session.execute("path.set", json!({"name":"layer", "saved":true, "path":path})).unwrap();
    app.session.execute("path.set", json!({"name":"work", "path":path})).unwrap();
    app.session.execute("select.rect", json!({"x":8,"y":8,"width":32,"height":32})).unwrap();
    app.sync_views();
    apply(&mut app, PathsEvent::Select(Some(key)));
    assert!(active_path_name(&app).is_some());
    app
}

fn check_load(key: PathRef, event: PathsEvent<PathRef>, expected: (i32, i32, i32, i32)) {
    let mut app = app(key);
    let steps = app.session.active().unwrap().history.past_len();
    apply(&mut app, event);
    let st = app.session.active().unwrap();
    let b = st.doc.selection.as_ref().unwrap().content_bounds();
    assert_eq!((b.x0, b.y0, b.x1, b.y1), expected);
    assert_eq!(st.history.past_len(), steps + 1);
    assert_eq!(st.history.entries().last().map(String::as_str), Some("Selection Change"));
    assert_eq!(app.ui.selected_path, None);
    assert!(!app.ui.selected_path_saved);
    assert!(!work_path_shown(&app));
    assert_eq!(active_path_name(&app), None);
}

#[test]
fn the_load_button_untargets_the_path() {
    for key in [PathRef::Work, PathRef::Saved(0)] {
        let event = PathsEvent::footer(PathsFooterButton::Load, vec![key], Mods::NONE);
        check_load(key, event, (24, 0, 56, 64));
    }
}

#[test]
fn the_thumbnail_keeps_the_bounds_of_each_operation_and_untargets_the_path() {
    for (operation, bounds) in [
        (SelectionOperation::New, (24, 0, 56, 64)),
        (SelectionOperation::Add, (8, 0, 56, 64)),
        (SelectionOperation::Subtract, (8, 8, 24, 40)),
        (SelectionOperation::Intersect, (24, 8, 40, 40)),
    ] {
        for key in [PathRef::Work, PathRef::Saved(0)] {
            check_load(key, PathsEvent::load_selection(key, operation), bounds);
        }
    }
}

#[test]
fn a_thumbnail_on_another_row_clears_the_old_target() {
    check_load(PathRef::Work, PathsEvent::load_selection(PathRef::Saved(0), SelectionOperation::New), (24, 0, 56, 64));
}

#[test]
fn the_direct_command_keeps_its_name_and_target() {
    let mut app = app(PathRef::Work);
    app.run("path.toSelection", json!({"name":"work"})).unwrap();
    let st = app.session.active().unwrap();
    assert_eq!(st.history.entries().last().map(String::as_str), Some("Make Selection"));
    assert_eq!(active_path_name(&app).as_deref(), Some("work"));
}
