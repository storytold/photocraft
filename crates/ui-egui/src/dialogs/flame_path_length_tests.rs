//! #30275: Flame dialog and recorded-step editor check the effective path's length before opening.

use craft::automation::actions::ActionStep;
use craft::ui::dialog::{HostedAlert, StackDialog};
use photocraft_doc::{Knot, NamedPath, Path, Subpath};
use photocraft_engine::actions_cmds::{Action, ActionsExt};
use photocraft_engine::render_cmds::{FLAME, FLAME_PATH_TOO_SHORT};
use serde_json::{Value, json};

use crate::PhotocraftApp;

fn straight_path(length: f64) -> Path {
    Path {
        subpaths: vec![Subpath { knots: vec![Knot::corner(10.0, 40.0), Knot::corner(10.0 + length, 40.0)], closed: false, ..Default::default() }],
        ..Default::default()
    }
}

fn app_with_paths(work_len: f64) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 120, "height": 120})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paths", |doc, _| {
            doc.work_path = Some(straight_path(work_len));
            doc.paths.push(NamedPath { name: "Long".into(), path: straight_path(80.0), psd_raw: None, symmetry: None });
            doc.paths.push(NamedPath { name: "Short".into(), path: straight_path(20.0), psd_raw: None, symmetry: None });
            Ok(())
        })
        .unwrap();
    app
}

fn open_alert_message(app: &PhotocraftApp) -> Option<String> {
    app.framework
        .dialogs
        .get::<HostedAlert>()
        .and_then(|alert| alert.json_fields())
        .and_then(|fields| fields.get("message").and_then(Value::as_str).map(str::to_owned))
}

#[test]
fn recorded_flame_editor_checks_recorded_path_instead_of_work_path() {
    // Work path is 30 px (< 50 px), so ordinary menu open and a step without `path` are refused,
    // while a recorded step targeting the 80 px saved path opens its editor.
    let mut app = app_with_paths(30.0);
    assert_eq!(crate::dialogs::filter_dialog::open(&mut app, FLAME).unwrap_err(), FLAME_PATH_TOO_SHORT);
    assert_eq!(crate::panels::actions::open_recorded_editor(&mut app, FLAME, &json!({})).unwrap_err(), FLAME_PATH_TOO_SHORT);
    let dialog = crate::panels::actions::open_recorded_editor(&mut app, FLAME, &json!({"path": "Long"})).unwrap();
    let ctx = app.ctx().clone();
    let _ = crate::dialogs::cancel(&mut app, &ctx, dialog);

    // Work path is 80 px (>= 50 px), so ordinary menu open succeeds, while a recorded step
    // targeting the 20 px saved path is refused.
    let mut app = app_with_paths(80.0);
    let dialog = crate::dialogs::filter_dialog::open(&mut app, FLAME).unwrap();
    let ctx = app.ctx().clone();
    let _ = crate::dialogs::cancel(&mut app, &ctx, dialog);
    assert_eq!(crate::panels::actions::open_recorded_editor(&mut app, FLAME, &json!({"path": "Short"})).unwrap_err(), FLAME_PATH_TOO_SHORT);
}

#[test]
fn record_again_with_floating_selection_shows_flame_alert_and_keeps_state() {
    let mut app = app_with_paths(30.0);
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    app.run("edit.fill", json!({"color": [0.4, 0.4, 0.4]})).unwrap();
    app.run("select.float", json!({"dx": 4, "dy": 0})).unwrap();
    assert!(app.session.active().unwrap().floating.is_some());

    let action = Action::new(
        "Flame Action",
        vec![
            ActionStep::from((FLAME.to_owned(), json!({}))),
            ActionStep::from((FLAME.to_owned(), json!({"path": "Short"}))),
            ActionStep::from((FLAME.to_owned(), json!({"path": "Long"}))),
        ],
    );
    app.session.actions_mut().list.push(action).unwrap();
    let action_idx = app.session.actions().list.actions().len() - 1;
    let before = (app.session.active().unwrap().doc.clone(), app.session.active().unwrap().history.past_len());

    // Default path (30 px work path) and short named path (20 px) must open the alert
    // naming both limits before Record Again's precheck fails, without dropping the float.
    for step_idx in [0, 1] {
        let err = crate::panels::actions::record_again::open(&mut app, action_idx, step_idx).unwrap_err();
        assert_eq!(err, FLAME_PATH_TOO_SHORT);
        let msg = open_alert_message(&app).expect("Flame length alert must open during Record Again");
        assert!(msg.contains("50") && msg.contains("50,000"), "alert names both limits: {msg}");
        let st = app.session.active().unwrap();
        assert!(st.floating.is_some(), "floating selection must remain floating");
        assert!(st.doc == before.0, "document must remain unchanged");
        assert_eq!(st.history.past_len(), before.1, "history must remain unchanged");
        let alert_id = app.framework.dialogs.get::<HostedAlert>().unwrap().id();
        let ctx = app.ctx().clone();
        let _ = crate::dialogs::cancel(&mut app, &ctx, alert_id);
    }

    // Valid named path ("Long", 80 px) opens the Record Again editor without an alert.
    let opened = crate::panels::actions::record_again::open(&mut app, action_idx, 2).unwrap();
    assert!(open_alert_message(&app).is_none());
    let opened_val = opened["dialog"].as_u64().unwrap();
    let dialog_id = app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|id| id.value() == opened_val).unwrap();
    let ctx = app.ctx().clone();
    let _ = crate::dialogs::cancel(&mut app, &ctx, dialog_id);
}
