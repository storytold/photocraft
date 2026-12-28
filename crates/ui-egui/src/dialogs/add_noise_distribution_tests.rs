//! #27292: Filter > Noise > Add Noise shows Distribution as a titled radio group, Uniform then Gaussian, between Amount
//! and Monochromatic, as in the reference application. The `distribution` values stay.

use craft::ui::dialog::DialogId;
use egui::accesskit::{Role, Toggled};
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::new_layer_ui::testing::{fields, top};

type H = Harness<'static, Box<PhotocraftApp>>;

const COMMAND: &str = "filter.noise.addNoise";
const LABELS: [&str; 2] = ["Uniform", "Gaussian"];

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

fn distribution(h: &H, id: DialogId) -> Option<String> {
    fields(h.state(), id).text("distribution").map(str::to_owned)
}

/// The distribution the canvas preview of the open dialog runs, when it shows a result.
fn previewed(h: &mut H) -> Option<String> {
    let app = h.state_mut();
    let ctx = app.ctx().clone();
    crate::canvas::ensure_filter_preview(app, 0, &ctx);
    let preview = app.filter_preview.as_ref()?;
    preview.result.as_ref()?;
    assert_eq!(preview.key.command, COMMAND);
    preview.key.params.get("distribution").and_then(Value::as_str).map(str::to_owned)
}

#[test]
fn distribution_is_a_titled_radio_group_between_amount_and_monochromatic() {
    let mut h = app();
    let id = open(&mut h);
    let top_of = |role: Role, label: &str| h.get_by_role_and_label(role, label).rect().top();
    let (amount, uniform, gaussian, mono) = (
        top_of(Role::SpinButton, "Amount"),
        top_of(Role::RadioButton, "Uniform"),
        top_of(Role::RadioButton, "Gaussian"),
        top_of(Role::CheckBox, "Monochromatic"),
    );
    assert!(amount < uniform && uniform < gaussian && gaussian < mono, "Amount, Uniform, Gaussian, Monochromatic: {amount} {uniform} {gaussian} {mono}");
    h.get_by_role_and_label(Role::RadioGroup, "Distribution");
    assert!(h.query_by_role_and_label(Role::ComboBox, "Distribution").is_none(), "no dropdown");
    assert_eq!(selected(&h), ["Uniform"], "nothing remembered: Uniform");
    assert_eq!(distribution(&h, id).as_deref(), Some("uniform"), "the command value stays");
}

#[test]
fn the_choice_is_remembered_after_ok_and_not_after_cancel() {
    let mut h = app();
    let id = open(&mut h);
    click(&mut h, Role::RadioButton, "Gaussian");
    assert_eq!(distribution(&h, id).as_deref(), Some("gaussian"));
    assert_eq!(previewed(&mut h).as_deref(), Some("gaussian"), "the preview follows Gaussian");
    click(&mut h, Role::RadioButton, "Uniform");
    assert_eq!(distribution(&h, id).as_deref(), Some("uniform"));
    assert_eq!(previewed(&mut h).as_deref(), Some("uniform"), "the preview follows Uniform again");
    click(&mut h, Role::RadioButton, "Gaussian");
    assert_eq!(previewed(&mut h).as_deref(), Some("gaussian"));
    let steps = h.state().session.active().unwrap().history.past_len();
    click(&mut h, Role::Button, "OK");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps + 1, "OK applies the filter");

    open(&mut h);
    assert_eq!(selected(&h), ["Gaussian"], "remembered after OK");
    click(&mut h, Role::RadioButton, "Uniform");
    click(&mut h, Role::Button, "Cancel");
    open(&mut h);
    assert_eq!(selected(&h), ["Gaussian"], "not after Cancel");
}

#[test]
fn a_smart_filter_opens_with_its_own_distribution() {
    let mut h = app();
    let app = h.state_mut();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#bf8040"})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let params: Value = json!({"amount": 10, "distribution": "gaussian"});
    app.run(COMMAND, params).unwrap();
    let state = app.session.active().unwrap();
    let layer = state.active_layer.unwrap();
    let photocraft_doc::LayerContent::Smart(smart) = &state.doc.layer(layer).unwrap().content else { panic!("not a smart object") };
    let smart = smart.clone();
    let ctx = app.ctx().clone();
    crate::smart_ui::open_editor(app, &ctx, layer.0, &smart, 0);
    h.run_steps(4);
    assert_eq!(selected(&h), ["Gaussian"]);
}
