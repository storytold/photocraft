//! #12502: Grid › Custom… in the Warp options bar opens Custom Grid Size (Columns 3, Rows 3, whole
//! numbers 1…50). OK builds an even columns × rows grid over the warp as one step of the session and
//! the Grid menu then reads Custom; Cancel changes nothing; a value typed past the range takes the
//! closest end with the reference's alert. Driven through the window: the Grid menu is clicked, the
//! dialog's fields typed into.

use craft::imaging::ui::warp::WarpGridChoice;
use craft::ui::dialog::{DialogId, HostedAlert, StackDialog};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::{CUSTOM_GRID, warp_values};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const RANGE_ALERT: &str = "An integer between 1 and 50 is required. Closest value inserted.";

/// The options bar and the dialogs over a 400 × 300 document with a filled pixel layer, Warp open on it.
fn warping() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#c03020"})).unwrap();
    let mut h = Harness::builder().with_size(egui::vec2(2400.0, 900.0)).with_step_dt(1.0 / 60.0).with_context(app.ctx().clone()).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            crate::panels::options_bar(app, ui);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.transform.warp", json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.transform.as_ref().and_then(|t| t.session.warp()).is_some(), "Warp is open");
    h
}

/// The (columns, rows) of the warp being edited.
fn grid(h: &H) -> (usize, usize) {
    let w = h.state().ui.transform.as_ref().and_then(|t| t.session.warp()).expect("still warping");
    (w.mesh.us.len() - 1, w.mesh.vs.len() - 1)
}

fn reads(h: &H) -> WarpGridChoice {
    warp_values(h.state().ui.transform.as_ref().and_then(|t| t.session.warp()).expect("still warping")).grid
}

/// Picks Custom… from the options bar's Grid menu with the mouse and returns the dialog it opened.
fn pick_custom(h: &mut H) -> DialogId {
    h.get_by_role_and_label(Role::ComboBox, "Grid").click();
    h.run_steps(3);
    h.get_by_label("Custom…").click();
    h.run_steps(4);
    let open = h.state().framework.dialogs.open_dialogs();
    let dialog = open.iter().find(|d| d.key.as_deref() == Some(CUSTOM_GRID)).unwrap_or_else(|| panic!("Custom… opens Custom Grid Size: {open:?}"));
    dialog.id
}

fn field(h: &H, id: DialogId, key: &str) -> Option<f64> {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id)?.fields().number(key)
}

fn set(h: &mut H, id: DialogId, key: &str, value: Value) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).unwrap_or_else(|e| panic!("{key}: {e}"));
    h.run_steps(3);
}

/// The messages of the open alerts.
fn alerts(h: &H) -> Vec<String> {
    let dialogs = &h.state().framework.dialogs;
    dialogs
        .open_dialogs()
        .into_iter()
        .filter_map(|d| dialogs.get_by_id::<HostedAlert>(d.id)?.json_fields()?.get("message").and_then(Value::as_str).map(str::to_owned))
        .collect()
}

/// Types `text` over the number field `label` and leaves it with Tab, as a person would.
fn type_in(h: &mut H, label: &str, text: &str) {
    let named = |n: &egui_kittest::Node<'_>| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label);
    h.query_all_by_role(Role::SpinButton).find(named).unwrap_or_else(|| panic!("a {label} field")).click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
}

#[test]
fn custom_opens_the_dialog_at_three_by_three_and_ok_builds_four_by_two_as_one_step() {
    let mut h = warping();
    assert_eq!(grid(&h), (1, 1), "Warp opens on the default grid");
    let id = pick_custom(&mut h);
    assert_eq!((field(&h, id, "columns"), field(&h, id, "rows")), (Some(3.0), Some(3.0)), "the dialog opens at 3 × 3");
    assert_eq!(grid(&h), (1, 1), "opening the dialog changes nothing yet");
    set(&mut h, id, "columns", json!(4));
    set(&mut h, id, "rows", json!(2));
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    assert!(h.state().framework.dialogs.open_dialogs().is_empty(), "OK closes the dialog");
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
    assert_eq!(grid(&h), (4, 2), "four columns, two rows");
    let w = h.state().ui.transform.as_ref().and_then(|t| t.session.warp()).unwrap();
    assert_eq!(w.mesh.us, [0.0, 0.25, 0.5, 0.75, 1.0], "even columns");
    assert_eq!(w.mesh.vs, [0.0, 0.5, 1.0], "even rows");
    assert_eq!(reads(&h), WarpGridChoice::Custom, "the Grid menu reads Custom");
    // One step of the session: a single undo is back on the default grid.
    assert!(h.state_mut().ui.transform.as_mut().unwrap().session.undo());
    assert_eq!(grid(&h), (1, 1), "one undo takes the whole grid change back");
}

#[test]
fn cancel_changes_nothing() {
    let mut h = warping();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.transform.warpGrid", json!({"size": 3})).unwrap();
    h.run_steps(2);
    let before = h.state().ui.transform.as_ref().and_then(|t| t.session.warp()).unwrap().mesh.clone();
    let id = pick_custom(&mut h);
    set(&mut h, id, "columns", json!(7));
    set(&mut h, id, "rows", json!(2));
    h.state_mut().framework.dialogs.cancel_by_id(&ctx, id);
    h.run_steps(4);
    assert!(h.state().framework.dialogs.open_dialogs().is_empty(), "Cancel closes the dialog");
    assert_eq!(h.state().ui.transform.as_ref().and_then(|t| t.session.warp()).unwrap().mesh, before, "the 3 × 3 grid stays");
    assert_eq!(reads(&h), WarpGridChoice::Three);
}

#[test]
fn a_value_past_the_range_takes_the_closest_end_with_the_alert() {
    for (label, key, typed, kept, built) in [("Columns", "columns", "0", 1.0, (1, 3)), ("Rows", "rows", "99", 50.0, (3, 50))] {
        let mut h = warping();
        let id = pick_custom(&mut h);
        type_in(&mut h, label, typed);
        assert_eq!(alerts(&h), [RANGE_ALERT], "{label} {typed}");
        let alert = h.get_by_role(Role::AlertDialog);
        assert!(alert.accesskit_node().label().is_some_and(|l| l.contains("Custom Grid Size")), "{label} {typed}: the alert carries the dialog's name");
        assert_eq!(field(&h, id, key), Some(kept), "{label} {typed} takes the closest end");
        assert_eq!(grid(&h), (1, 1), "{label} {typed}: the warp waits for OK");
        alert.get_by_label("OK").click();
        h.run_steps(4);
        assert!(alerts(&h).is_empty(), "{label} {typed}: OK closes the alert");
        let ctx = h.ctx.clone();
        crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
        h.run_steps(4);
        assert_eq!(grid(&h), built, "{label} {typed}: OK builds the grid with the inserted value");
    }
}
