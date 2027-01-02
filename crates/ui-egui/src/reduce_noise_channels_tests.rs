//! #30161: Reduce Noise's Advanced mode sets each colour channel on its own.

use craft::ui::dialog::DialogId;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::filter_dialog::{command_params, open};
use crate::new_doc_remember_tests::{AppHarness, app, harness};
use crate::new_layer_ui::testing::fields;

const COMMAND: &str = "filter.noise.reduceNoise";

fn dialog(mode: &str) -> (AppHarness, DialogId) {
    let mut app = app();
    app.background_jobs = false;
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 48, "height": 48, "mode": mode, "background": "#808080"})).unwrap();
    let mut h = harness(app);
    let id = open(h.state_mut(), COMMAND).unwrap();
    h.run_steps(4);
    (h, id)
}

fn click(h: &mut AppHarness, role: Role, label: &str) {
    h.get_by_role_and_label(role, label).click();
    h.run_steps(4);
}

fn per_channel(h: &mut AppHarness) {
    click(h, Role::RadioButton, "Advanced");
    click(h, Role::Tab, "Per Channel");
}

fn set(h: &mut AppHarness, id: DialogId, key: &str, value: Value) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).unwrap_or_else(|e| panic!("{key}: {e}"));
    h.run_steps(4);
}

fn sent(h: &AppHarness, id: DialogId) -> Value {
    command_params(COMMAND, fields(h.state(), id))
}

fn ok(h: &mut AppHarness, id: DialogId) {
    crate::dialogs::testing::confirm(h.state_mut(), id).expect("OK is accepted");
    h.run_steps(4);
}

/// Whether the shown field `label` takes input, and its text.
fn field(h: &AppHarness, label: &str) -> (bool, String) {
    let node = h.get_by_role_and_label(Role::SpinButton, label);
    let node = node.accesskit_node();
    (!node.is_disabled(), node.value().unwrap_or_default())
}

#[test]
fn per_channel_lists_the_channels_of_the_document_and_their_keys_pick_them() {
    for (mode, names) in [
        ("rgb", &[("red", "Red"), ("green", "Green"), ("blue", "Blue")][..]),
        ("lab", &[("lightness", "Lightness"), ("a", "a"), ("b", "b")]),
        ("cmyk", &[("cyan", "Cyan"), ("magenta", "Magenta"), ("yellow", "Yellow"), ("black", "Black")]),
    ] {
        let (mut h, id) = dialog(mode);
        let before = sent(&h, id);
        per_channel(&mut h);
        assert!(h.query_by_role_and_label(Role::SpinButton, "Sharpen Details").is_none(), "{mode}: the other tab's rows are gone");
        for ((name, label), key) in names.iter().zip([Key::Num3, Key::Num4, Key::Num5, Key::Num6]) {
            h.key_press_modifiers(Modifiers::ALT, key);
            h.run_steps(4);
            assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Channel").accesskit_node().value().as_deref(), Some(*label), "{mode}");
            assert!(h.query_by_label(&format!("{label} channel in gray")).is_some(), "{mode}: the picture of {label}");
            assert_eq!(sent(&h, id), before, "{mode}: a channel without Strength is not sent");
            set(&mut h, id, &format!("{name}Strength"), json!(4));
            assert_eq!(sent(&h, id)[format!("{name}Strength")].as_f64(), Some(4.0));
            set(&mut h, id, &format!("{name}Strength"), json!(0));
        }
    }
}

#[test]
fn preserve_details_waits_for_a_strength_and_starts_at_its_default() {
    let (mut h, id) = dialog("rgb");
    per_channel(&mut h);
    let (live, text) = field(&h, "Preserve Details");
    assert!(!live && text.trim_end_matches('%').trim().is_empty(), "greyed and empty: {text:?}");
    for _ in 0..2 {
        set(&mut h, id, "redStrength", json!(3));
        let (live, text) = field(&h, "Preserve Details");
        assert!(live && text.starts_with("60"), "{text:?}");
        set(&mut h, id, "redPreserveDetails", json!(20));
        set(&mut h, id, "redStrength", json!(0));
    }
}

/// Basic hides the channels' values and keeps them in effect. The next opening is in Basic again, without them.
#[test]
fn basic_keeps_the_channels_and_the_next_opening_starts_over() {
    let (mut h, id) = dialog("rgb");
    let plain = sent(&h, id);
    per_channel(&mut h);
    set(&mut h, id, "noiseChannel", json!("green"));
    set(&mut h, id, "greenStrength", json!(7));
    click(&mut h, Role::RadioButton, "Basic");
    assert!(h.query_by_role_and_label(Role::SpinButton, "Sharpen Details").is_some());
    assert_eq!(sent(&h, id)["greenStrength"].as_f64(), Some(7.0));
    click(&mut h, Role::RadioButton, "Advanced");
    ok(&mut h, id);
    let id = open(h.state_mut(), COMMAND).unwrap();
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::Tab, "Per Channel").is_none(), "opens in Basic");
    assert_eq!(sent(&h, id), plain);
}

#[test]
fn grayscale_has_no_advanced_mode() {
    let (h, id) = dialog("grayscale");
    assert!(h.get_by_role_and_label(Role::RadioButton, "Advanced").accesskit_node().is_disabled());
    assert!(sent(&h, id).as_object().unwrap().keys().all(|key| !key.starts_with("noise")), "the dialog's own values are not sent");
}

/// A smart filter's editor shows the channel again, and taking its Strength back to 0 switches it off.
#[test]
fn a_smart_filter_keeps_its_channels_until_they_are_switched_off() {
    let (mut h, id) = dialog("rgb");
    crate::dialogs::testing::cancel(h.state_mut(), id).unwrap();
    let app = h.state_mut();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#cc6644"})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run(COMMAND, json!({"strength": 2, "redStrength": 4, "blueStrength": 5.2, "bluePreserveDetails": 30})).unwrap();
    let stored = |h: &AppHarness| {
        let st = h.state().session.active().unwrap();
        let photocraft_doc::LayerContent::Smart(smart) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a smart object") };
        smart.smart_filters[0].params.clone()
    };
    let edit = |h: &mut AppHarness| {
        let layer = h.state().session.active().unwrap().active_layer.unwrap();
        let target = crate::smart_filter_dialog::target(h.state(), layer, 0).unwrap();
        let recorded = stored(h).as_object().cloned().unwrap();
        let id = crate::filter_dialog::open_smart_edit(h.state_mut(), COMMAND, &recorded, target).unwrap();
        h.run_steps(4);
        id
    };
    let id = edit(&mut h);
    assert_eq!((sent(&h, id)["blueStrength"].as_f64(), sent(&h, id)["bluePreserveDetails"].as_f64()), (Some(5.0), Some(30.0)));
    per_channel(&mut h);
    set(&mut h, id, "noiseChannel", json!("blue"));
    assert_eq!(field(&h, "Strength").1, "5");
    set(&mut h, id, "blueStrength", json!(0));
    ok(&mut h, id);
    assert!(stored(&h)["blueStrength"].as_f64().unwrap_or(0.0) == 0.0, "{}", stored(&h));
    assert_eq!(["strength", "redStrength"].map(|key| stored(&h)[key].as_f64()), [Some(2.0), Some(4.0)], "the other settings stay");
}
