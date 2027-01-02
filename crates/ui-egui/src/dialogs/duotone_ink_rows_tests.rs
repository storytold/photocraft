//! #29009: Image › Mode › Duotone… opens "Duotone Options" with four ink rows: a curve thumbnail, a colour swatch that
//! opens the colour picker for that ink and a free-text name. The rows beyond the type are greyed and empty, a row that
//! becomes live starts empty, the gradient bar mixes the inks as the canvas does, OK refuses an ink without a colour or
//! a name, converts with the inks shown in one history state, and Reset restores the inks the dialog opened with.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_color::ColorMode;
use photocraft_doc::{Duotone, DuotoneInk};
use serde_json::{Value, json};

use crate::PhotocraftApp;

const CMD: &str = "image.mode.duotone";

type H = Harness<'static, Box<PhotocraftApp>>;

/// The dialogs over a Grayscale document with Duotone Options open. Duotone takes 8-bit Grayscale only: a 16-bit one
/// has the command greyed (unchanged, see [`sixteen_bit_grayscale_still_has_no_duotone`]).
fn harness() -> (H, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 16, "height": 16, "mode": "gray"})).unwrap();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    let id = crate::filter_dialog::open(h.state_mut(), CMD).unwrap();
    h.run_steps(4);
    (h, id)
}

fn fields(h: &H, id: DialogId) -> DialogFields {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("Duotone Options is open").fields().clone()
}

fn set(h: &mut H, id: DialogId, key: &str, value: Value) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
    h.run_steps(3);
}

/// OK, as the button does: the dialog closes only when the check passes.
fn ok(h: &mut H, id: DialogId) {
    let ctx = h.ctx.clone();
    let _ = crate::dialogs::confirm(h.state_mut(), &ctx, id);
    h.run_steps(4);
}

fn is_open(h: &H, id: DialogId) -> bool {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).is_some()
}

fn doc_duotone(h: &H) -> Option<Duotone> {
    let doc = &h.state().session.active().unwrap().doc;
    doc.duotone.clone().filter(|_| doc.mode == ColorMode::Duotone)
}

fn titles(h: &H) -> Vec<String> {
    h.query_all_by_role(Role::Dialog).filter_map(|node| node.accesskit_node().label()).collect()
}

fn disabled(h: &H, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().is_disabled()
}

/// The alert's text, when one is open.
fn alert_text(h: &H) -> Option<String> {
    let alert = h.state().framework.dialogs.get::<craft::ui::dialog::HostedAlert>()?;
    craft::ui::dialog::StackDialog::json_fields(alert).map(|fields| fields.to_string())
}

/// The colour picker the Duotone Options dialog `id` opened, if one is open.
fn picker(h: &H, id: DialogId) -> Option<DialogId> {
    h.state().framework.dialogs.open_dialogs().into_iter().find(|d| d.parent == Some(id)).map(|d| d.id)
}

fn click(h: &mut H, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(4);
}

#[test]
fn opens_titled_duotone_options_with_four_rows_and_the_rows_past_the_type_greyed_and_empty() {
    let (h, id) = harness();
    assert!(titles(&h).iter().any(|t| t == "Duotone Options"), "{:?}", titles(&h));
    for i in 1..=4 {
        for part in ["Curve", "Color", "Name"] {
            let label = format!("Ink {i} {part}");
            assert_eq!(disabled(&h, &label), i > 2, "{label} greyed only beyond Duotone's two inks");
        }
    }
    let f = fields(&h, id);
    for i in [3, 4] {
        assert!(f.get(&format!("ink{i}Color")).is_none() && f.get(&format!("ink{i}Name")).is_none(), "row {i} empty");
    }
    // A Grayscale document opens with the built-in inks OK gave before; a Duotone one with its own.
    assert_eq!(f.text("ink1Name"), Some("Black"));
    assert_eq!(f.text("ink2Name"), Some("Warm Brown"));
}

#[test]
fn a_swatch_opens_the_picker_for_its_ink_and_the_name_is_free_text() {
    let (mut h, id) = harness();
    let before = fields(&h, id).get("ink2Color").cloned();
    click(&mut h, "Ink 2 Color");
    assert!(titles(&h).iter().any(|t| t == "Color Picker (Ink 2 Color)"), "{:?}", titles(&h));
    let child = picker(&h, id).expect("the picker opened over Duotone Options");
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, child, "color", json!("#336699")).unwrap();
    crate::dialogs::cancel(h.state_mut(), &ctx, child).unwrap();
    h.run_steps(4);
    assert_eq!(fields(&h, id).get("ink2Color").cloned(), before, "Cancel in the picker changes nothing");

    click(&mut h, "Ink 2 Color");
    let child = picker(&h, id).unwrap();
    h.state_mut().framework.dialogs.set_json_field(&ctx, child, "color", json!("#ff0000")).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, child).unwrap();
    h.run_steps(4);
    assert_eq!(fields(&h, id).get("ink2Color"), Some(&FieldValue::Color([1.0, 0.0, 0.0])));
    assert_eq!(fields(&h, id).text("ink2Name"), Some("Warm Brown"), "a picked colour leaves the name as it was");

    // A row past the type opens no picker.
    click(&mut h, "Ink 3 Color");
    assert!(picker(&h, id).is_none());

    // The name is free text, typed in its field.
    h.get_by_label("Ink 1 Name").click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("Process Black 2".into()));
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
    assert_eq!(fields(&h, id).text("ink1Name"), Some("Process Black 2"));
}

#[test]
fn a_change_of_type_keeps_the_remaining_inks_and_a_new_row_starts_empty() {
    let (mut h, id) = harness();
    set(&mut h, id, "ink2Name", json!("Orange"));
    set(&mut h, id, "type", json!("tritone"));
    let f = fields(&h, id);
    assert_eq!((f.text("ink1Name"), super::row(&f, 2).name.as_str()), (Some("Black"), "Orange"), "the inks that remain stay");
    assert_eq!(super::row(&f, 3), super::InkRow::empty(), "a new row: no colour (shown white), no name, a straight curve");
    assert!(!disabled(&h, "Ink 3 Color"));
    assert!(disabled(&h, "Ink 4 Color"));

    set(&mut h, id, "type", json!("monotone"));
    assert!(disabled(&h, "Ink 2 Color"));
    let f = fields(&h, id);
    assert_eq!(super::row(&f, 2), super::InkRow::empty(), "a row past the type is empty");
    set(&mut h, id, "type", json!("duotone"));
    assert_eq!(super::row(&fields(&h, id), 2), super::InkRow::empty(), "and comes back empty");
}

#[test]
fn ok_names_the_ink_without_a_colour_or_a_name_and_white_picked_on_purpose_counts() {
    let (mut h, id) = harness();
    let history = h.state().session.active().unwrap().history.past_len();
    set(&mut h, id, "type", json!("tritone"));
    set(&mut h, id, "ink3Name", json!("Gray"));
    ok(&mut h, id);
    assert!(is_open(&h, id), "OK is refused");
    let alert = alert_text(&h).expect("an alert");
    assert!(alert.contains("Ink 3") && alert.contains("color"), "{alert}");
    assert!(h.query_by_role_and_label(Role::AlertDialog, "Duotone Options").is_some(), "the alert is titled Duotone Options");
    assert_eq!(h.state().session.active().unwrap().doc.mode, ColorMode::Grayscale, "the document is unchanged");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), history);
    let ctx = h.ctx.clone();
    let alert = h.state().framework.dialogs.get::<craft::ui::dialog::HostedAlert>().map(craft::ui::dialog::StackDialog::id).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, alert).unwrap();
    h.run_steps(2);

    // White chosen in the picker is a colour; the name is still checked.
    click(&mut h, "Ink 3 Color");
    let child = picker(&h, id).unwrap();
    h.state_mut().framework.dialogs.set_json_field(&ctx, child, "color", json!("#ffffff")).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, child).unwrap();
    h.run_steps(4);
    set(&mut h, id, "ink3Name", json!(""));
    ok(&mut h, id);
    assert!(is_open(&h, id));
    let alert = alert_text(&h).expect("an alert");
    assert!(alert.contains("Ink 3") && alert.contains("name"), "{alert}");
    let alert = h.state().framework.dialogs.get::<craft::ui::dialog::HostedAlert>().map(craft::ui::dialog::StackDialog::id).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, alert).unwrap();
    h.run_steps(2);

    set(&mut h, id, "ink3Name", json!("Paper White"));
    ok(&mut h, id);
    assert!(!is_open(&h, id), "white and a name pass");
    let inks = doc_duotone(&h).expect("Duotone").inks;
    assert_eq!((inks.len(), inks[2].color, inks[2].name.as_str()), (3, [1.0; 3], "Paper White"));
}

#[test]
fn each_live_row_shows_its_curve_and_ok_converts_with_exactly_the_inks_shown_in_one_history_state() {
    let (mut h, id) = harness();
    let history = h.state().session.active().unwrap().history.past_len();
    set(&mut h, id, "ink1Curve", json!([[0, 0], [50, 70], [100, 100]]));
    set(&mut h, id, "ink2Color", json!("#3366cc"));
    set(&mut h, id, "ink2Name", json!("Blue"));
    let f = fields(&h, id);
    let shown: Vec<DuotoneInk> = (1..=2).map(|i| super::row(&f, i).ink()).collect();
    // The thumbnail draws the row's curve: another curve, another picture.
    assert_ne!(super::curve_thumbnail(&shown[0], 24), super::curve_thumbnail(&DuotoneInk::new("x", [0.0; 3]), 24));
    assert!(!disabled(&h, "Ink 1 Curve"), "a live row's thumbnail is a button");
    ok(&mut h, id);
    assert!(!is_open(&h, id));
    let inks = doc_duotone(&h).expect("Duotone").inks;
    assert_eq!(inks, shown, "the inks shown, curve and all");
    assert_eq!(inks[0].curve.len(), 3);
    assert_eq!(h.state().session.active().unwrap().history.past_len(), history + 1, "one history state");
}

#[test]
fn ok_on_the_opening_inks_keeps_the_documents_own() {
    let (mut h, _) = harness();
    // A Duotone document's own ink, finer than 8 bits per channel and with PSD data, survives an OK that changes nothing.
    let own = Duotone { inks: vec![DuotoneInk::new("Fine", [0.1234, 0.5, 0.9]), DuotoneInk::new("Other", [0.3337, 0.2, 0.0])], psd_raw: None };
    let kept = own.clone();
    h.state_mut()
        .session
        .edit("inks", |doc, _| {
            doc.mode = ColorMode::Duotone;
            doc.duotone = Some(kept);
            Ok(())
        })
        .unwrap();
    let ctx = h.ctx.clone();
    let cancel = h.state().framework.dialogs.get::<HostedParamDialog>().map(craft::ui::dialog::StackDialog::id).unwrap();
    crate::dialogs::cancel(h.state_mut(), &ctx, cancel).unwrap();
    let id = crate::filter_dialog::open(h.state_mut(), CMD).unwrap();
    h.run_steps(4);
    assert_eq!(fields(&h, id).text("ink1Name"), Some("Fine"));
    ok(&mut h, id);
    assert_eq!(doc_duotone(&h), Some(own));
}

#[test]
fn the_gradient_bar_follows_type_and_colour_and_mixes_as_the_canvas() {
    let (mut h, id) = harness();
    let mixed = |f: &DialogFields| {
        let inks: Vec<DuotoneInk> = (1..=super::live(f)).map(|i| super::row(f, i).ink()).collect();
        let d = Duotone { inks, psd_raw: None };
        [1.0, 0.75, 0.5, 0.25, 0.0].map(|gray| d.render(gray)).to_vec()
    };
    let f = fields(&h, id);
    let two = super::gradient(&f, 5);
    assert_eq!(two, mixed(&f), "the bar is Duotone::render from paper to full ink");
    assert_eq!(two[0], [1.0; 3], "paper on the left");

    set(&mut h, id, "type", json!("monotone"));
    let one = super::gradient(&fields(&h, id), 5);
    assert_ne!(one, two, "it follows the type");
    set(&mut h, id, "ink1Color", json!("#ff0000"));
    let f = fields(&h, id);
    let red = super::gradient(&f, 5);
    assert_ne!(red, one, "it follows the colour");
    assert_eq!(red, mixed(&f));
    assert_eq!(red[4], [1.0, 0.0, 0.0], "full red ink on the right");
}

#[test]
fn reset_restores_the_inks_the_dialog_opened_with() {
    let (mut h, id) = harness();
    let opened = fields(&h, id);
    set(&mut h, id, "ink1Name", json!("Changed"));
    set(&mut h, id, "ink1Color", json!("#00ff00"));
    set(&mut h, id, "type", json!("tritone"));
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::ALT));
    h.run_steps(2);
    let at = h.get_by_role_and_label(Role::Button, "Reset").rect().center();
    h.event(egui::Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::ALT });
        h.run_steps(1);
    }
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run_steps(4);
    assert!(is_open(&h, id), "Reset keeps the dialog open");
    let f = fields(&h, id);
    assert_eq!(f.text("type"), opened.text("type"));
    for i in 1..=4 {
        assert_eq!(super::row(&f, i), super::row(&opened, i), "row {i}");
    }
}

#[test]
fn the_rows_are_reached_by_keyboard() {
    let (mut h, _) = harness();
    // Tab goes from row 1's thumbnail through its swatch and name, then row 2's.
    h.get_by_label("Ink 1 Curve").focus();
    h.run_steps(2);
    let order = ["Ink 1 Color", "Ink 1 Name", "Ink 2 Curve", "Ink 2 Color", "Ink 2 Name"];
    for label in order {
        h.key_press(egui::Key::Tab);
        h.run_steps(2);
        assert!(h.get_by_label(label).is_focused(), "Tab reaches {label}");
    }
    // Space on a focused swatch opens its picker.
    h.get_by_label("Ink 2 Color").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Space);
    h.run_steps(4);
    assert!(titles(&h).iter().any(|t| t == "Color Picker (Ink 2 Color)"), "{:?}", titles(&h));
}

#[test]
fn the_command_takes_the_same_inks_directly_and_still_works_without_them() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 8, "height": 8, "mode": "gray"})).unwrap();
    app.run(CMD, json!({"type": "duotone"})).unwrap();
    let inks = app.session.active().unwrap().doc.duotone.clone().unwrap().inks;
    assert_eq!(inks.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["Black", "Warm Brown"], "as before");
    let row = super::InkRow { color: Some([0.2, 0.4, 0.6]), name: "Blue".into(), curve: vec![[0.0, 0.0], [50.0, 70.0], [100.0, 100.0]] };
    let mut f = DialogFields::new();
    f.set("type", FieldValue::Text("monotone".into()));
    super::set_row(&mut f, 1, &row);
    let mut map = serde_json::Map::new();
    super::command_params(CMD, &f, &mut map);
    app.run(CMD, json!({"type": "monotone", "inks": map["inks"]})).unwrap();
    let ink = app.session.active().unwrap().doc.duotone.clone().unwrap().inks.remove(0);
    let byte = |v: f32| f32::from((v * 255.0).round() as u8) / 255.0;
    assert_eq!(ink, DuotoneInk { color: [0.2, 0.4, 0.6].map(byte), ..row.ink() });
}

#[test]
fn sixteen_bit_grayscale_still_has_no_duotone() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 8, "height": 8, "mode": "gray", "depth": 16})).unwrap();
    assert!(app.run(CMD, json!({"type": "duotone"})).is_err(), "Duotone needs 8 bits per channel, as before");
    assert!(!crate::menus::is_enabled(&app, CMD), "and the menu item stays greyed");
}

#[test]
fn ok_after_another_document_became_active_is_refused_and_changes_neither() {
    let (mut h, id) = harness();
    set(&mut h, id, "ink2Color", json!("#ff0000"));
    // Another document becomes active under the dialog (a new one here; the control channel can switch tabs too).
    h.state_mut().run("file.new", json!({"width": 8, "height": 8, "mode": "gray"})).unwrap();
    h.run_steps(2);
    let history = h.state().session.active().unwrap().history.past_len();
    ok(&mut h, id);
    assert!(is_open(&h, id), "OK is refused");
    let alert = alert_text(&h).expect("an alert");
    assert!(alert.contains("another document"), "{alert}");
    let active = h.state().session.active().unwrap();
    assert_eq!((active.doc.mode, active.history.past_len()), (ColorMode::Grayscale, history), "the new document is unchanged");
    assert!(h.state().session.documents().iter().all(|d| d.doc.mode == ColorMode::Grayscale), "so is the one it opened on");
}

/// The canvas preview converts with the inks OK gives: on a Duotone document with the rows unchanged, the document's
/// own ink colour, not the row's 8-bit copy of it.
#[test]
fn the_preview_keeps_the_documents_own_inks_as_ok_does() {
    let (mut h, _) = harness();
    let own = Duotone { inks: vec![DuotoneInk::new("Gray", [0.5; 3]), DuotoneInk::new("Other", [0.3337, 0.2, 0.0])], psd_raw: None };
    let kept = own.clone();
    h.state_mut()
        .session
        .edit("inks", |doc, _| {
            doc.mode = ColorMode::Duotone;
            doc.duotone = Some(kept);
            Ok(())
        })
        .unwrap();
    let ctx = h.ctx.clone();
    let cancel = h.state().framework.dialogs.get::<HostedParamDialog>().map(craft::ui::dialog::StackDialog::id).unwrap();
    crate::dialogs::cancel(h.state_mut(), &ctx, cancel).unwrap();
    let id = crate::filter_dialog::open(h.state_mut(), CMD).unwrap();
    h.run_steps(4);
    assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().is_previewing(), "Preview is on");
    crate::canvas::ensure_filter_preview(h.state_mut(), 0, &ctx);
    let preview = h.state().filter_preview.as_ref().and_then(|p| p.result.clone()).expect("the preview ran");
    assert_eq!(preview.duotone.as_ref().map(|d| d.inks.clone()), Some(own.inks), "the preview shows the document's own inks");
}

#[test]
fn a_type_set_and_changed_again_before_a_frame_does_not_bring_back_a_dropped_ink() {
    let (mut h, id) = harness();
    set(&mut h, id, "ink2Name", json!("Orange"));
    // No frame between the two sets, as a script sends them.
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "type", json!("monotone")).unwrap();
    crate::dialogs::take_results(h.state_mut(), &ctx);
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "type", json!("duotone")).unwrap();
    crate::dialogs::take_results(h.state_mut(), &ctx);
    assert_eq!(super::row(&fields(&h, id), 2), super::InkRow::empty(), "the row comes back empty");
}

/// A Color Picker open from a row's swatch closes when the type drops that row, instead of an OK that writes a colour
/// into a row that is gone.
#[test]
fn the_picker_of_a_dropped_row_closes_with_it() {
    let (mut h, id) = harness();
    set(&mut h, id, "type", json!("tritone"));
    click(&mut h, "Ink 3 Color");
    assert!(picker(&h, id).is_some(), "ink 3 opened its picker");
    set(&mut h, id, "type", json!("duotone"));
    assert!(picker(&h, id).is_none(), "ink 3 is gone, so is its picker");
    assert!(is_open(&h, id));

    // A picker of a row the type keeps stays.
    click(&mut h, "Ink 2 Color");
    assert!(picker(&h, id).is_some());
    set(&mut h, id, "type", json!("tritone"));
    assert!(picker(&h, id).is_some(), "ink 2 is still a row");
}

#[test]
fn automation_cannot_set_a_row_past_the_type_or_a_value_the_row_cannot_hold() {
    let (mut h, id) = harness();
    let ctx = h.ctx.clone();
    let mut try_set = |key: &str, value: Value| h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value);
    assert!(try_set("ink3Color", json!("#ff0000")).is_err(), "Duotone has two inks");
    assert!(try_set("ink1Curve", json!("abc")).is_err());
    assert!(try_set("ink1Curve", json!([[0, 0], [50, 130], [100, 100]])).is_err(), "past 100");
    assert!(try_set("ink1Color", json!("red")).is_err());
    assert!(try_set("ink1Curve", json!([[0, 0], [40, 55], [100, 100]])).is_ok());
}

#[test]
fn ok_unchanged_confirms_an_ink_the_document_holds_with_an_empty_name() {
    let (mut h, id) = harness();
    h.state_mut().run(CMD, json!({"type": "monotone", "inks": [{"name": "", "color": "#336699"}]})).unwrap();
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.cancel_by_id(&ctx, id);
    h.run_steps(2);
    let id = crate::filter_dialog::open(h.state_mut(), CMD).unwrap();
    h.run_steps(4);
    ok(&mut h, id);
    assert!(!is_open(&h, id), "the document's own ink is confirmed as it is");
}

#[test]
fn the_dialog_closes_with_its_document() {
    let (mut h, id) = harness();
    let ctx = h.ctx.clone();
    let doc = h.state().session.active().unwrap().doc.id;
    crate::dialogs::cancel_for_closed(h.state_mut(), &ctx, &[doc]);
    h.run_steps(2);
    assert!(!is_open(&h, id));
}

#[test]
fn the_preview_shows_nothing_ok_would_refuse() {
    let (mut h, id) = harness();
    set(&mut h, id, "type", json!("tritone"));
    let f = fields(&h, id);
    let mut params = serde_json::Map::new();
    assert!(!super::preview_params(h.state(), CMD, &f, &mut params), "ink 3 has no colour yet");
    set(&mut h, id, "ink3Color", json!("#336699"));
    set(&mut h, id, "ink3Name", json!("Blue"));
    assert!(super::preview_params(h.state(), CMD, &fields(&h, id), &mut params));
}

/// A colour as a read of the fields gives it, `[r, g, b]`, and a curve with one point (what the Duotone Curve dialog can
/// leave) can be written back.
#[test]
fn a_value_read_from_the_fields_can_be_written_back() {
    let (mut h, id) = harness();
    let ctx = h.ctx.clone();
    let mut try_set = |key: &str, value: Value| h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value);
    assert!(try_set("ink1Color", json!([0.1, 2.0, 0.3])).is_err(), "past 1");
    assert!(try_set("ink1Curve", json!([[0, 0]])).is_ok(), "one point is a straight curve");
    // A colour the picker wrote, read as the fields give it and written back, is the same colour.
    set(&mut h, id, "ink1Color", json!("#336699"));
    let held = fields(&h, id);
    let read = serde_json::to_value(held.get("ink1Color")).unwrap();
    set(&mut h, id, "ink1Color", json!("#ff0000"));
    set(&mut h, id, "ink1Color", read);
    assert_eq!(super::row(&fields(&h, id), 1).color, super::row(&held, 1).color);
    assert!(super::row(&held, 1).color.is_some());
}

/// A refused OK gives a client that confirms the dialog the reason, as the alert shows it.
#[test]
fn a_refused_ok_tells_a_client_why() {
    let (mut h, id) = harness();
    set(&mut h, id, "type", json!("tritone"));
    let ctx = h.ctx.clone();
    let reason = crate::dialogs::confirm(h.state_mut(), &ctx, id);
    h.run_steps(3);
    let reason = reason.expect_err("ink 3 has no colour");
    assert!(reason.contains("Ink 3") && reason.contains("color"), "{reason}");
}
