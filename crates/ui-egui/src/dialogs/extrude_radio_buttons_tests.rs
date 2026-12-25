//! #29813: Extrude shows its two choices as radio buttons.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;

const ID: &str = "filter.stylize.extrude";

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

fn chosen(h: &App) -> Vec<&'static str> {
    ["Blocks", "Pyramids", "Random", "Level-based"].into_iter().filter(|name| radio(h, name).1).collect()
}

#[test]
fn both_choices_are_radio_buttons_in_their_rows() {
    let mut h = app();
    open(&mut h);
    assert_eq!(chosen(&h), ["Blocks", "Random"]);
    assert!(h.query_all_by_role(Role::ComboBox).next().is_none(), "no dropdown is left");
    let [blocks, pyramids, random, level] = ["Blocks", "Pyramids", "Random", "Level-based"].map(|name| radio(&h, name).0);
    assert!((blocks.center().y - pyramids.center().y).abs() < 2.0 && blocks.right() < pyramids.left());
    assert!((random.center().y - level.center().y).abs() < 2.0 && random.right() < level.left());
    let depth = h.get_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with("Depth"))).unwrap().rect();
    assert!(random.top() < depth.bottom() + depth.height() * 2.0 && random.bottom() > depth.top(), "in Depth's row or right below it: {depth:?}, {random:?}");
    // The group without a caption still has a name.
    for name in ["Type", "Depth Mode"] {
        assert!(h.query_all_by_role(Role::RadioGroup).any(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == name)), "{name}");
    }
}

#[test]
fn a_click_and_a_control_client_choose_and_ok_remembers() {
    let mut h = app();
    let id = open(&mut h);
    h.get_by_role_and_label(Role::RadioButton, "Pyramids").click();
    h.run_steps(3);
    assert!(set(&mut h, id, "depthMode", json!("levelBased")));
    assert_eq!(chosen(&h), ["Pyramids", "Level-based"]);
    assert_eq!((value(&h, id, "type"), value(&h, id, "depthMode")), (json!("pyramids"), json!("levelBased")));
    press(&mut h, "OK");
    open(&mut h);
    assert_eq!(chosen(&h), ["Pyramids", "Level-based"], "remembered");
    h.get_by_role_and_label(Role::RadioButton, "Blocks").click();
    h.run_steps(3);
    press(&mut h, "Cancel");
    open(&mut h);
    assert_eq!(chosen(&h), ["Pyramids", "Level-based"], "Cancel remembers nothing");
}
