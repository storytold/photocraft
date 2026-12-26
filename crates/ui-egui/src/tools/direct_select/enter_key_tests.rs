//! #13208, #33499: bare Enter ends an idle Direct Selection anchor selection and puts the saved path or Work Path away,
//! without an edit.

use craft::draw::ui::paths::PathsEvent;
use egui::{Key, Modifiers};
use photocraft_doc::vector::Path;
use serde_json::json;

use super::{DirectSelection, PathRef, active_paths};
use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

fn app(name: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 160})).unwrap();
    app.run(
        "path.set",
        json!({"name": name, "path": {
            "subpaths": [{"closed": true, "knots": [[30, 40], [110, 40], [110, 120], [30, 120]]}]
        }}),
    )
    .unwrap();
    app.sync_views();
    app.ui.tool = Tool::DirectSelection;
    app.ui.selected_path = Some(name.into());
    app
}

fn select_anchor(app: &mut PhotocraftApp, target: PathRef) {
    testing::click(app, [30.0, 120.0], Modifiers::NONE);
    assert_eq!(app.ui.direct_selection.target, Some(target));
    assert_eq!(app.ui.direct_selection.anchors, [[0, 3]]);
}

fn path(app: &PhotocraftApp) -> Path {
    app.session.active().unwrap().doc.paths[0].path.clone()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2]) {
    testing::press(app, from, Modifiers::NONE);
    testing::move_to(app, to, Modifiers::NONE);
    testing::release(app, to, Modifiers::NONE);
}

#[test]
fn enter_clears_saved_path_anchors_and_target_without_history_or_revealing_work_path() {
    let mut app = app("Outline");
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"knots": [[20, 20], [70, 20]]}]}})).unwrap();
    app.ui.selected_path = Some("Outline".into());
    select_anchor(&mut app, PathRef::Saved(0));
    let (before, n) = (path(&app), steps(&app));
    testing::key(&mut app, Key::Enter, Modifiers::NONE);
    assert_eq!(app.ui.direct_selection, DirectSelection::default());
    assert_eq!(app.ui.selected_path, None);
    assert!(active_paths(&app).is_empty(), "neither the saved path nor the Work Path is drawn");
    assert_eq!(path(&app), before);
    assert_eq!(steps(&app), n);
}

#[test]
fn an_arrow_after_enter_cannot_nudge_the_previously_selected_saved_path_anchor() {
    let mut app = app("Outline");
    select_anchor(&mut app, PathRef::Saved(0));
    let (before, n) = (path(&app), steps(&app));
    testing::key(&mut app, Key::Enter, Modifiers::NONE);
    // Keep this independent of the deselection assertions: the old handler must fail on the real nudge itself.
    testing::key(&mut app, Key::ArrowRight, Modifiers::NONE);
    assert_eq!(path(&app), before, "Enter prevents the following arrow from moving the anchor");
    assert_eq!(steps(&app), n);
}

/// #33499: the Work Path is put away like a saved path, also when it is only shown and has no selected row. A drag where
/// its corner was changes nothing, and its row in the Paths panel brings it back.
#[test]
fn enter_puts_the_work_path_away_until_its_row_is_selected_again() {
    for row in [Some("work"), None] {
        let mut app = app("work");
        app.ui.selected_path = row.map(str::to_owned);
        select_anchor(&mut app, PathRef::Work);
        let work = |app: &PhotocraftApp| app.session.active().unwrap().doc.work_path.clone();
        let (before, n) = (work(&app), steps(&app));
        testing::key(&mut app, Key::Enter, Modifiers::NONE);
        assert_eq!(app.ui.direct_selection, DirectSelection::default(), "{row:?}");
        assert_eq!(app.ui.selected_path, None, "{row:?}");
        assert!(active_paths(&app).is_empty(), "no outline is drawn: {row:?}");
        drag(&mut app, [30.0, 120.0], [50.0, 100.0]);
        assert_eq!(work(&app), before, "the hidden path takes no drag: {row:?}");
        assert_eq!(steps(&app), n, "{row:?}");

        crate::vector_ui::apply_paths_event(&mut app, PathsEvent::Select(Some(PathRef::Work)));
        drag(&mut app, [30.0, 120.0], [50.0, 100.0]);
        assert_ne!(work(&app), before, "it can be edited again: {row:?}");
    }
}

#[test]
fn modified_enter_keeps_saved_path_anchors_and_target() {
    for modifiers in [Modifiers::SHIFT, Modifiers::ALT] {
        let mut app = app("Outline");
        select_anchor(&mut app, PathRef::Saved(0));
        let (selection, before, n) = (app.ui.direct_selection.clone(), path(&app), steps(&app));
        testing::key(&mut app, Key::Enter, modifiers);
        assert_eq!(app.ui.direct_selection, selection, "{modifiers:?}");
        assert_eq!(app.ui.selected_path.as_deref(), Some("Outline"));
        assert_eq!(path(&app), before);
        assert_eq!(steps(&app), n);
    }
}

#[test]
fn enter_without_selected_anchors_keeps_the_saved_path_targeted() {
    let mut app = app("Outline");
    testing::click(&mut app, [70.0, 120.0], Modifiers::NONE);
    assert_eq!(app.ui.direct_selection.target, Some(PathRef::Saved(0)));
    assert!(app.ui.direct_selection.segment.is_some());
    assert!(app.ui.direct_selection.anchors.is_empty());
    let (selection, before, n) = (app.ui.direct_selection.clone(), path(&app), steps(&app));
    testing::key(&mut app, Key::Enter, Modifiers::NONE);
    assert_eq!(app.ui.direct_selection, selection);
    assert_eq!(app.ui.selected_path.as_deref(), Some("Outline"));
    assert_eq!(path(&app), before);
    assert_eq!(steps(&app), n);
}

#[test]
fn escape_still_keeps_anchors_and_the_saved_path_targeted() {
    let mut app = app("Outline");
    select_anchor(&mut app, PathRef::Saved(0));
    let (selection, before, n) = (app.ui.direct_selection.clone(), path(&app), steps(&app));
    testing::key(&mut app, Key::Escape, Modifiers::NONE);
    assert_eq!(app.ui.direct_selection, selection, "the pinned Direct Selection overlay leaves idle Escape to the window");
    assert_eq!(app.ui.selected_path.as_deref(), Some("Outline"));
    assert!(active_paths(&app).iter().any(|(target, _)| *target == PathRef::Saved(0)));
    assert_eq!(path(&app), before);
    assert_eq!(steps(&app), n);
}

fn ready_points_transform() -> Box<PhotocraftApp> {
    let mut app = app("Outline");
    select_anchor(&mut app, PathRef::Saved(0));
    testing::click(&mut app, [110.0, 40.0], Modifiers::SHIFT);
    assert_eq!(app.ui.direct_selection.anchors.len(), 2);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.freeTransform", json!({})).unwrap();
    let [x0, y0, x1, y1] = app.ui.transform.as_ref().unwrap().rect_array();
    assert!(x1 > x0 && y1 > y0, "the diagonal anchor selection gives the transform a nondegenerate box");
    app.ui.transform.as_mut().unwrap().edit_box(|b| *b = b.moved((0.0, 5.0).into()));
    // The native key route reads the claims from the preceding canvas pass, including this newly opened session.
    testing::shown(&mut app);
    assert_eq!(app.ui.direct_selection.anchors.len(), 2, "both anchors remain selected before confirming the transform");
    app
}

#[test]
fn enter_commits_an_active_points_transform_instead_of_deselecting_the_path() {
    let mut direct = ready_points_transform();
    let (before, n) = (path(&direct), steps(&direct));
    // The existing command route owns the post-transform anchor lifetime: path.transform replaces the revision,
    // and stale Direct Selection owners are cleared. Do not substitute Path Selection's component lifetime here.
    crate::transform_tool::commit(&mut direct);
    assert!(direct.ui.transform.is_none());
    assert_ne!(path(&direct), before);
    assert_eq!(steps(&direct), n + 1);
    assert_eq!(direct.ui.selected_path.as_deref(), Some("Outline"));

    let mut app = ready_points_transform();
    let (before, n) = (path(&app), steps(&app));
    testing::key(&mut app, Key::Enter, Modifiers::NONE);
    assert!(app.ui.transform.is_none(), "native Enter commits the active points transform: {}", app.ui.status);
    assert_ne!(path(&app), before);
    assert_eq!(steps(&app), n + 1);
    assert_eq!(app.ui.selected_path.as_deref(), Some("Outline"));
    assert_eq!(path(&app), path(&direct), "native Enter commits the same selected points as the existing direct confirmation");
    // Both routes must settle the canvas-derived shown selection before comparison.
    testing::frame(&mut direct);
    testing::frame(&mut app);
    let components = |app: &PhotocraftApp| {
        let selected = &app.ui.direct_selection;
        (selected.target, selected.anchors.clone(), selected.segment, selected.shown.clone())
    };
    assert_eq!(components(&app), components(&direct), "native Enter retains the existing command route's selection semantics");
}
