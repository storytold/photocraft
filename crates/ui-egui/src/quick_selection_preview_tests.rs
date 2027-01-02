//! #36144: while a Quick Selection stroke is dragged, the canvas shows the outline of the selection the release commits.

use egui::Modifiers;
use photocraft_raster::Surface;
use serde_json::json;

use super::{feed, live};
use crate::PhotocraftApp;
use crate::canvas::paint_tool::stroking;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::{QuickSelectionMode, Tool};

/// A white document with a red and a blue block on it, a 20 px Quick Selection brush, and the mode `mode`.
fn app(mode: QuickSelectionMode) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 300, "height": 200, "background": "white"})).unwrap();
    for (x, color) in [(30, "#d02020"), (170, "#2020d0")] {
        app.run("select.rect", json!({"x": x, "y": 40, "width": 100, "height": 120})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": color})).unwrap();
    }
    app.run("select.deselect", json!({})).unwrap();
    app.ui.tool = Tool::QuickSelection;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.run("tools.setBrush", json!({"brush": {"size": 20}})).unwrap();
    app.ui.tool_options.quick_selection_mode = mode;
    app.sync_views();
    app
}

fn down(app: &mut PhotocraftApp, (x, y): (f64, f64), mods: Modifiers) {
    tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, mods);
}

fn move_to(app: &mut PhotocraftApp, (x, y): (f64, f64), mods: Modifiers) {
    tool_event(app, ToolEvent::Move { x, y, pressure: 1.0 }, mods);
}

fn up(app: &mut PhotocraftApp, (x, y): (f64, f64), mods: Modifiers) {
    tool_event(app, ToolEvent::Up { x, y }, mods);
    app.sync_views();
}

/// Runs passes until the worker has answered for the whole stroke so far.
fn settle(app: &mut PhotocraftApp) {
    loop {
        let stroke = stroking(app).expect("a stroke").clone();
        feed(app, &stroke);
        if app.quick_selection_preview.as_ref().is_none_or(|preview| preview.job.is_none()) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

fn pixels(app: &PhotocraftApp, selection: Option<&Surface>) -> Option<Vec<f32>> {
    selection.map(|s| s.read_region(app.session.active().unwrap().doc.bounds()))
}

fn selected(app: &PhotocraftApp) -> Option<Vec<f32>> {
    pixels(app, app.session.active().unwrap().doc.selection.as_ref())
}

/// What the canvas shows; `None` when it shows the document's own selection.
fn shown(app: &PhotocraftApp) -> Option<Option<Vec<f32>>> {
    live(app, app.session.active().unwrap().doc.id).map(|shown| pixels(app, shown.selection.as_ref()))
}

#[test]
fn the_drag_shows_the_selection_the_release_commits() {
    let path = [(50.0, 100.0), (110.0, 100.0), (200.0, 100.0)];
    for (mode, mods) in [(QuickSelectionMode::New, Modifiers::NONE), (QuickSelectionMode::Add, Modifiers::NONE), (QuickSelectionMode::Add, Modifiers::ALT)] {
        let mut app = app(mode);
        if mode == QuickSelectionMode::Add {
            app.run("select.rect", json!({"x": 20, "y": 20, "width": 60, "height": 160})).unwrap();
        }
        let (before, steps) = (selected(&app), app.session.active().unwrap().history.past_len());
        down(&mut app, path[0], mods);
        move_to(&mut app, path[1], mods);
        settle(&mut app);
        let first = shown(&app).expect("the selection shows before the release");
        assert_ne!(first, before, "{mode:?} {mods:?}");
        move_to(&mut app, path[2], mods);
        settle(&mut app);
        let last = shown(&app).unwrap();
        assert_ne!(last, first, "{mode:?} {mods:?}: it follows the drag");
        assert_eq!((selected(&app), app.session.active().unwrap().history.past_len()), (before, steps), "{mode:?} {mods:?}: nothing is committed yet");
        up(&mut app, path[2], mods);
        assert_eq!(selected(&app), last, "{mode:?} {mods:?}");
        assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1, "{mode:?} {mods:?}");
        assert!(shown(&app).is_none() && app.quick_selection_preview.is_none());
    }
}

/// A drag that moves the outline shows no new selection, and what was found before an undo is not shown after it.
#[test]
fn no_selection_shows_that_the_release_would_not_make() {
    let mut moving = app(QuickSelectionMode::New);
    moving.run("select.rect", json!({"x": 20, "y": 20, "width": 200, "height": 160})).unwrap();
    down(&mut moving, (50.0, 100.0), Modifiers::NONE);
    move_to(&mut moving, (90.0, 100.0), Modifiers::NONE);
    settle(&mut moving);
    assert!(shown(&moving).is_none());

    let mut undone = app(QuickSelectionMode::Add);
    undone.run("select.rect", json!({"x": 20, "y": 20, "width": 60, "height": 160})).unwrap();
    down(&mut undone, (50.0, 100.0), Modifiers::NONE);
    move_to(&mut undone, (110.0, 100.0), Modifiers::NONE);
    settle(&mut undone);
    assert!(shown(&undone).is_some());
    undone.session.undo();
    assert!(shown(&undone).is_none());
}
