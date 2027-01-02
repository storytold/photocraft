//! #32428: Warp Text's Bend and distortions are signed whole percents, typed and set through automation alike.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerContent;
use photocraft_doc::text::TextWarp;
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// Warp Text open over a type layer whose stored bend has a fraction, as an opened PSD can have.
fn open() -> (H, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 64, "height": 32})).unwrap();
    app.run("type.create", json!({"x": 4, "y": 20, "text": "W", "size": 12})).unwrap();
    app.run("type.warpText", json!({"style": "flag", "bend": 12.6, "horizontalDistortion": -20})).unwrap();
    let id = super::filter_dialog::open(&mut app, "type.warpText").unwrap();
    let mut h = crate::warp_text_dialog_tests::harness(app);
    h.run_steps(4);
    (h, id)
}

/// The number field whose label starts with `label`.
fn field<'h>(h: &'h H, label: &str) -> egui_kittest::Node<'h> {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':').eq_ignore_ascii_case(label)))
        .unwrap_or_else(|| panic!("the {label} field"))
}

/// The text the field named `label` shows, without spaces.
fn shown(h: &H, label: &str) -> String {
    field(h, label).accesskit_node().value().unwrap_or_default().replace(char::is_whitespace, "")
}

/// Types `text` over the field named `label`, key by key, and leaves the field with Tab.
fn type_into(h: &mut H, label: &str, text: &str) {
    field(h, label).click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    for c in text.chars() {
        h.event(Event::Text(c.into()));
        h.run_steps(1);
    }
    h.key_press(Key::Tab);
    h.run_steps(4);
}

/// The number the dialog holds for the field `key`.
fn number(h: &H, id: DialogId, key: &str) -> f64 {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().number(key).unwrap()
}

fn warp(h: &H) -> TextWarp {
    let st = h.state().session.active().unwrap();
    match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
        LayerContent::Text(text) => text.warp.clone().unwrap(),
        _ => panic!("the layer is a type layer"),
    }
}

/// Types, sets through automation and overshoots the range of the field `label` (dialog key `key`).
fn check_whole_percent_field(label: &str, key: &str) {
    let (mut h, id) = open();
    for (typed, kept, text) in [("50", 50.0, "+50%"), ("+30", 30.0, "+30%"), ("1.5", 15.0, "+15%")] {
        type_into(&mut h, label, typed);
        assert_eq!((number(&h, id, key), shown(&h, label)), (kept, text.into()), "{label}: typed {typed}");
    }
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, json!(12.6)).unwrap();
    assert_eq!(number(&h, id, key), 13.0, "{label}: automation");
    let before = h.state().framework.dialogs.open_dialogs().len();
    type_into(&mut h, label, "150");
    assert_eq!(number(&h, id, key), 100.0, "{label}: clamped");
    assert_eq!(h.state().framework.dialogs.open_dialogs().len(), before + 1, "{label}: the range alert opens");
}

#[test]
fn the_fields_show_a_signed_percent_and_hold_whole_numbers() {
    let (h, _) = open();
    assert_eq!((shown(&h, "Horizontal Distortion"), shown(&h, "Vertical Distortion")), ("-20%".into(), "0%".into()));
    drop(h);
    // Each field in a fresh dialog: the range alert of one would block the next.
    check_whole_percent_field("Bend", "bend");
    check_whole_percent_field("Horizontal Distortion", "horizontalDistortion");
    check_whole_percent_field("Vertical Distortion", "verticalDistortion");
}

#[test]
fn a_fractional_stored_bend_survives_an_unchanged_ok() {
    let (mut h, id) = open();
    let before = warp(&h);
    assert_ne!(before.value.fract(), 0.0);
    // Passing through the field is no edit.
    field(&h, "Bend").click();
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(4);
    crate::dialogs::testing::confirm(h.state_mut(), id).expect("OK is accepted");
    h.run_steps(4);
    assert!(h.state().framework.dialogs.is_empty(), "OK closes the dialog");
    assert_eq!(warp(&h), before);
}
