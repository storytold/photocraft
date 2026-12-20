//! #26500: over the control port, the Preferences window takes no value its OK could not save. `ui.dialog.set` refuses
//! a value `prefs.set` refuses, with the same message, and leaves the draft as it was; `ui.dialog.confirm` writes the
//! changes before it closes, so a refused write is its error and the window stays open.

use super::*;

fn call(app: &mut PhotocraftApp, ctx: &egui::Context, method: &str, params: Value) -> Value {
    let (req, _rx) = ControlRequest::new(method, params);
    match handle(app, ctx, &req) {
        Reply::Done(v) => v,
        _ => panic!("{method}: expected an immediate reply"),
    }
}

/// The Preferences window as `ui.inspect` lists it, or `None` when it is closed.
fn window(app: &mut PhotocraftApp, ctx: &egui::Context) -> Option<Value> {
    let listed = call(app, ctx, "ui.inspect", json!({}))["result"]["dialogs"].as_array().cloned().unwrap_or_default();
    listed.into_iter().find(|d| d["key"] == "preferences")
}

/// Opens Preferences on `page` and returns its id and the draft's values.
fn open(app: &mut PhotocraftApp, ctx: &egui::Context, page: &str) -> (Value, Value) {
    call(app, ctx, "ui.menu.invoke", json!({"id": format!("edit.preferences.{page}")}));
    let window = window(app, ctx).expect("the Preferences window is listed");
    (window["id"].clone(), window["fields"]["values"].clone())
}

#[test]
fn set_refuses_a_value_prefs_set_refuses_and_keeps_the_draft() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    let (id, values) = open(&mut app, &ctx, "performance");
    let saved_levels = app.session.prefs().performance.cache_levels;
    let levels = if saved_levels == 6 { 5 } else { 6 };
    let mut edited = values.clone();
    edited["performance"]["historyStates"] = json!(5000);
    edited["performance"]["cacheLevels"] = json!(levels);
    let r = call(&mut app, &ctx, "ui.dialog.set", json!({"dialog": id, "field": "values", "value": edited}));
    assert_eq!(r["ok"], false, "{r}");
    let refused = app.run("prefs.set", json!({"path": "performance.historyStates", "value": 5000})).expect_err("prefs.set refuses 5000 history states");
    assert!(r["error"].as_str().is_some_and(|e| refused.contains(e)), "the same message as prefs.set: {r} / {refused}");
    let shown = window(&mut app, &ctx).expect("the window stays open");
    assert_eq!(shown["fields"]["values"]["performance"], values["performance"], "the draft is as it was");

    // The valid change alone is taken and saved by OK.
    let mut edited = values;
    edited["performance"]["cacheLevels"] = json!(levels);
    assert_eq!(call(&mut app, &ctx, "ui.dialog.set", json!({"dialog": id, "field": "values", "value": edited}))["ok"], true);
    let r = call(&mut app, &ctx, "ui.dialog.confirm", json!({"dialog": id}));
    assert_eq!(r["ok"], true, "{r}");
    assert!(window(&mut app, &ctx).is_none(), "OK closed the window");
    assert_eq!(app.session.prefs().performance.cache_levels, levels);
}

#[test]
fn confirm_with_a_refused_write_fails_and_keeps_the_window_open() {
    let services = crate::Services {
        automation_command: Some(Box::new(|id, _| {
            if id == "prefs.set" { Err(photocraft_engine::EngineError::Other("preference changes denied".into())) } else { Ok(()) }
        })),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    let ctx = app.ctx().clone();
    let before = app.session.prefs().to_json();
    let (id, mut values) = open(&mut app, &ctx, "interface");
    values["interface"]["uiScale"] = json!(if values["interface"]["uiScale"] == "200" { "100" } else { "200" });
    assert_eq!(call(&mut app, &ctx, "ui.dialog.set", json!({"dialog": id, "field": "values", "value": values}))["ok"], true);
    let r = call(&mut app, &ctx, "ui.dialog.confirm", json!({"dialog": id}));
    assert_eq!(r["ok"], false, "an OK that saved nothing is no success: {r}");
    assert_eq!(r["error"], "preference changes denied");
    assert_eq!(app.session.prefs().to_json(), before);
    assert!(window(&mut app, &ctx).is_some(), "the window stays open with the change");
}

#[test]
fn set_keeps_the_last_enabled_scratch_disk_enabled() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    let (id, values) = open(&mut app, &ctx, "scratchDisks");
    let disks = values["scratchDisks"]["disks"].as_array().cloned().unwrap_or_default();
    assert_eq!(disks.iter().filter(|d| d["enabled"] == true).count(), 1, "one disk enabled to start with: {disks:?}");
    let untick = |disks: &mut Vec<Value>| disks.iter_mut().for_each(|d| d["enabled"] = json!(false));

    let mut edited = values.clone();
    let mut none = disks.clone();
    untick(&mut none);
    edited["scratchDisks"]["disks"] = json!(none);
    let r = call(&mut app, &ctx, "ui.dialog.set", json!({"dialog": id, "field": "values", "value": edited}));
    assert_eq!(r["ok"], false, "{r}");
    let shown = window(&mut app, &ctx).expect("the window stays open");
    assert_eq!(shown["fields"]["values"]["scratchDisks"], values["scratchDisks"], "the draft is as it was");

    // With another disk enabled, the first one may be unticked, and OK saves it.
    let mut other = disks;
    untick(&mut other);
    other.push(json!({"path": "scratch-b", "enabled": true}));
    let mut edited = values;
    edited["scratchDisks"]["disks"] = json!(other);
    assert_eq!(call(&mut app, &ctx, "ui.dialog.set", json!({"dialog": id, "field": "values", "value": edited}))["ok"], true);
    assert_eq!(call(&mut app, &ctx, "ui.dialog.confirm", json!({"dialog": id}))["ok"], true);
    let saved: Vec<bool> = app.session.prefs().scratch_disks.disks.iter().map(|d| d.enabled).collect();
    assert_eq!(saved, [false, true]);
}
