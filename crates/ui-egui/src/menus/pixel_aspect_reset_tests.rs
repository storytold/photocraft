// View › Pixel Aspect Ratio › Reset Pixel Aspect Ratios…: OK clears the saved ratios, Append keeps those no factory
// entry gives, Cancel changes nothing; no answer touches the active ratio or the history. Included by the `tests`
// module of `workspace_ui`.

use craft::automation::{ControlRequest, Reply};
use craft::ui::dialog::{DialogId, StackDialog, StandardPrompt};
use serde_json::{Value, json};

use super::{CUSTOM_PAR, RESET_PAR, checked};
use crate::PhotocraftApp;

fn app_with_document() -> (Box<PhotocraftApp>, egui::Context) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.sync_views();
    (app, ctx)
}

/// Saves each `(name, ratio)`; the last one saved is the active ratio.
fn save(app: &mut PhotocraftApp, ctx: &egui::Context, pars: &[(&str, f64)]) {
    for (name, ratio) in pars {
        crate::menus::invoke(app, ctx, CUSTOM_PAR, json!({"name": name, "ratio": ratio})).unwrap();
    }
}

/// The names the user gave, a renamed factory entry's included.
fn names(app: &PhotocraftApp) -> Vec<String> {
    let shell = &app.ui.shell;
    shell.renamed_pars.values().chain(shell.custom_pars.iter().map(|c| &c.name)).cloned().collect()
}

fn active_ratio(app: &PhotocraftApp) -> f32 {
    crate::view_cmds::pixel_aspect_ratio(&app.ui.view.pixel_aspect)
}

fn history(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn prompt(app: &PhotocraftApp) -> Option<DialogId> {
    app.framework.dialogs.get::<StandardPrompt>().map(StackDialog::id)
}

/// Chooses Reset Pixel Aspect Ratios… from the menu and returns its question.
fn ask(app: &mut PhotocraftApp, ctx: &egui::Context) -> DialogId {
    crate::menus::invoke(app, ctx, RESET_PAR, json!({})).unwrap();
    prompt(app).expect("the question is open")
}

fn enabled(app: &PhotocraftApp) -> bool {
    let rows = crate::menus::menu_rows(app);
    crate::menus::row(&rows, RESET_PAR).expect("the item is in the menu").enabled
}

fn call(app: &mut PhotocraftApp, ctx: &egui::Context, method: &str, params: Value) -> Value {
    let (req, _rx) = ControlRequest::new(method, params);
    match crate::control::handle(app, ctx, &req) {
        Reply::Done(v) => v,
        _ => panic!("{method}: expected an immediate reply"),
    }
}

#[test]
fn ok_clears_the_saved_ratios_and_keeps_the_active_one() {
    let (mut app, ctx) = app_with_document();
    save(&mut app, &ctx, &[("Cinema", 1.25), ("Three", 3.0)]);
    let (ratio, past) = (active_ratio(&app), history(&app));
    let id = ask(&mut app, &ctx);
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert!(prompt(&app).is_none());
    assert!(names(&app).is_empty(), "{:?}", names(&app));
    assert_eq!(active_ratio(&app), ratio, "the document keeps its ratio");
    assert_eq!(checked(&app, CUSTOM_PAR), Some(true), "no entry matches it, so Custom holds the check");
    assert_eq!(history(&app), past, "no history state");
}

#[test]
fn append_keeps_the_saved_ratios_no_factory_entry_gives_in_their_order() {
    let (mut app, ctx) = app_with_document();
    save(&mut app, &ctx, &[("Untitled (2)", 2.0), ("Cinema", 1.25), ("Typed NTSC", 0.9091), ("Three", 3.0)]);
    let (ratio, past) = (active_ratio(&app), history(&app));
    let id = ask(&mut app, &ctx);
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!("alternate")).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(names(&app), ["Cinema", "Three"]);
    assert_eq!(active_ratio(&app), ratio);
    assert_eq!(history(&app), past);
    // A list with nothing a factory entry gives stays as it is.
    let id = ask(&mut app, &ctx);
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!("alternate")).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(names(&app), ["Cinema", "Three"]);
}

#[test]
fn cancel_and_escape_change_nothing() {
    let (mut app, ctx) = app_with_document();
    save(&mut app, &ctx, &[("Untitled (2)", 2.0), ("Three", 3.0)]);
    let before = (names(&app), app.ui.view.pixel_aspect.clone(), history(&app));
    let id = ask(&mut app, &ctx);
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    assert!(prompt(&app).is_none());
    assert_eq!((names(&app), app.ui.view.pixel_aspect.clone(), history(&app)), before);
    // Escape gives the Cancel button's answer.
    let id = ask(&mut app, &ctx);
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!("cancel")).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert!(prompt(&app).is_none());
    assert_eq!((names(&app), app.ui.view.pixel_aspect.clone(), history(&app)), before);
}

#[test]
fn greyed_without_a_document_and_live_with_one_even_with_nothing_saved() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    assert!(!enabled(&app));
    assert!(crate::menus::invoke(&mut app, &ctx, RESET_PAR, json!({})).is_err());
    assert!(prompt(&app).is_none());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.sync_views();
    assert!(app.ui.shell.custom_pars.is_empty());
    assert!(enabled(&app));
    ask(&mut app, &ctx);
}

#[test]
fn the_question_is_driven_over_the_control_channel() {
    let (mut app, ctx) = app_with_document();
    save(&mut app, &ctx, &[("Untitled (2)", 2.0), ("Three", 3.0)]);
    assert_eq!(call(&mut app, &ctx, "ui.menu.invoke", json!({"id": RESET_PAR}))["ok"], true);
    let listed = call(&mut app, &ctx, "ui.inspect", json!({}))["result"]["dialogs"].as_array().cloned().unwrap_or_default();
    let id = listed.last().expect("the question is listed")["id"].clone();
    assert_eq!(id.as_str(), Some(prompt(&app).unwrap().value().to_string().as_str()));
    assert_eq!(call(&mut app, &ctx, "ui.dialog.set", json!({"dialog": id, "field": "choice", "value": "alternate"}))["ok"], true);
    assert_eq!(call(&mut app, &ctx, "ui.dialog.confirm", json!({"dialog": id}))["ok"], true);
    assert_eq!(names(&app), ["Three"]);
    assert_eq!(call(&mut app, &ctx, "ui.menu.invoke", json!({"id": RESET_PAR}))["ok"], true);
    let id = prompt(&app).unwrap().value().to_string();
    assert_eq!(call(&mut app, &ctx, "ui.dialog.cancel", json!({"dialog": id}))["ok"], true);
    assert_eq!(names(&app), ["Three"]);
    assert_eq!(call(&mut app, &ctx, "ui.menu.invoke", json!({"id": RESET_PAR}))["ok"], true);
    let id = prompt(&app).unwrap().value().to_string();
    assert_eq!(call(&mut app, &ctx, "ui.dialog.confirm", json!({"dialog": id}))["ok"], true);
    assert!(names(&app).is_empty());
}

#[test]
fn a_mode_resets_at_once_and_bad_params_are_refused() {
    let (mut app, ctx) = app_with_document();
    save(&mut app, &ctx, &[("Untitled (2)", 2.0), ("Three", 3.0)]);
    let (ratio, past) = (active_ratio(&app), history(&app));
    for bad in [json!({"mode": "x"}), json!({"mode": 1}), json!({"bogus": true}), json!({"mode": "append", "bogus": 1}), json!([1])] {
        assert!(crate::menus::invoke(&mut app, &ctx, RESET_PAR, bad.clone()).is_err(), "{bad}");
        assert!(prompt(&app).is_none(), "{bad} opens nothing");
    }
    assert_eq!(names(&app), ["Untitled (2)", "Three"]);
    crate::menus::invoke(&mut app, &ctx, RESET_PAR, json!({"mode": "append"})).unwrap();
    assert_eq!(names(&app), ["Three"]);
    crate::menus::invoke(&mut app, &ctx, RESET_PAR, json!({"mode": "replace"})).unwrap();
    assert!(names(&app).is_empty());
    assert_eq!((active_ratio(&app), history(&app)), (ratio, past));
    // A second question waits for the open one.
    ask(&mut app, &ctx);
    assert!(crate::menus::invoke(&mut app, &ctx, RESET_PAR, json!({})).is_err());
}
