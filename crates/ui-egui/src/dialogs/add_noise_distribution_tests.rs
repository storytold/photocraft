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

/// The app's dialogs over a small document, without the rest of the window.
fn app() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(1600.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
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

#[test]
fn amount_sends_the_hundredths_shown_after_typing_and_sliding() {
    let mut h = app();
    h.state_mut().use_en_us_number_region_in_raw_ui();
    let id = open(&mut h);
    let shown = |h: &H| {
        let text = h.get_by_role_and_label(Role::SpinButton, "Amount").accesskit_node().value().unwrap();
        text.trim_end_matches('%').trim().parse::<f64>().unwrap()
    };
    let sent = |h: &H| super::filter_dialog::command_params(COMMAND, fields(h.state(), id))["amount"].as_f64().unwrap();
    assert_eq!(shown(&h), 12.5);
    for (typed, expected) in [("2.5", 2.5), ("2.555", 2.56), ("0.1", 0.1), ("400", 400.0)] {
        click(&mut h, Role::SpinButton, "Amount");
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.event(egui::Event::Text(typed.into()));
        h.run_steps(2);
        h.key_press(egui::Key::Tab);
        h.run_steps(3);
        assert_eq!((shown(&h), sent(&h)), (expected, expected), "typed {typed}");
    }
    click(&mut h, Role::SpinButton, "Amount");
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("12.5".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
    assert_eq!((shown(&h), sent(&h)), (12.5, 12.5));
    click(&mut h, Role::SpinButton, "Amount");
    h.key_press(egui::Key::ArrowUp);
    h.run_steps(3);
    assert_eq!(sent(&h), 13.0, "Up moves Amount on to the next whole percent");
    assert_eq!(shown(&h), 13.0);
    click(&mut h, Role::Slider, "Amount");
    let amount = sent(&h);
    assert!(amount > 0.1 && amount < 400.0, "the track moved the value to {amount}");
    assert_eq!(shown(&h), amount);
    assert_eq!(amount, (amount * 100.0).round() / 100.0);
}
