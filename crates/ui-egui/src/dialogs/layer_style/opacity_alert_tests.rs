//! #14854: Opacity on the Layer Style dialog's Blending Options page, typed and left with Tab, as PhotoCraft hosts the
//! dialog. A value past 0..=100 takes the closest end and shows the reference's "Closest value inserted" alert, and OK
//! stores that end; a fraction rounds to a whole percent. The other entries (emptied, below the range, no number, Fill
//! Opacity) are craft-libs' own trials (layer_style_opacity_alert).

use craft::imaging::ui::layer_style::HostedLayerStyle;
use craft::ui::dialog::DialogId;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::tests::ok;
use crate::PhotocraftApp;

const COMMAND: &str = "layer.layerStyle.blendingOptions";
const CLOSEST: &str = "An integer between 0 and 100 is required. Closest value inserted.";

/// The layer's Opacity before the dialog opens, in percent: inside the range and away from both ends.
const START: f32 = 60.0;

type H = Harness<'static, Box<PhotocraftApp>>;

/// Layer Style on a layer at `START` % Opacity, opened from the Blending Options menu item and shown through
/// `dialogs::run`, as a frame does.
fn dialog() -> (H, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 48, "height": 48})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("start opacity", |doc, active| {
            let layer = doc.layer_mut(active.unwrap()).unwrap();
            layer.opacity = START / 100.0;
            layer.fill_opacity = START / 100.0;
            Ok(())
        })
        .unwrap();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1500.0, 1000.0))
        .with_step_dt(1.0 / 60.0)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    let ctx = h.ctx.clone();
    let reply = crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
    let want = reply["dialog"].as_str().unwrap().to_owned();
    let id = h.state().framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|d| d.value().to_string() == want).unwrap();
    h.run_steps(4);
    (h, id)
}

/// The Opacity the open dialog's draft holds, in percent.
fn opacity(h: &H, id: DialogId) -> f32 {
    h.state().framework.dialogs.get_by_id::<HostedLayerStyle>(id).expect("Layer Style is open").draft().style.blending.opacity
}

/// The active layer's stored Opacity, 0..=1.
fn layer_opacity(h: &H) -> f32 {
    let st = h.state().session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().opacity
}

/// `number` written with the decimal mark the fields read on this system.
fn local(number: &str) -> String {
    let mark = crate::i18n::framework_i18n().format().number_ungrouped(0.5, 1).chars().find(|c| !c.is_ascii_digit()).unwrap_or('.');
    number.replace('.', &mark.to_string())
}

/// The number field labelled `label` on the open page.
fn field<'a>(h: &'a H, label: &str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("the {label} field"))
}

/// Types `text` over the value of the field labelled `label` and leaves it with Tab.
fn type_and_leave(h: &mut H, label: &str, text: &str) {
    field(h, label).click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text(text.to_owned()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
}

/// The messages of the open alerts.
fn alerts(h: &H) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(|m| m.replace('\u{2212}', "-"))).collect()
}

/// OK on the open alert, by its default key: the alert closes and Layer Style stays open on the same draft.
fn dismiss(h: &mut H, id: DialogId) {
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(alerts(h).is_empty(), "OK closed the alert: {:?}", alerts(h));
    assert!(h.state().framework.dialogs.get_by_id::<HostedLayerStyle>(id).is_some(), "Layer Style stays open");
}

#[test]
fn opacity_past_the_range_takes_the_closest_end_with_the_closest_value_alert() {
    let (typed, closest) = ("150", 100.0_f32);
    let (mut h, id) = dialog();
    type_and_leave(&mut h, "Opacity", &local("33.6"));
    assert_eq!(opacity(&h, id), 34.0, "a typed fraction rounds to a whole percent");
    assert!(alerts(&h).is_empty(), "a value in range shows no alert: {:?}", alerts(&h));
    type_and_leave(&mut h, "Opacity", typed);
    assert_eq!(opacity(&h, id), closest, "{typed}: the closest end of the range");
    let shown = alerts(&h);
    assert_eq!(shown.len(), 1, "{typed}: one alert, {shown:?}");
    assert!(shown[0].contains(CLOSEST), "{typed}: {shown:?}");
    dismiss(&mut h, id);
    assert_eq!(opacity(&h, id), closest, "{typed}: OK on the alert keeps the clamped value");
    // OK on Layer Style stores the clamped value on the layer.
    ok(h.state_mut(), id);
    assert_eq!(layer_opacity(&h) * 100.0, closest, "{typed}: the layer stores the closest end");
}
