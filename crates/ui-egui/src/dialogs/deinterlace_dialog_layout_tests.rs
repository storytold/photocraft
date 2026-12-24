//! #28002: Filter › Video › De-Interlace shows its two choices as two radio groups, all four options at once.

use craft::ui::dialog::DialogId;
use egui::accesskit::{Role, Toggled};
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::new_layer_ui::testing::{fields, set, top};

type H = Harness<'static, Box<PhotocraftApp>>;

const COMMAND: &str = "filter.video.deInterlace";
const LABELS: [&str; 4] = ["Odd Lines", "Even Lines", "Duplication", "Interpolation"];

/// The whole app on a small document.
fn app() -> H {
    let mut h = Harness::builder().with_size(vec2(1600.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
        app
    });
    h.run_steps(3);
    h
}

fn open(h: &mut H) -> DialogId {
    crate::dialogs::filter_dialog::open(h.state_mut(), COMMAND).unwrap();
    let id = top(h.state());
    h.run_steps(4);
    id
}

fn click(h: &mut H, role: Role, label: &str) {
    h.get_by_role_and_label(role, label).click();
    h.run_steps(3);
}

fn selected(h: &H) -> Vec<&'static str> {
    LABELS.into_iter().filter(|label| h.get_by_role_and_label(Role::RadioButton, label).accesskit_node().toggled() == Some(Toggled::True)).collect()
}

fn choices(h: &H, id: DialogId) -> (Option<String>, Option<String>) {
    let fields = fields(h.state(), id);
    (fields.text("eliminate").map(str::to_owned), fields.text("createBy").map(str::to_owned))
}

fn pair(eliminate: &str, create_by: &str) -> (Option<String>, Option<String>) {
    (Some(eliminate.to_owned()), Some(create_by.to_owned()))
}

#[test]
fn all_four_choices_show_in_two_named_groups() {
    let mut h = app();
    let id = open(&mut h);
    let tops = LABELS.map(|label| h.get_by_role_and_label(Role::RadioButton, label).rect().top());
    assert!(tops.windows(2).all(|w| w[0] < w[1]), "odd, even, duplication, interpolation from the top: {tops:?}");
    for group in ["Eliminate", "Create New Fields By"] {
        h.get_by_role_and_label(Role::RadioGroup, group);
    }
    assert_eq!(selected(&h), ["Odd Lines", "Interpolation"]);
    assert_eq!(choices(&h, id), pair("oddFields", "interpolation"));
}

#[test]
fn choices_are_remembered_after_ok_and_not_after_cancel() {
    let mut h = app();
    open(&mut h);
    click(&mut h, Role::RadioButton, "Even Lines");
    click(&mut h, Role::RadioButton, "Duplication");
    click(&mut h, Role::Button, "OK");

    let id = open(&mut h);
    assert_eq!(choices(&h, id), pair("evenFields", "duplication"));
    set(h.state_mut(), id, "eliminate", json!("oddFields")).unwrap();
    set(h.state_mut(), id, "createBy", json!("interpolation")).unwrap();
    h.run_steps(2);
    assert_eq!(selected(&h), ["Odd Lines", "Interpolation"]);
    click(&mut h, Role::Button, "Cancel");

    open(&mut h);
    assert_eq!(selected(&h), ["Even Lines", "Duplication"]);
}

#[test]
fn a_smart_filter_opens_with_its_own_choices() {
    let mut h = app();
    let app = h.state_mut();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#bf8040"})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let params: Value = json!({"eliminate": "evenFields", "createBy": "duplication"});
    app.run(COMMAND, params).unwrap();
    let state = app.session.active().unwrap();
    let layer = state.active_layer.unwrap();
    let photocraft_doc::LayerContent::Smart(smart) = &state.doc.layer(layer).unwrap().content else { panic!("not a smart object") };
    let smart = smart.clone();
    let ctx = app.ctx().clone();
    crate::smart_ui::open_editor(app, &ctx, layer.0, &smart, 0);
    h.run_steps(4);
    assert_eq!(selected(&h), ["Even Lines", "Duplication"]);
}
