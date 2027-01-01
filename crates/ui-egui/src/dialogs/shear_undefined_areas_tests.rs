//! #31930 (the radio group; the Alt letters are still open): the Shear dialog shows Undefined Areas as a titled group
//! of two radio buttons, Wrap Around first and chosen on the first opening.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;

const COMMAND: &str = "filter.distort.shear";
const WRAP: &str = "Wrap Around";
const REPEAT: &str = "Repeat Edge Pixels";

type App = Harness<'static, Box<PhotocraftApp>>;

fn app() -> App {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 60, "height": 40, "background": "#808080"})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    h
}

fn open(h: &mut App) -> DialogId {
    let id = crate::filter_dialog::open(h.state_mut(), COMMAND).expect("the dialog opens");
    h.run_steps(4);
    id
}

fn value(h: &App, id: DialogId) -> Value {
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open");
    crate::filter_dialog::command_params(COMMAND, dialog.fields())["undefinedAreas"].clone()
}

fn set(h: &mut App, id: DialogId, value: Value) -> bool {
    let ctx = h.ctx.clone();
    let took = h.state_mut().framework.dialogs.set_json_field(&ctx, id, "undefinedAreas", value).is_ok();
    h.run_steps(2);
    took
}

fn press(h: &mut App, label: &str) {
    h.get_by_role_and_label(Role::Button, label).click();
    h.run_steps(6);
    let ctx = h.ctx.clone();
    while h.state().session.has_jobs() {
        crate::jobs_ui::tick(h.state_mut(), &ctx);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// The radio button `name`: where it is and whether it is chosen.
fn radio(h: &App, name: &str) -> (egui::Rect, bool) {
    let node = h.get_by_role_and_label(Role::RadioButton, name);
    (node.rect(), node.accesskit_node().toggled() == Some(Toggled::True))
}

fn chosen(h: &App) -> Vec<&'static str> {
    [WRAP, REPEAT].into_iter().filter(|name| radio(h, name).1).collect()
}

#[test]
fn undefined_areas_is_a_titled_radio_group_with_wrap_selected() {
    let mut h = app();
    let id = open(&mut h);
    assert_eq!(chosen(&h), [WRAP]);
    assert_eq!(value(&h, id), json!("wrap"));
    assert!(h.query_all_by_role(Role::ComboBox).next().is_none(), "no dropdown is left");
    let (wrap, repeat) = (radio(&h, WRAP).0, radio(&h, REPEAT).0);
    assert!(wrap.bottom() <= repeat.top() + 1.0 && (wrap.left() - repeat.left()).abs() < 1.0, "one below the other: {wrap:?}, {repeat:?}");
    let title = h.get_by_role_and_label(Role::Heading, "Undefined Areas").rect();
    assert!(title.bottom() <= wrap.top() + 1.0, "over the buttons: {title:?}, {wrap:?}");
}

#[test]
fn the_labels_say_wrap_around_and_repeat_edge_pixels() {
    let mut h = app();
    open(&mut h);
    assert!(h.query_by_role_and_label(Role::RadioButton, WRAP).is_some());
    assert!(h.query_by_role_and_label(Role::RadioButton, REPEAT).is_some());
    for gone in ["Wrap", "Repeat"] {
        assert!(h.query_by_role_and_label(Role::RadioButton, gone).is_none(), "{gone}");
    }
}

#[test]
fn the_choice_is_remembered_after_ok_only_and_a_smart_filter_opens_with_its_own() {
    let mut h = app();
    open(&mut h);
    h.get_by_role_and_label(Role::RadioButton, REPEAT).click();
    h.run_steps(3);
    press(&mut h, "OK");
    open(&mut h);
    assert_eq!(chosen(&h), [REPEAT], "remembered after OK");
    h.get_by_role_and_label(Role::RadioButton, WRAP).click();
    h.run_steps(3);
    press(&mut h, "Cancel");
    open(&mut h);
    assert_eq!(chosen(&h), [REPEAT], "Cancel remembers nothing");
    press(&mut h, "Cancel");
    let recorded = json!({"amount": 10, "undefinedAreas": "wrap"});
    let id = crate::filter_dialog::open_smart_edit(h.state_mut(), COMMAND, recorded.as_object().unwrap(), Value::Null).unwrap();
    h.run_steps(4);
    assert_eq!(chosen(&h), [WRAP], "the smart filter's own");
    assert_eq!(value(&h, id), json!("wrap"));
}

#[test]
fn undefined_areas_keeps_wrap_and_repeat_for_scripts_and_ui_dialog_set() {
    let mut h = app();
    let id = open(&mut h);
    assert!(set(&mut h, id, json!("repeat")));
    assert_eq!((chosen(&h), value(&h, id)), (vec![REPEAT], json!("repeat")));
    assert!(set(&mut h, id, json!("wrap")));
    assert_eq!((chosen(&h), value(&h, id)), (vec![WRAP], json!("wrap")));
    assert!(!set(&mut h, id, json!("transparent")), "no third choice");
    press(&mut h, "Cancel");
    h.state_mut().run(COMMAND, json!({"amount": 20, "undefinedAreas": "repeat"})).unwrap();
    let ctx = h.ctx.clone();
    while h.state().session.has_jobs() {
        crate::jobs_ui::tick(h.state_mut(), &ctx);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    open(&mut h);
    assert_eq!(chosen(&h), [REPEAT], "a scripted run's choice");
}

#[test]
fn the_group_and_buttons_are_named_in_the_accessibility_tree() {
    let mut h = app();
    open(&mut h);
    let group = h.query_all_by_role(Role::RadioGroup).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Undefined Areas"));
    assert!(group.is_some(), "the group has its name");
    for (name, selected) in [(WRAP, Toggled::True), (REPEAT, Toggled::False)] {
        let node = h.get_by_role_and_label(Role::RadioButton, name);
        assert_eq!(node.accesskit_node().toggled(), Some(selected), "{name}");
    }
}
