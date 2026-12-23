//! #27942: in Proof Setup, Black Point Compensation is greyed and unchecked with the absolute intent, keeps its value
//! for the other intents, and Simulate Paper stays enabled.

use craft::ui::dialog::DialogId;
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    let h = Harness::builder()
        .with_size(egui::vec2(1200.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h
}

fn open(h: &mut H) -> DialogId {
    let id = crate::filter_dialog::open(h.state_mut(), "view.proofSetup").unwrap();
    h.run_steps(4);
    id
}

fn set(h: &mut H, id: DialogId, key: &str, value: Value) -> Result<(), String> {
    let ctx = h.ctx.clone();
    let result = h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value);
    h.run_steps(2);
    result
}

/// The Black Point Compensation box as drawn: (enabled, checked).
fn black_point(h: &H) -> (bool, bool) {
    let control = h.get_by_role_and_label(Role::CheckBox, "Black Point Compensation");
    let node = control.accesskit_node();
    (!node.is_disabled(), node.toggled() == Some(Toggled::True))
}

#[test]
fn absolute_intent_greys_and_unchecks_black_point_compensation_and_keeps_its_value() {
    let mut h = harness();
    let id = open(&mut h);
    for checked in [true, false] {
        set(&mut h, id, "bpc", json!(checked)).unwrap();
        for intent in ["perceptual", "saturation", "relative"] {
            set(&mut h, id, "intent", json!("absolute")).unwrap();
            assert_eq!(black_point(&h), (false, false), "greyed and unchecked, from {checked}");
            assert!(set(&mut h, id, "bpc", json!(true)).is_err(), "a greyed box takes no value");
            set(&mut h, id, "simulatePaper", json!(true)).unwrap();
            set(&mut h, id, "intent", json!(intent)).unwrap();
            assert_eq!(black_point(&h), (true, checked), "{intent}");
        }
    }
}

#[test]
fn an_absolute_setup_opens_with_black_point_compensation_greyed_and_unchecked() {
    let mut h = harness();
    h.state_mut().run("view.proofSetup", json!({"intent": "absolute", "bpc": true})).unwrap();
    open(&mut h);
    assert_eq!(black_point(&h), (false, false));
}
