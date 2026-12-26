//! #14488: the rows of Image › Apply Image. Scale and Offset show only for Add and Subtract (OK sends Scale 1 and
//! Offset 0 while they are hidden), Opacity is a whole percent with "%" and an arrow that opens a 0-100 slider, and
//! Preserve Transparency is greyed for a Background target and a single-channel target, enabled on a normal layer.

use crate::PhotocraftApp;
use craft::ui::dialog::DialogId;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::channel_cmds::ChannelTarget;
use serde_json::{Value, json};

const APPLY: &str = "image.applyImage";

type H = Harness<'static, Box<PhotocraftApp>>;

fn run(app: &mut PhotocraftApp, id: &str, params: Value) {
    app.run(id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
}

/// An RGB document with a Background and a layer "Top" above it; `layer` is the active one.
fn document(layer: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    run(&mut app, "file.new", json!({"width": 64, "height": 48, "background": "#c86432", "name": "target"}));
    run(&mut app, "layer.new.layer", json!({"name": "Top"}));
    run(&mut app, "layer.select", json!({"name": layer}));
    app.sync_views();
    app
}

/// The Apply Image dialog open over `app`.
fn dialog(app: Box<PhotocraftApp>) -> (H, DialogId) {
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(1400.0, 900.0)).with_max_steps(64).build_eframe(move |_| app);
    h.run_steps(3);
    let id = open(&mut h);
    (h, id)
}

fn open(h: &mut H) -> DialogId {
    let ctx = h.ctx.clone();
    let reply = crate::menus::invoke(h.state_mut(), &ctx, APPLY, json!({})).unwrap();
    let want = reply["dialog"].as_str().expect("the reply names a dialog").to_owned();
    let id = h.state().framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|id| id.value().to_string() == want).expect("the dialog is open");
    h.run_steps(4);
    id
}

fn fields(h: &H, id: DialogId) -> Value {
    h.state().framework.dialogs.open_dialogs().into_iter().find(|open| open.id == id).and_then(|open| open.fields).expect("an open dialog")
}

fn set(h: &mut H, id: DialogId, key: &str, value: Value) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).unwrap_or_else(|e| panic!("{key}: {e}"));
    h.run_steps(3);
}

/// What OK sends: the fields without the dialog's own `__` keys.
fn sent(h: &H, id: DialogId) -> serde_json::Map<String, Value> {
    let Value::Object(map) = fields(h, id) else { panic!("the fields are an object") };
    map.into_iter().filter(|(k, _)| !k.starts_with("__")).collect()
}

/// The dialog's number field `label`: the Layers panel to the right has an Opacity field of its own.
fn spin<'a>(h: &'a H, label: &'a str) -> egui_kittest::Node<'a> {
    h.get_all_by_role_and_label(Role::SpinButton, label)
        .min_by(|a, b| a.rect().left().total_cmp(&b.rect().left()))
        .unwrap_or_else(|| panic!("no {label} field"))
}

fn shown(h: &H, label: &str) -> bool {
    h.query_by_role_and_label(Role::SpinButton, label).is_some()
}

fn preserve_disabled(h: &H) -> bool {
    h.get_by_role_and_label(Role::CheckBox, "Preserve Transparency").accesskit_node().is_disabled()
}

#[test]
fn scale_and_offset_show_and_are_sent_only_for_add_and_subtract() {
    let (mut h, d) = dialog(document("Top"));
    let values = |h: &H| {
        let sent = sent(h, d);
        (sent["scale"].as_f64(), sent["offset"].as_i64())
    };
    assert_eq!(fields(&h, d)["blending"], "multiply");
    assert!(!shown(&h, "Scale") && !shown(&h, "Offset"), "hidden for the default Multiply");
    assert_eq!(values(&h), (Some(1.0), Some(0)));
    for mode in ["subtract", "add"] {
        set(&mut h, d, "blending", json!(mode));
        assert!(shown(&h, "Scale") && shown(&h, "Offset"), "shown for {mode}");
        set(&mut h, d, "scale", json!(2.0));
        set(&mut h, d, "offset", json!(10));
        assert_eq!(values(&h), (Some(2.0), Some(10)), "{mode} sends the values it shows");
    }
    set(&mut h, d, "blending", json!("normal"));
    assert!(!shown(&h, "Scale") && !shown(&h, "Offset"), "hidden for Normal");
    assert_eq!(values(&h), (Some(1.0), Some(0)), "hidden, they send 1 and 0");
}

#[test]
fn rows_keep_the_measured_order_and_opacity_is_a_whole_percent_with_a_slider_arrow() {
    let (mut h, d) = dialog(document("Top"));
    set(&mut h, d, "blending", json!("add"));
    let top = |role: Role, label: &str| h.get_by_role_and_label(role, label).rect().top();
    let order = [
        top(Role::ComboBox, "Layer"),
        top(Role::ComboBox, "Channel"),
        top(Role::CheckBox, "Invert"),
        top(Role::ComboBox, "Blending"),
        spin(&h, "Opacity").rect().top(),
        top(Role::SpinButton, "Scale"),
        top(Role::SpinButton, "Offset"),
        top(Role::CheckBox, "Preserve Transparency"),
        top(Role::CheckBox, "Mask…"),
    ];
    assert!(order.windows(2).all(|w| w[0] < w[1]), "rows top to bottom: {order:?}");

    let field = spin(&h, "Opacity");
    assert_eq!(field.accesskit_node().numeric_value(), Some(100.0));
    let field_y = field.rect().center().y;
    assert!(h.query_all_by_label("%").any(|n| (n.rect().center().y - field_y).abs() < 4.0), "a % after the Opacity field");
    // The panels have sliders of their own: the arrow adds one, from 0 to 100.
    let before = h.query_all_by_role(Role::Slider).count();
    let arrow = h.get_all_by_role_and_label(Role::Button, "Slider").min_by(|a, b| a.rect().left().total_cmp(&b.rect().left())).expect("the Opacity arrow");
    assert!((arrow.rect().center().y - field_y).abs() < 4.0, "the arrow sits beside the Opacity field");
    arrow.click();
    h.run_steps(4);
    assert_eq!(h.query_all_by_role(Role::Slider).count(), before + 1, "the arrow opens a slider");
    let percent = |n: &egui_kittest::Node<'_>| n.accesskit_node().min_numeric_value() == Some(0.0) && n.accesskit_node().max_numeric_value() == Some(100.0);
    assert!(h.query_all_by_role(Role::Slider).any(|n| percent(&n)), "a 0-100 slider");
    assert_eq!(fields(&h, d)["opacity"], json!(100), "a whole percent");
    set(&mut h, d, "opacity", json!(50));
    assert_eq!(sent(&h, d)["opacity"].as_f64(), Some(50.0), "OK sends the changed value");
}

#[test]
fn preserve_transparency_is_greyed_and_sends_no_tick_without_transparency_to_keep() {
    let (mut h, d) = dialog(document("Top"));
    assert!(!preserve_disabled(&h), "enabled on a normal layer");
    set(&mut h, d, "preserveTransparency", json!(true));
    assert_eq!(sent(&h, d)["preserveTransparency"], true);
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, d).unwrap();
    h.run_steps(3);

    h.state_mut().session.active_mut().unwrap().channel_view.target = ChannelTarget::Color(0);
    let d = open(&mut h);
    assert!(preserve_disabled(&h), "greyed with only Red targeted");
    assert_eq!(sent(&h, d)["preserveTransparency"], false, "the greyed row neither brings back nor sends the tick");
    crate::dialogs::cancel(h.state_mut(), &ctx, d).unwrap();
    h.run_steps(3);

    h.state_mut().session.active_mut().unwrap().channel_view.target = ChannelTarget::Composite;
    run(h.state_mut(), "layer.select", json!({"name": "Background"}));
    let d = open(&mut h);
    assert!(preserve_disabled(&h), "greyed with the Background targeted");
    assert_eq!(sent(&h, d)["preserveTransparency"], false);
}
