//! Filter › Render › Place Lamps: with its dialog open, a press on the canvas puts the lamp there through the
//! dialog's fields, a drag carries it along, and one off the image stops at the farthest place a lamp may stand.

use craft::ui::dialog::StackDialog as _;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use photocraft_engine::lamp_cmds::PLACE_LAMPS;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{clear_of_dialogs, move_to, press, release, shown};
use crate::dialogs::lamp_drag::{armed, lamp, place, press as press_lamp};

/// Asserts that the open dialog's lamp stands within a pixel of `to`.
#[track_caller]
fn assert_stands_at(app: &PhotocraftApp, to: [f64; 2], when: &str) {
    let (at, _) = lamp(app).expect("the dialog has a lamp");
    assert!((at[0] - to[0]).abs() <= 1.0 && (at[1] - to[1]).abs() <= 1.0, "{when}: the lamp is at {at:?}, not {to:?}");
}

/// Driven through the app's own frame, so the press passes the dialog and the canvas body as a mouse press does.
#[test]
fn a_press_on_the_canvas_places_the_lamp_and_a_drag_carries_it() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    crate::filter_dialog::open(&mut app, PLACE_LAMPS).unwrap();
    shown(&mut app);
    assert_stands_at(&app, [120.0, 75.0], "the dialog opens");

    clear_of_dialogs(&mut app, [40.0, 40.0]);
    press(&mut app, [40.0, 40.0], egui::Modifiers::NONE);
    assert_stands_at(&app, [40.0, 40.0], "a press");
    move_to(&mut app, [70.0, 90.0], egui::Modifiers::NONE);
    assert_stands_at(&app, [70.0, 90.0], "a drag");
    release(&mut app, [60.0, 120.0], egui::Modifiers::NONE);
    assert_stands_at(&app, [60.0, 120.0], "the release");

    let open = app.framework.dialogs.get::<HostedParamDialog>().and_then(|d| d.key().map(str::to_owned));
    assert_eq!(open.as_deref(), Some(PLACE_LAMPS), "dragging keeps the dialog open");
}

#[test]
fn a_press_sets_how_far_away_the_lamp_stands_and_a_drag_keeps_it() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("channel.new", json!({"name": "Depth", "fill": "black"})).unwrap();
    app.run("channel.target.composite", json!({})).unwrap();
    crate::filter_dialog::open(&mut app, PLACE_LAMPS).unwrap();
    let height = |app: &PhotocraftApp| app.framework.dialogs.get::<HostedParamDialog>().unwrap().fields().number("height").unwrap();
    let start = height(&app);
    let ctx = app.ctx().clone();
    crate::canvas::ensure_filter_preview(&mut app, 0, &ctx);

    assert!(press_lamp(&mut app, [40.0, 40.0], true));
    assert_eq!(height(&app), start, "a press on the lamp only takes hold of it");
    assert!(press_lamp(&mut app, [40.0, 40.0], false));
    let far = height(&app);
    assert!(far < start - 0.2, "everything is far away here: {far} against {start}");
    assert!(place(&mut app, [70.0, 90.0]));
    assert_eq!(height(&app), far, "a drag");
}

#[test]
fn a_lamp_stands_at_most_half_the_canvas_outside_it() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    crate::filter_dialog::open(&mut app, PLACE_LAMPS).unwrap();
    assert!(place(&mut app, [-900.0, 900.0]));
    assert_stands_at(&app, [-200.0, 450.0], "far off the image");
}

/// The control channel can make another document active under the dialog.
#[test]
fn a_press_over_another_document_leaves_a_lamp_with_a_depth_channel_where_it_is() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for _ in 0..2 {
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        app.run("channel.new", json!({"name": "Depth"})).unwrap();
        app.run("channel.target.composite", json!({})).unwrap();
    }
    crate::filter_dialog::open(&mut app, PLACE_LAMPS).unwrap();
    let (start, _) = lamp(&app).unwrap();

    assert!(app.session.set_active(0));
    assert!(!armed(&app), "the depth channel is the other document's");
    assert!(!press_lamp(&mut app, [40.0, 40.0], false));
    assert!(!place(&mut app, [70.0, 90.0]));

    assert!(app.session.set_active(1));
    assert_stands_at(&app, start, "back on its own document");
    assert!(press_lamp(&mut app, [40.0, 40.0], false));
    assert_stands_at(&app, [40.0, 40.0], "a press there");
}
