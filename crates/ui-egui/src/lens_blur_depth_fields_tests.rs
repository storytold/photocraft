//! #30689: Lens Blur's focal distance and Invert only apply with a depth source.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::{PhotocraftApp, filter_dialog};

type App = Harness<'static, Box<PhotocraftApp>>;
const LENS_BLUR: &str = "filter.blur.lensBlur";

fn harness() -> App {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 20, "height": 16})).unwrap();
    app.run("channel.new", json!({"name": "Depth", "fill": "white"})).unwrap();
    app.run("channel.target.composite", json!({})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200., 1100.))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    h
}

fn set(h: &mut App, id: DialogId, key: &str, value: Value) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
    h.run_steps(3);
}

fn check_controls(h: &App, disabled: bool) {
    for (role, name) in [(Role::SpinButton, "Blur Focal Distance"), (Role::Slider, "Blur Focal Distance"), (Role::CheckBox, "Invert")] {
        let node = h.get_by_role_and_label(role, name);
        assert_eq!(node.accesskit_node().is_disabled(), disabled, "{role:?} {name}");
    }
}

fn check_values(h: &App, id: DialogId) {
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
    assert_eq!(dialog.fields().number("focalDistance"), Some(77.0));
    assert_eq!(dialog.fields().bool("invert"), Some(true));
}

#[test]
fn changing_the_source_gates_both_rows_and_keeps_their_values() {
    let mut h = harness();
    let id = filter_dialog::open(h.state_mut(), LENS_BLUR).unwrap();
    h.run_steps(4);
    check_controls(&h, true);
    for source in ["transparency", "layerMask", "channel:0"] {
        set(&mut h, id, "depthMap", json!(source));
        check_controls(&h, false);
        set(&mut h, id, "focalDistance", json!(77));
        set(&mut h, id, "invert", json!(true));
        set(&mut h, id, "depthMap", json!("none"));
        check_controls(&h, true);
        check_values(&h, id);
    }
}

#[test]
fn editing_a_stored_lens_blur_follows_its_depth_map() {
    let mut h = harness();
    let stored = json!({"depthMap": "transparency", "focalDistance": 77, "invert": true});
    let id = filter_dialog::open_smart_edit(h.state_mut(), LENS_BLUR, stored.as_object().unwrap(), Value::Null).unwrap();
    h.run_steps(4);
    check_controls(&h, false);
    set(&mut h, id, "depthMap", json!("none"));
    check_controls(&h, true);
    check_values(&h, id);
    set(&mut h, id, "depthMap", json!("transparency"));
    check_controls(&h, false);
    check_values(&h, id);
}
