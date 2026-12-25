//! A board with Lock All stays as it is under the Artboard tool, and an alert says why (#33171).

use super::*;
use crate::canvas::testing::{self, ToolEvent, tool_event};
use craft::ui::dialog::{HostedAlert, StackDialog};
use egui::Modifiers;

/// The messages of the alerts open now.
fn alerts(app: &PhotocraftApp) -> Vec<String> {
    let dialogs = &app.framework.dialogs;
    let message = |id| dialogs.get_by_id::<HostedAlert>(id)?.json_fields()?.get("message")?.as_str().map(String::from);
    dialogs.stack().ids().filter_map(message).collect()
}

/// A document with one selected board that has Lock All.
fn locked_board() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("layer.new.artboard", json!({"rect": [100, 100, 160, 100]})).unwrap();
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    app.sync_views();
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    app.ui.tool = Tool::Artboard;
    testing::shown(&mut app);
    app
}

fn drag(app: &mut PhotocraftApp, [x, y]: [f64; 2]) {
    tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Move { x: x + 15.0, y: y + 10.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Move { x: x + 30.0, y: y + 20.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: x + 30.0, y: y + 20.0 }, Modifiers::NONE);
}

#[test]
fn a_handle_drag_a_label_drag_and_an_arrow_key_leave_a_locked_board_and_say_so() {
    type Act = fn(&mut PhotocraftApp);
    let acts: [(&str, Act); 3] = [
        (RESIZE_LOCKED, |app| drag(app, [260.0, 150.0])),
        (MOVE_LOCKED, |app| {
            // On the name above the top-left corner.
            let zoom = testing::view(app).unwrap().zoom;
            drag(app, [100.0 + 8.0 / zoom, 100.0 - 10.0 / zoom]);
        }),
        (NUDGE_LOCKED, |app| testing::key(app, egui::Key::ArrowRight, Modifiers::NONE)),
    ];
    for (message, act) in acts {
        let mut app = locked_board();
        let state = |app: &PhotocraftApp| {
            let st = app.session.active().unwrap();
            (st.doc.artboards()[0].2.rect, st.history.past_len())
        };
        let before = state(&app);
        act(&mut app);
        assert_eq!(state(&app), before, "{message}");
        assert_eq!(alerts(&app), [message]);
    }
}
