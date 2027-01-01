//! #30814: in the default workspace the Measurement Log opens docked below the canvas, as the tab after the Timeline.

use craft::behavior::dock::{Action, Target};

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

/// Whether the log stands where the Timeline opens on its own.
fn at_the_timelines_place(app: &PhotocraftApp) -> bool {
    let mut timeline = self::app();
    show(&mut timeline, TIMELINE, true);
    let layout = app.ui.docking.layout();
    layout.place(&LOG.to_owned()) == timeline.ui.docking.layout().place(&TIMELINE.to_owned())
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
