//! #31297: Offset shows Undefined Areas as three radio buttons.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;

const ID: &str = "filter.other.offset";

type App = Harness<'static, Box<PhotocraftApp>>;

/// The app with a small grey picture and its dialogs on screen.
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
    let id = crate::filter_dialog::open(h.state_mut(), ID).expect("the dialog opens");
    h.run_steps(4);
    id
}

/// The dialog's value `key`, as the command gets it.
fn value(h: &App, id: DialogId, key: &str) -> Value {
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open");
    crate::filter_dialog::command_params(ID, dialog.fields())[key].clone()
}

/// Sets a value as `ui.dialog.set` does; false when the dialog refuses it.
fn set(h: &mut App, id: DialogId, key: &str, value: Value) -> bool {
    let ctx = h.ctx.clone();
    let took = h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).is_ok();
    h.run_steps(2);
    took
}

fn press(h: &mut App, label: &str) {
    h.get_by_role_and_label(Role::Button, label).click();
    h.run_steps(6);
}

/// The radio button `name`: where it is and whether it is chosen.
fn radio(h: &App, name: &str) -> (egui::Rect, bool) {
    let node = h.get_by_role_and_label(Role::RadioButton, name);
    (node.rect(), node.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True))
}

const NAMES: [&str; 3] = ["Fill with Background", "Repeat Edge Pixels", "Wrap Around"];

fn chosen(h: &App) -> Vec<&'static str> {
    NAMES.into_iter().filter(|name| radio(h, name).1).collect()
}

#[test]
fn three_radio_buttons_one_below_the_other_wrap_around_chosen() {
    let mut h = app();
    open(&mut h);
    assert_eq!(chosen(&h), ["Wrap Around"]);
    assert!(h.query_all_by_role(Role::ComboBox).next().is_none(), "no dropdown is left");
    let [a, b, c] = NAMES.map(|name| radio(&h, name).0);
    assert!(a.bottom() <= b.top() + 1.0 && b.bottom() <= c.top() + 1.0, "stacked in this order: {a:?} {b:?} {c:?}");
    // The group has its name even though the stacked buttons show no caption.
    assert!(h.query_all_by_role(Role::RadioGroup).any(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Undefined Areas")));
}

#[test]
fn the_command_values_stay_and_ok_remembers() {
    let mut h = app();
    let id = open(&mut h);
    assert_eq!(value(&h, id, "undefinedAreas"), json!("wrap"));
    h.get_by_role_and_label(Role::RadioButton, "Fill with Background").click();
    h.run_steps(3);
    assert_eq!(value(&h, id, "undefinedAreas"), json!("transparent"));
    assert!(set(&mut h, id, "undefinedAreas", json!("repeat")));
    assert_eq!(chosen(&h), ["Repeat Edge Pixels"]);
    assert!(!set(&mut h, id, "undefinedAreas", json!("bogus")));
    press(&mut h, "OK");
    open(&mut h);
    assert_eq!(chosen(&h), ["Repeat Edge Pixels"], "remembered");
    h.get_by_role_and_label(Role::RadioButton, "Wrap Around").click();
    h.run_steps(3);
    press(&mut h, "Cancel");
    open(&mut h);
    assert_eq!(chosen(&h), ["Repeat Edge Pixels"], "Cancel remembers nothing");
}
