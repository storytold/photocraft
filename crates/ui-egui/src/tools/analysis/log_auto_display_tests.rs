//! #30798: Auto Display Panel in the Measurement Log's panel menu decides whether Record Measurements opens the panel.

use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use serde_json::{Value, json};

use super::{AUTO_DISPLAY, MEASUREMENT_LOG};
use crate::panels::{panel_docking, registry};
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

fn app_with_ruler() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 160, "height": 120})).unwrap();
    app.run("image.analysis.rulerTool", json!({"start": [10, 50], "end": [60, 50]})).unwrap();
    app.ui.tool = Tool::Ruler;
    app
}

/// Records as the menu does and gives the number of rows then in the log.
fn record(app: &mut PhotocraftApp) -> usize {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "image.analysis.recordMeasurements", json!({})).unwrap();
    app.session.analysis.log.len()
}

fn show(app: &mut PhotocraftApp, on: bool) {
    panel_docking::show_panel(app, MEASUREMENT_LOG, Some(on)).unwrap();
}

/// The panel menu's row and whether it is enabled with a check mark.
fn row(app: &PhotocraftApp) -> (CommandRef, bool) {
    let entry = registry::entry(MEASUREMENT_LOG).unwrap();
    let command = (entry.rows)(app)
        .into_iter()
        .find_map(|row| match row {
            PanelRow::Labelled(label, command) if label.as_str() == "Auto Display Panel" => Some(command),
            _ => None,
        })
        .expect("the panel menu lists the entry");
    let states = (entry.states)(app, entry.id);
    let state = &states.iter().find(|(c, _)| *c == command).expect("the entry has a state").1;
    let checked = *state == CommandState::new().checked(true);
    (command, checked)
}

#[test]
fn recording_opens_the_closed_panel_only_while_the_menu_entry_is_checked() {
    let mut app = app_with_ruler();
    assert!(row(&app).1, "on by default");
    record(&mut app);
    assert!(panel_docking::is_shown(&app, MEASUREMENT_LOG));

    let (ctx, command) = (app.ctx().clone(), row(&app).0);
    assert!(registry::run_fired(&mut app, &ctx, &command));
    assert!(!row(&app).1);
    show(&mut app, false);
    assert_eq!(record(&mut app), 2, "the row is recorded all the same");
    assert!(!panel_docking::is_shown(&app, MEASUREMENT_LOG));

    show(&mut app, true);
    show(&mut app, false);
    assert!(!row(&app).1, "opening and closing the panel keeps the setting");
    record(&mut app);
    assert!(!panel_docking::is_shown(&app, MEASUREMENT_LOG));
}

#[test]
fn automation_sets_the_entry_and_refuses_other_values() {
    let mut app = app_with_ruler();
    let ctx = app.ctx().clone();
    let execute = |app: &mut PhotocraftApp, params: Value| {
        let (request, _reply) = crate::control::ControlRequest::new("engine.execute", json!({"command": AUTO_DISPLAY, "params": params}));
        match crate::control::handle(app, &ctx, &request) {
            crate::control::Reply::Done(reply) => reply,
            _ => panic!("the command replies at once"),
        }
    };
    for on in [false, false, true] {
        execute(&mut app, json!({"on": on}));
        assert_eq!(row(&app).1, on);
    }
    for bad in [json!({"on": "no"}), json!({"show": false}), json!({"on": false, "show": false})] {
        let reply = execute(&mut app, bad.clone());
        assert!(reply.get("error").is_some(), "{bad}: {reply}");
        assert!(row(&app).1, "{bad} changed the setting");
    }
}
