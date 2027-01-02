//! #29830: when OK in Select › Modify › Feather leaves no pixel more than half selected, show the
//! existing visibility warning after the dialog closes, keep the selection and its History step, and
//! let `select.modify.feather` report `noPixelsAbove50Percent` without modal UI for scripts/actions.

use craft::ui::dialog::{HostedAlert, StackDialog, StandardPrompt};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::new_layer_ui::testing::{set, top};

const FEATHER: &str = "select.modify.feather";
const MESSAGE: &str = "No pixels are more than 50% selected. The selection edges will not be visible.";

fn app_with_rect(w: i32, h: i32, x: i32, y: i32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300, "mode": "grayscale", "depth": 8, "background": "white"})).unwrap();
    app.run("select.rect", json!({"x": x, "y": y, "width": w, "height": h})).unwrap();
    app
}

fn harness_with_rect(w: i32, h: i32, x: i32, y: i32) -> Harness<'static, Box<PhotocraftApp>> {
    let mut harness = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300, "mode": "grayscale", "depth": 8, "background": "white"})).unwrap();
        app.run("select.rect", json!({"x": x, "y": y, "width": w, "height": h})).unwrap();
        app
    });
    harness.run_steps(3);
    harness
}

fn max_level(app: &PhotocraftApp) -> u8 {
    let doc = &app.session.active().unwrap().doc;
    let sel = doc.selection.as_ref().expect("selection kept");
    sel.read_region(doc.bounds()).into_iter().map(|v| (v * 255.0).round() as u8).max().unwrap_or(0)
}

#[test]
fn feather_dialog_warns_when_no_pixel_is_above_half_and_keeps_selection_and_memory() {
    let mut h = harness_with_rect(10, 10, 195, 145);
    let ctx = h.ctx.clone();
    let before = h.state().session.active().unwrap().history.past_len();

    crate::menus::invoke(h.state_mut(), &ctx, FEATHER, json!({})).unwrap();
    h.run_steps(3);
    let id = top(h.state());
    set(h.state_mut(), id, "radius", json!(20.0)).unwrap();
    set(h.state_mut(), id, "applyAtCanvasBounds", json!(true)).unwrap();
    h.run_steps(2);
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(4);

    assert!(!h.state().framework.dialogs.is_open::<HostedParamDialog>(), "Feather dialog closed before alert");
    let alert = h.state().framework.dialogs.get::<HostedAlert>().expect("warning alert opened");
    let msg = alert.json_fields().and_then(|f| f.get("message").and_then(Value::as_str).map(str::to_owned));
    assert_eq!(msg.as_deref(), Some(MESSAGE));
    assert!(h.state().framework.dialogs.get::<StandardPrompt>().is_none(), "plain OK-only alert");
    assert!(h.query_all_by_role_and_label(Role::Button, "OK").next().is_some());

    let st = h.state().session.active().unwrap();
    assert_eq!(st.history.past_len(), before + 1);
    assert_eq!(st.history.undo_label(), Some("Feather"));
    let max = max_level(h.state());
    assert!((1..128).contains(&max), "expected weak nonempty selection, got max {max}");

    // Dismiss the warning and reopen Feather: remembered radius & checkbox remain.
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(3);
    crate::menus::invoke(h.state_mut(), &ctx, FEATHER, json!({})).unwrap();
    h.run_steps(3);
    let reopened = top(h.state());
    let fields = crate::new_layer_ui::testing::fields(h.state(), reopened);
    assert_eq!(fields.number("radius"), Some(20.0));
    assert_eq!(fields.bool("applyAtCanvasBounds"), Some(true));
}

#[test]
fn feather_dialog_stays_silent_when_selection_reaches_half() {
    let mut app = app_with_rect(100, 100, 150, 100);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, FEATHER, json!({})).unwrap();
    crate::dialogs::testing::show(&mut app);
    let id = top(&app);
    set(&mut app, id, "radius", json!(10.0)).unwrap();
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    crate::dialogs::testing::show(&mut app);

    assert!(app.framework.dialogs.get::<HostedAlert>().is_none(), "no warning when >= 128");
    assert!(max_level(&app) >= 128);
}

#[test]
fn feather_command_and_action_playback_report_without_modal_warning() {
    // Scripted weak feather: reports noPixelsAbove50Percent without modal UI.
    let mut app = app_with_rect(10, 10, 195, 145);
    let reply = app.run(FEATHER, json!({"radius": 20.0})).unwrap();
    assert_eq!(reply["selected"], json!(true));
    assert_eq!(reply["noPixelsAbove50Percent"], json!(true));
    assert!(app.framework.dialogs.get::<HostedAlert>().is_none());

    // Scripted strong feather: omits noPixelsAbove50Percent.
    let mut strong = app_with_rect(100, 100, 150, 100);
    let reply = strong.run(FEATHER, json!({"radius": 10.0})).unwrap();
    assert_eq!(reply["selected"], json!(true));
    assert!(reply.get("noPixelsAbove50Percent").is_none());

    // Action playback opening the Feather dialog (`token.is_some()`) stays silent too.
    let mut played = app_with_rect(10, 10, 195, 145);
    let mut action = Action::new("Weak Feather", vec![ActionStep::new(FEATHER, json!({"radius": 20.0}))]);
    action.dialogs.insert(0);
    played.session.actions_mut().list.push(action).unwrap();
    played.run("actions.play", json!({"action": "Weak Feather"})).unwrap();
    crate::dialogs::testing::show(&mut played);
    let id = top(&played);
    crate::dialogs::testing::confirm(&mut played, id).unwrap();
    crate::dialogs::testing::show(&mut played);
    assert!(played.framework.dialogs.get::<HostedAlert>().is_none(), "playing action dialog stays silent");

    // Other Select > Modify operations keep today's behaviour.
    for (cmd, radius) in [("select.modify.border", 2.0), ("select.modify.smooth", 2.0), ("select.modify.expand", 2.0), ("select.modify.contract", 2.0)] {
        let mut other = app_with_rect(10, 10, 195, 145);
        let reply = other.run(cmd, json!({"radius": radius})).unwrap();
        assert!(reply.get("noPixelsAbove50Percent").is_none(), "{cmd}: {reply}");
    }
}
