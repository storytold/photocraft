//! #30814: in the default workspace the Measurement Log opens docked below the canvas, as the tab after the Timeline.

use craft::behavior::dock::{Action, DockPlacement, Target};

use crate::PhotocraftApp;
use crate::panels::panel_docking::{apply, is_front, is_shown, probe, show_panel};

const LOG: &str = "measurementLog";
const TIMELINE: &str = "timeline";

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), Default::default())
}

fn show(app: &mut PhotocraftApp, panel: &str, on: bool) {
    show_panel(app, panel, Some(on)).unwrap();
    assert_eq!(is_shown(app, panel), on, "{panel}");
}

fn floats(app: &PhotocraftApp) -> bool {
    app.ui.docking.layout().floating.iter().any(|window| window.contains(&LOG.to_owned()))
}

/// Whether `panel` stands where the Timeline opens on its own: in the group below the canvas.
fn below_the_canvas(app: &PhotocraftApp, panel: &str) -> bool {
    let mut timeline = self::app();
    show(&mut timeline, TIMELINE, true);
    let layout = app.ui.docking.layout();
    layout.place(&panel.to_owned()) == timeline.ui.docking.layout().place(&TIMELINE.to_owned())
}

fn at_the_timelines_place(app: &PhotocraftApp) -> bool {
    below_the_canvas(app, LOG)
}

fn float_log(app: &mut PhotocraftApp) {
    let rect = egui::Rect::from_min_size(egui::pos2(300.0, 200.0), egui::vec2(500.0, 300.0));
    apply(app, vec![Action::move_panel(LOG.to_owned(), Target::float(rect))]).unwrap();
    assert!(floats(app));
}

#[test]
fn it_opens_below_the_canvas_when_the_timeline_is_closed() {
    let mut app = app();
    assert!(!is_shown(&app, LOG) && !is_shown(&app, TIMELINE));
    show(&mut app, LOG, true);
    assert!(!is_shown(&app, TIMELINE), "only the panel asked for opens");
    assert!(!floats(&app) && at_the_timelines_place(&app));
    // The Timeline comes back before it.
    show(&mut app, TIMELINE, true);
    assert_eq!(probe::group_of(&app, LOG), [TIMELINE, LOG]);
}

#[test]
fn it_opens_in_front_as_the_tab_after_the_timeline() {
    let mut app = app();
    show(&mut app, TIMELINE, true);
    assert!(!is_shown(&app, LOG), "only the panel asked for opens");
    show(&mut app, LOG, true);
    assert_eq!(probe::group_of(&app, LOG), [TIMELINE, LOG]);
    assert!(is_front(&app, LOG) && !floats(&app));
}

/// It can be floated by hand, and closing and opening it again keeps the place the user chose.
#[test]
fn a_place_the_user_chose_is_kept() {
    let mut app = app();
    show(&mut app, LOG, true);
    let rect = egui::Rect::from_min_size(egui::pos2(300.0, 200.0), egui::vec2(500.0, 300.0));
    apply(&mut app, vec![Action::move_panel(LOG.to_owned(), Target::float(rect))]).unwrap();
    assert!(floats(&app));
    show(&mut app, LOG, false);
    show(&mut app, LOG, true);
    assert!(floats(&app), "it floats again");

    let saved = crate::dock::snapshot(&app);
    let mut again = self::app();
    crate::dock::apply(&mut again, &saved);
    assert!(is_shown(&again, LOG) && floats(&again), "the saved layout keeps it too");
}

/// Not measured in the reference application: in the other built-in workspaces it floats at first, as before.
#[test]
fn the_other_built_in_workspaces_float_it() {
    let mut app = app();
    app.ui.docking = super::preset("Motion").into();
    show(&mut app, LOG, true);
    assert!(floats(&app));
}

/// Opening the log with the Timeline closed must not tie the Timeline's place to the log: floating the log leaves the
/// Timeline to open below the canvas.
#[test]
fn the_timeline_opens_below_the_canvas_after_the_log_floats() {
    let mut app = app();
    show(&mut app, LOG, true);
    float_log(&mut app);
    show(&mut app, TIMELINE, true);
    assert!(below_the_canvas(&app, TIMELINE), "{:?}", probe::group_of(&app, TIMELINE));
    assert!(floats(&app), "the log still floats");
    assert_eq!(probe::group_of(&app, TIMELINE), [TIMELINE]);
}

/// A place the user chose for the log survives the Timeline opening between its close and its reopening.
#[test]
fn the_log_keeps_its_floating_place_when_the_timeline_opens_between() {
    let mut app = app();
    show(&mut app, LOG, true);
    float_log(&mut app);
    let rect = app.ui.docking.layout().floating.iter().find(|window| window.contains(&LOG.to_owned())).map(|window| window.rect).unwrap();
    show(&mut app, LOG, false);
    show(&mut app, TIMELINE, true);
    assert!(below_the_canvas(&app, TIMELINE) && !floats(&app));
    show(&mut app, LOG, true);
    assert!(floats(&app), "it floats again");
    let again = app.ui.docking.layout().floating.iter().find(|window| window.contains(&LOG.to_owned())).map(|window| window.rect).unwrap();
    assert_eq!(again, rect, "at the rectangle the user left it");
    assert!(below_the_canvas(&app, TIMELINE));
}

/// Dragging the log into another group leaves the Timeline to open below the canvas, not in that group.
#[test]
fn the_timeline_opens_below_the_canvas_after_the_log_joins_another_group() {
    let mut app = app();
    show(&mut app, LOG, true);
    apply(&mut app, vec![Action::move_beside(LOG.to_owned(), "layers".to_owned(), DockPlacement::tab(None))]).unwrap();
    assert!(probe::group_of(&app, LOG).contains(&"layers".to_owned()));
    show(&mut app, TIMELINE, true);
    assert!(below_the_canvas(&app, TIMELINE), "{:?}", probe::group_of(&app, TIMELINE));
    assert!(probe::group_of(&app, LOG).contains(&"layers".to_owned()), "the log stays where it was put");
}

/// The log's tab mate is the place it stood beside, but it moves with the log: the Timeline still opens below the canvas.
#[test]
fn the_timeline_opens_below_the_canvas_after_the_log_floats_with_a_tab_mate() {
    let mut app = app();
    show(&mut app, LOG, true);
    apply(&mut app, vec![Action::move_beside("info".to_owned(), LOG.to_owned(), DockPlacement::tab(None))]).unwrap();
    assert!(probe::group_of(&app, LOG).contains(&"info".to_owned()));
    let rect = egui::Rect::from_min_size(egui::pos2(300.0, 200.0), egui::vec2(500.0, 300.0));
    apply(&mut app, vec![Action::move_group(LOG.to_owned(), Target::float(rect))]).unwrap();
    assert!(floats(&app));
    show(&mut app, TIMELINE, true);
    assert!(below_the_canvas(&app, TIMELINE), "{:?}", probe::group_of(&app, TIMELINE));
    assert!(floats(&app) && probe::group_of(&app, LOG).contains(&"info".to_owned()), "the group stays where it was put");
}

/// A Timeline that closed in a window with the log comes back at that window's rectangle when the log has gone
/// elsewhere, not below the canvas and not into the log's new group.
#[test]
fn a_floating_timeline_keeps_its_window_when_the_log_moves_away() {
    let mut app = app();
    show(&mut app, LOG, true);
    show(&mut app, TIMELINE, true);
    let rect = egui::Rect::from_min_size(egui::pos2(300.0, 200.0), egui::vec2(500.0, 300.0));
    apply(&mut app, vec![Action::move_group(LOG.to_owned(), Target::float(rect))]).unwrap();
    assert!(floats(&app));
    show(&mut app, TIMELINE, false);
    apply(&mut app, vec![Action::move_beside(LOG.to_owned(), "layers".to_owned(), DockPlacement::tab(None))]).unwrap();
    assert!(!floats(&app));
    show(&mut app, TIMELINE, true);
    let window = app.ui.docking.layout().floating.iter().find(|window| window.contains(&TIMELINE.to_owned())).map(|window| window.rect);
    assert_eq!(window, Some(rect), "at the rectangle it closed at");
    assert!(probe::group_of(&app, LOG).contains(&"layers".to_owned()), "the log stays where it was put");
}

/// A panel the log stood beside that stays where it was is still a place to go back to: the Timeline reopens where its
/// group stood in the column, not below the canvas.
#[test]
fn the_timeline_goes_back_beside_a_panel_that_did_not_move() {
    let mut app = app();
    show(&mut app, LOG, true);
    show(&mut app, TIMELINE, true);
    apply(&mut app, vec![Action::move_group(LOG.to_owned(), Target::at("color".to_owned(), DockPlacement::group(true, None)))]).unwrap();
    assert!(!below_the_canvas(&app, LOG));
    show(&mut app, TIMELINE, false);
    apply(&mut app, vec![Action::move_beside(LOG.to_owned(), "layers".to_owned(), DockPlacement::tab(None))]).unwrap();
    show(&mut app, TIMELINE, true);
    let layout = app.ui.docking.layout();
    let column = layout.place(&TIMELINE.to_owned()).and_then(|place| layout.column(&place)).expect("in a column");
    assert!(column.panels().any(|panel| panel == "properties"), "beside Properties, where its group stood");
    assert!(!below_the_canvas(&app, TIMELINE));
}
