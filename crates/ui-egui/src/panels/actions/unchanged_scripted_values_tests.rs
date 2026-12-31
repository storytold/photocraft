//! #26563: a scripted Shadows/Highlights value past its row's range survives an untouched OK when a smart filter is
//! edited, a step plays with its dialog on and Record Again opens a step. A changed row, or Reset, sends its own value.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use photocraft_doc::{LayerContent, SmartObject};
use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::testing::{confirm, show};

const SH: &str = "image.adjustments.shadowsHighlights";

/// Every row that can hold a recorded value past its range, each past it.
fn scripted() -> Value {
    json!({"shadowAmount": 100, "color": -300, "midtone": 300, "blackClip": 70, "whiteClip": -3})
}

const PAST: [&str; 4] = ["color", "midtone", "blackClip", "whiteClip"];

/// A 32 x 16 document with a dark red left half and a grey right half on a layer of its own.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 32, "height": 16, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    for (x, color) in [(0, "#3c1414"), (16, "#909090")] {
        app.run("select.rect", json!({"x": x, "y": 0, "width": 16, "height": 16})).unwrap();
        app.run("edit.fill", json!({"color": color})).unwrap();
    }
    app.run("select.deselect", json!({})).unwrap();
    app
}

fn pixels(app: &PhotocraftApp) -> Vec<[f32; 4]> {
    photocraft_compose::flatten(&app.session.active().unwrap().doc).into_px()
}

/// The dialog's frames, as many as it takes to fill and draw its rows.
fn draw(app: &mut PhotocraftApp) {
    for _ in 0..3 {
        show(app);
    }
}

fn top(app: &PhotocraftApp) -> DialogId {
    app.framework.dialogs.stack().top().expect("an editor is open")
}

/// What the preview and OK of dialog `id` send.
fn sent(app: &PhotocraftApp, id: DialogId) -> Value {
    let dialog = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog");
    crate::filter_dialog::command_params(SH, dialog.fields())
}

fn assert_keeps(params: &Value, recorded: &Value, keys: &[&str]) {
    for key in keys {
        assert_eq!(params[key].as_f64(), recorded[key].as_f64(), "{key} of {params}");
    }
}

fn set(app: &mut PhotocraftApp, id: DialogId, field: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, field, value).unwrap();
    draw(app);
}

/// The smart object of the active layer and its filter's recorded params.
fn smart(app: &PhotocraftApp) -> (u64, SmartObject, Value) {
    let st = app.session.active().unwrap();
    let id = st.active_layer.unwrap();
    let LayerContent::Smart(sm) = &st.doc.layer(id).unwrap().content else { panic!("a smart object") };
    (id.0, sm.clone(), sm.smart_filters[0].params.clone())
}

fn open_filter(app: &mut PhotocraftApp) -> DialogId {
    let (layer, sm, _) = smart(app);
    let ctx = app.ctx().clone();
    crate::smart_ui::open_editor(app, &ctx, layer, &sm, 0);
    draw(app);
    top(app)
}

#[test]
fn an_untouched_smart_filter_editor_keeps_the_scripted_values() {
    let mut app = app();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run(SH, scripted()).unwrap();
    let rendered = pixels(&app);

    // The compact form hides all four rows; the expanded one draws them.
    for expanded in [false, true] {
        let id = open_filter(&mut app);
        if expanded {
            set(&mut app, id, crate::dialogs::shadows_highlights_dialog::SHOW_MORE, json!(true));
        }
        assert_keeps(&sent(&app, id), &scripted(), &PAST);
        confirm(&mut app, id).unwrap();
        draw(&mut app);
        assert_keeps(&smart(&app).2, &scripted(), &PAST);
        assert_eq!(pixels(&app), rendered, "expanded: {expanded}");
    }
}

#[test]
fn a_changed_row_or_reset_sends_its_own_value() {
    let mut app = app();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run(SH, scripted()).unwrap();

    let id = open_filter(&mut app);
    set(&mut app, id, crate::dialogs::shadows_highlights_dialog::SHOW_MORE, json!(true));
    // Changed and changed back: the row's value, not the recorded one.
    set(&mut app, id, "color", json!(-50));
    set(&mut app, id, "color", json!(-100));
    set(&mut app, id, "blackClip", json!(20));
    let params = sent(&app, id);
    assert_eq!(params["color"].as_f64(), Some(-100.0), "{params}");
    assert_eq!(params["blackClip"].as_f64(), Some(20.0), "{params}");
    assert_keeps(&params, &scripted(), &["midtone", "whiteClip"]);

    let ctx = app.ctx().clone();
    assert!(app.framework.dialogs.reset_by_id(&ctx, id));
    draw(&mut app);
    let params = sent(&app, id);
    for key in PAST {
        assert!(params[key].as_f64().is_some_and(|v| (-100.0..=50.0).contains(&v) && v != -100.0 && v != 50.0), "{key} of {params}");
    }
}

#[test]
fn a_played_step_with_its_dialog_on_keeps_the_scripted_values() {
    let mut direct = app();
    direct.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    direct.run(SH, scripted()).unwrap();

    let mut app = app();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let mut action = Action::new("Wide", vec![ActionStep::new(SH, scripted())]);
    action.dialogs.insert(0);
    app.session.actions_mut().list.push(action).unwrap();
    let played = app.run("actions.play", json!({"action": "Wide"})).unwrap();
    assert!(played["paused"]["dialog"].is_u64(), "{played}");
    draw(&mut app);
    let id = top(&app);
    assert_keeps(&sent(&app, id), &scripted(), &PAST);
    confirm(&mut app, id).unwrap();
    draw(&mut app);
    assert_keeps(&smart(&app).2, &scripted(), &PAST);
    assert_eq!(pixels(&app), pixels(&direct), "the played step matches the direct command");
}

#[test]
fn record_again_keeps_the_scripted_values_until_a_row_changes() {
    for changed in [false, true] {
        let mut app = app();
        app.session.actions_mut().list.push(Action::new("Wide", vec![ActionStep::new(SH, scripted())])).unwrap();
        let revision = app.session.actions().list.revision();
        crate::panels::actions::record_again::open(&mut app, 0, 0).unwrap();
        assert_eq!(app.session.actions().list.revision(), revision);
        draw(&mut app);
        let id = top(&app);
        if changed {
            set(&mut app, id, "midtone", json!(25));
        }
        confirm(&mut app, id).unwrap();
        draw(&mut app);
        let stored = app.session.actions().list.action(0).unwrap().steps[0].params.clone();
        if changed {
            assert_eq!(stored["midtone"].as_f64(), Some(25.0), "{stored}");
            assert_keeps(&stored, &scripted(), &["color", "blackClip", "whiteClip"]);
        } else {
            assert_keeps(&stored, &scripted(), &PAST);
        }
    }
}
