//! #14854: Opacity on the Layer Style dialog's Blending Options page, typed and left with Tab, as PhotoCraft hosts the
//! dialog. A value past 0..=100 takes the closest end and shows the reference's "Closest value inserted" alert; an
//! emptied field keeps its value and shows the "Invalid numeric entry" alert. OK closes the alert and the Layer Style
//! dialog stays open. A value in range and text that is no number show none, and Fill Opacity keeps its silent clamp.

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
const INVALID: &str = "Invalid numeric entry. An integer between 0 and 100 is required. Previous value inserted.";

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

/// The Fill Opacity the open dialog's draft holds, in percent.
fn fill_opacity(h: &H, id: DialogId) -> f32 {
    h.state().framework.dialogs.get_by_id::<HostedLayerStyle>(id).expect("Layer Style is open").draft().style.blending.fill_opacity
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

/// Types `text` over the value of the field labelled `label` (an empty `text` deletes it) and leaves it with Tab.
fn type_and_leave(h: &mut H, label: &str, text: &str) {
    field(h, label).click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    if text.is_empty() {
        h.key_press(egui::Key::Backspace);
    } else {
        h.event(egui::Event::Text(text.to_owned()));
    }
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
    for (typed, closest) in [("150", 100.0_f32), ("-5", 0.0)] {
        let (mut h, id) = dialog();
        assert!(alerts(&h).is_empty(), "{typed}: no alert before typing");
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
}

#[test]
fn an_emptied_opacity_keeps_its_value_with_the_invalid_entry_alert() {
    let (mut h, id) = dialog();
    type_and_leave(&mut h, "Opacity", "");
    assert_eq!(opacity(&h, id), START, "the previous value stays");
    let shown = alerts(&h);
    assert_eq!(shown.len(), 1, "one alert, {shown:?}");
    assert!(shown[0].contains(INVALID), "{shown:?}");
    dismiss(&mut h, id);
    assert_eq!(opacity(&h, id), START);
}

#[test]
fn opacity_in_range_or_text_without_a_number_shows_no_alert() {
    for (typed, changed) in [("50", true), ("abc", false)] {
        let (mut h, id) = dialog();
        type_and_leave(&mut h, "Opacity", typed);
        assert_eq!(opacity(&h, id) != START, changed, "{typed}: the Opacity changed or not");
        assert!(alerts(&h).is_empty(), "{typed}: {:?}", alerts(&h));
    }
}

/// The reference rounds a typed fraction to a whole percent. The rounding is the Opacity field's own (craft-libs); what
/// PhotoCraft adds, and this checks, is that the rounded percent reaches the draft and OK stores it on the layer.
#[test]
fn a_typed_fraction_of_opacity_rounds_to_a_whole_percent() {
    let (mut h, id) = dialog();
    type_and_leave(&mut h, "Opacity", &local("33.6"));
    assert_eq!(opacity(&h, id), 34.0);
    ok(h.state_mut(), id);
    assert_eq!((layer_opacity(&h) * 100.0).round(), 34.0, "the layer stores the whole percent");
}

/// Fill Opacity was not measured with an alert in the reference: it keeps today's silent clamp.
#[test]
fn fill_opacity_past_the_range_is_clamped_without_an_alert() {
    let (mut h, id) = dialog();
    assert_eq!(fill_opacity(&h, id), START, "Fill Opacity starts inside the range");
    type_and_leave(&mut h, "Fill Opacity", "150");
    let held = fill_opacity(&h, id);
    assert!(held > START && (0.0..=100.0).contains(&held), "moved up and held to the range: {held}");
    assert_eq!(held, 100.0, "the closest end of the range");
    assert!(alerts(&h).is_empty(), "{:?}", alerts(&h));
}
