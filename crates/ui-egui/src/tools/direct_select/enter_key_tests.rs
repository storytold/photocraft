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
fn only_a_bare_enter_on_selected_anchors_clears_them_and_the_saved_path_target() {
    let mut app = app("Outline");
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"knots": [[20, 20], [70, 20]]}]}})).unwrap();
    app.ui.selected_path = Some("Outline".into());
    let (before, n) = (path(&app), steps(&app));
    let kept = |app: &mut PhotocraftApp, key: Key, mods: Modifiers| {
        let selection = app.ui.direct_selection.clone();
        testing::key(app, key, mods);
        assert_eq!(app.ui.direct_selection, selection, "{key:?} {mods:?}");
        assert_eq!(app.ui.selected_path.as_deref(), Some("Outline"), "{key:?} {mods:?}");
        assert!(active_paths(app).iter().any(|(target, _)| *target == PathRef::Saved(0)));
    };
    testing::click(&mut app, [70.0, 120.0], Modifiers::NONE);
    assert!(app.ui.direct_selection.segment.is_some() && app.ui.direct_selection.anchors.is_empty(), "a segment on its own");
    kept(&mut app, Key::Enter, Modifiers::NONE);
    select_anchor(&mut app, PathRef::Saved(0));
    kept(&mut app, Key::Enter, Modifiers::SHIFT);
    kept(&mut app, Key::Enter, Modifiers::ALT);
    kept(&mut app, Key::Escape, Modifiers::NONE);

    testing::key(&mut app, Key::Enter, Modifiers::NONE);
    assert_eq!(app.ui.direct_selection, DirectSelection::default());
    assert_eq!(app.ui.selected_path, None);
    assert!(active_paths(&app).is_empty(), "neither the saved path nor the Work Path is drawn");
    testing::key(&mut app, Key::ArrowRight, Modifiers::NONE);
    assert_eq!(path(&app), before, "the following arrow moves no anchor");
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
fn enter_commits_an_active_points_transform_instead_of_deselecting_the_path() {
    let mut app = app("Outline");
    select_anchor(&mut app, PathRef::Saved(0));
    testing::click(&mut app, [110.0, 40.0], Modifiers::SHIFT);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.freeTransform", json!({})).unwrap();
    app.ui.transform.as_mut().unwrap().edit_box(|b| *b = b.moved((0.0, 5.0).into()));
    // The native key route reads the claims from the preceding canvas pass, including this newly opened session.
    testing::shown(&mut app);
    assert_eq!(app.ui.direct_selection.anchors.len(), 2, "both anchors remain selected before confirming the transform");
    let n = steps(&app);
    testing::key(&mut app, Key::Enter, Modifiers::NONE);
    assert!(app.ui.transform.is_none(), "native Enter commits the active points transform: {}", app.ui.status);
    let anchors: Vec<_> = path(&app).subpaths[0].knots.iter().map(|k| [k.anchor.x, k.anchor.y]).collect();
    assert_eq!(anchors, [[30.0, 40.0], [110.0, 45.0], [110.0, 120.0], [30.0, 125.0]], "the two selected anchors moved");
    assert_eq!(steps(&app), n + 1);
    assert_eq!(app.ui.selected_path.as_deref(), Some("Outline"), "the path stays targeted");
    assert!(app.ui.direct_selection.anchors.is_empty(), "the box ends the selection, as with its button");
}
