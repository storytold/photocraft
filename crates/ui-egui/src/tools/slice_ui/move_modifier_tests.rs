//! #26573: Slice Select's move modifiers, as measured in the reference application on slice A [100,100,250,200]:
//! Shift added during a move keeps it horizontal or vertical, and Alt held from the press copies the slice (one
//! "Copy Slice" step) instead of moving it. The copy is also an engine command.

use egui::Modifiers;
use photocraft_doc::slices::{Slice, SliceOrigin};
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{move_to, press, release};
use crate::state::Tool;

const A: Rect = Rect::new(100, 100, 250, 200);

/// A 500 x 400 document with user slice A (named, with a URL), Slice Select on and snapping off (the measured +75
/// for a +70 drag was most likely snapping).
fn app() -> (Box<PhotocraftApp>, u32) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 500, "height": 400, "background": "white"})).unwrap();
    let a = app.run("slice.new", json!({"rect": [100, 100, 150, 100], "name": "A", "url": "a.html"})).unwrap();
    app.ui.tool = Tool::SliceSelect;
    app.ui.extras.snap = false;
    (app, a["slice"].as_u64().unwrap() as u32)
}

fn slices(app: &PhotocraftApp) -> Vec<Slice> {
    app.session.active().unwrap().doc.slices.list.clone()
}

fn history(app: &PhotocraftApp) -> (usize, Option<String>) {
    let history = &app.session.active().unwrap().history;
    (history.past_len(), history.entries().last().cloned())
}

fn near(a: i32, b: i32) -> bool {
    (a - b).abs() <= 1
}

#[test]
fn shift_added_during_a_move_keeps_the_top_where_it_was() {
    let (mut app, a) = app();
    press(&mut app, [175.0, 150.0], Modifiers::NONE);
    move_to(&mut app, [205.0, 156.0], Modifiers::NONE);
    move_to(&mut app, [245.0, 164.0], Modifiers::SHIFT);
    release(&mut app, [245.0, 164.0], Modifiers::SHIFT);
    let moved = app.session.active().unwrap().doc.slices.get(a).unwrap().rect;
    assert_eq!(moved.y0, A.y0, "Shift keeps the move horizontal: {moved:?}");
    assert!(near(moved.x0, 170) && moved.size() == A.size(), "x moves by the drag: {moved:?}");
}

#[test]
fn alt_from_the_press_copies_the_slice_on_top_in_one_step_and_undo_removes_it() {
    let (mut app, a) = app();
    let before = slices(&app);
    let (past, _) = history(&app);
    press(&mut app, [175.0, 150.0], Modifiers::ALT);
    move_to(&mut app, [195.0, 225.0], Modifiers::ALT);
    move_to(&mut app, [215.0, 300.0], Modifiers::ALT);
    release(&mut app, [215.0, 300.0], Modifiers::ALT);

    let after = slices(&app);
    assert_eq!(after.len(), before.len() + 1, "a new slice: {after:?}");
    assert_eq!(app.session.active().unwrap().doc.slices.get(a).unwrap().rect, A, "A stays where it was");
    let copy = after.last().unwrap();
    assert_ne!(copy.id, a, "the copy is on top of the stacking order");
    assert!(near(copy.rect.x0, 140) && near(copy.rect.y0, 250) && copy.rect.size() == A.size(), "the copy goes where A was dragged: {:?}", copy.rect);
    assert_eq!((copy.origin, copy.name.as_str(), copy.url.as_str()), (SliceOrigin::User, "A", "a.html"), "the copy has A's options");
    assert_eq!(history(&app), (past + 1, Some("Copy Slice".to_string())));

    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(slices(&app), before, "one undo removes the copy and leaves A as it was");
}

#[test]
fn a_move_without_modifiers_moves_the_slice_by_the_drag() {
    let (mut app, a) = app();
    let count = slices(&app).len();
    press(&mut app, [175.0, 150.0], Modifiers::NONE);
    move_to(&mut app, [195.0, 225.0], Modifiers::NONE);
    release(&mut app, [215.0, 300.0], Modifiers::NONE);
    let moved = app.session.active().unwrap().doc.slices.get(a).unwrap().rect;
    assert!(near(moved.x0, 140) && near(moved.y0, 250) && moved.size() == A.size(), "{moved:?}");
    assert_eq!(slices(&app).len(), count, "no copy");
}

#[test]
fn the_copy_runs_without_the_gui_as_an_engine_command() {
    let (mut app, a) = app();
    let (past, _) = history(&app);
    let copied = app.run("slice.copy", json!({"slice": a, "rect": [140, 250, 150, 100]})).unwrap();
    let copy = copied["slice"].as_u64().unwrap() as u32;
    let doc = &app.session.active().unwrap().doc;
    assert_eq!(doc.slices.get(copy).unwrap().rect, Rect::new(140, 250, 290, 350));
    assert_eq!(doc.slices.get(a).unwrap().rect, A);
    assert_eq!(doc.slices.list.last().map(|s| s.id), Some(copy));
    assert_eq!(history(&app), (past + 1, Some("Copy Slice".to_string())));
    assert!(app.run("slice.copy", json!({"slice": a, "rect": [600, 600, 10, 10]})).is_err(), "a copy off the canvas is refused");
}
