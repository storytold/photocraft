//! #27614: the Clone Source panel has Frame Offset (whole frames, -999999 to 999999) and Lock Frame between Reset
//! Transform and Show Overlay. Each slot keeps its own; `cloneSource.set` takes them and `cloneSource.list` shows them.
//! They do not change cloning yet, and the panel and the parameter text say so.

use egui::accesskit::{Role, Toggled};
use egui::{Modifiers, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use photocraft_engine::presets::PresetsExt;
use photocraft_engine::presets::clone_source::CloneSource;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::app::framework::BuildApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const NOTE: &str = "do not change cloning yet";

/// The Clone Source panel over a document, or with none open.
fn panel(document: bool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    if document {
        app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    }
    let mut h = Harness::builder().with_size(vec2(400.0, 900.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                crate::panels::preset_panels::clone_source_panel(app, ui);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn label_of(n: &Node<'_>) -> String {
    n.accesskit_node().label().unwrap_or_default().trim_end_matches(':').to_owned()
}

/// The frame field, whichever of its two names it has.
fn frame_field(h: &H) -> Node<'_> {
    h.query_all_by_role(Role::SpinButton).find(|n| matches!(label_of(n).as_str(), "Frame Offset" | "Frame")).expect("the frame field")
}

fn lock_box(h: &H) -> Node<'_> {
    h.query_all_by_role(Role::CheckBox).find(|n| label_of(n) == "Lock Frame").expect("the Lock Frame checkbox")
}

fn checked(n: &Node<'_>) -> bool {
    n.accesskit_node().toggled() == Some(Toggled::True)
}

/// `text` typed over the frame field, then Enter.
fn type_frames(h: &mut H, text: &str) {
    frame_field(h).click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
}

/// The active slot as `cloneSource.list` reports it.
fn listed(app: &mut PhotocraftApp) -> Value {
    let list = app.run("cloneSource.list", json!({})).unwrap();
    let active = list["active"].as_u64().unwrap() as usize;
    list["sources"][active].clone()
}

fn frames(h: &mut H) -> (Value, Value) {
    let slot = listed(h.state_mut());
    (slot["frameOffset"].clone(), slot["lockFrame"].clone())
}

#[test]
fn frame_offset_and_lock_frame_sit_between_reset_transform_and_show_overlay() {
    let mut h = panel(true);
    let reset = h.get_by_label("Reset Transform").rect().bottom();
    let field = frame_field(&h).rect();
    let lock = lock_box(&h).rect();
    let overlay = h.query_all_by_role(Role::CheckBox).find(|n| label_of(n) == "Show Overlay").expect("Show Overlay").rect().top();
    assert!(reset <= field.top() && field.bottom() <= lock.top() && lock.bottom() <= overlay, "{reset} {field:?} {lock:?} {overlay}");
    assert_eq!(label_of(&frame_field(&h)), "Frame Offset");
    assert_eq!(frame_field(&h).value().as_deref(), Some("0"));
    assert!(!checked(&lock_box(&h)), "Lock Frame is off");
    assert_eq!(frames(&mut h), (json!(0), json!(false)));
}

#[test]
fn frame_offset_is_whole_and_stops_at_999999() {
    let mut h = panel(true);
    // A fraction is typed with the decimal separator the panel's fields read, which the angle shows ("0.0" or "0,0").
    let angle = h.query_all_by_role(Role::SpinButton).find(|n| label_of(n) == "A").and_then(|n| n.value()).unwrap_or_default();
    let separator = angle.chars().find(|c| !c.is_ascii_digit() && *c != '-').unwrap_or('.');
    let half = format!("2{separator}5");
    for (typed, kept) in [("99999999", 999_999), ("-99999999", -999_999), (half.as_str(), 3), ("-12", -12)] {
        type_frames(&mut h, typed);
        assert_eq!(frames(&mut h).0, json!(kept), "{typed}");
        assert_eq!(frame_field(&h).value(), Some(kept.to_string()), "{typed}: shown");
    }
    let mut s = photocraft_engine::session();
    for (sent, kept) in [(json!(99_999_999), 999_999), (json!(-99_999_999), -999_999), (json!(2.5), 3), (json!(1e300), 999_999), (json!(-0.4), 0)] {
        let reply = s.execute("cloneSource.set", json!({"frameOffset": sent})).unwrap();
        assert_eq!(reply["frameOffset"], json!(kept), "{sent}");
    }
}

#[test]
fn the_field_reads_frame_while_lock_frame_is_on() {
    let mut h = panel(true);
    type_frames(&mut h, "40");
    lock_box(&h).click();
    h.run_steps(4);
    assert_eq!(frames(&mut h), (json!(40), json!(true)));
    assert!(checked(&lock_box(&h)));
    assert_eq!(label_of(&frame_field(&h)), "Frame", "the accessible name");
    assert!(h.query_by_label("Frame Offset").is_none() && h.query_by_label("Frame Offset:").is_none(), "no visible Frame Offset label");
    assert_eq!(frame_field(&h).value().as_deref(), Some("40"), "the number stays");
    lock_box(&h).click();
    h.run_steps(4);
    assert_eq!(frames(&mut h), (json!(40), json!(false)));
    assert_eq!(label_of(&frame_field(&h)), "Frame Offset");
    assert_eq!(frame_field(&h).value().as_deref(), Some("40"));
}

#[test]
fn clone_source_set_and_list_carry_frame_offset_and_lock_frame() {
    let mut s = photocraft_engine::session();
    let reply = s.execute("cloneSource.set", json!({"frameOffset": 7, "lockFrame": true})).unwrap();
    assert_eq!((reply["frameOffset"].clone(), reply["lockFrame"].clone()), (json!(7), json!(true)));
    let list = s.execute("cloneSource.list", json!({})).unwrap();
    assert_eq!((list["sources"][0]["frameOffset"].clone(), list["sources"][0]["lockFrame"].clone()), (json!(7), json!(true)));
    assert_eq!(list["sources"][1]["frameOffset"], json!(0));
    let params = |id: &str| photocraft_engine::commands::find(id).expect(id).params;
    for key in ["frameOffset", "lockFrame"] {
        assert!(params("cloneSource.set").contains(key), "cloneSource.set names {key}");
        assert!(params("cloneSource.list").contains(key), "cloneSource.list names {key}");
    }
}

#[test]
fn each_source_keeps_its_own_frame_values() {
    let mut h = panel(true);
    type_frames(&mut h, "5");
    h.state_mut().run("cloneSource.select", json!({"index": 2})).unwrap();
    h.run_steps(4);
    assert_eq!(frame_field(&h).value().as_deref(), Some("0"), "the third source has its own");
    type_frames(&mut h, "-7");
    lock_box(&h).click();
    h.run_steps(4);
    h.state_mut().run("cloneSource.select", json!({"index": 0})).unwrap();
    h.run_steps(4);
    assert_eq!(frame_field(&h).value().as_deref(), Some("5"));
    assert!(!checked(&lock_box(&h)));
    assert_eq!(label_of(&frame_field(&h)), "Frame Offset");
    let list = h.state_mut().run("cloneSource.list", json!({})).unwrap();
    assert_eq!((list["sources"][2]["frameOffset"].clone(), list["sources"][2]["lockFrame"].clone()), (json!(-7), json!(true)));
}

#[test]
fn a_slot_saved_before_loads_zero_and_off() {
    let old = json!({"source": [1.0, 2.0], "anchor": null, "layer": null, "scale": [100.0, 100.0], "rotation": 0.0, "flip_h": false, "flip_v": false});
    let slot: CloneSource = serde_json::from_value(old).unwrap();
    let saved = serde_json::to_value(&slot).unwrap();
    assert_eq!((saved["frame_offset"].clone(), saved["lock_frame"].clone()), (json!(0), json!(false)));
    assert_eq!(serde_json::to_value(CloneSource::default()).unwrap()["frame_offset"], json!(0));
}

#[test]
fn reset_transform_keeps_frame_offset_and_lock_frame() {
    let mut h = panel(true);
    h.state_mut().run("cloneSource.set", json!({"frameOffset": 12, "lockFrame": true, "rotation": 30, "flipH": true})).unwrap();
    h.run_steps(2);
    h.get_by_label("Reset Transform").click();
    h.run_steps(4);
    let slot = listed(h.state_mut());
    assert_eq!((slot["rotation"].clone(), slot["flipH"].clone()), (json!(0.0), json!(false)), "the transform was reset");
    assert_eq!(frames(&mut h), (json!(12), json!(true)));
}

#[test]
fn the_panel_says_the_frame_settings_do_not_change_cloning_yet() {
    let h = panel(true);
    let note = h.query_all_by_role(Role::Label).find(|n| label_of(n).contains(NOTE));
    assert!(note.is_some_and(|n| n.rect().top() >= lock_box(&h).rect().top()), "a note under the rows says so");
    let params = photocraft_engine::commands::find("cloneSource.set").unwrap().params;
    assert!(params.contains("do not affect cloning yet"), "{params}");
}

/// The layer's pixels after a Clone Stamp or Healing Brush stroke from the active slot, with the slot's frame settings
/// set to `frame_offset` and `lock_frame` first.
fn stroke_pixels(command: &str, frame_offset: i32, lock_frame: bool) -> Vec<[u8; 4]> {
    let mut s = photocraft_engine::session();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 12, "height": 6})).unwrap();
    s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("cloneSource.set", json!({"source": [16, 12], "frameOffset": frame_offset, "lockFrame": lock_frame})).unwrap();
    s.execute(command, json!({"points": [[44, 40], [50, 44]], "size": 20, "hardness": 100})).unwrap();
    let st = s.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    (0..64).flat_map(|y| (0..64).map(move |x| (x, y))).map(|(x, y)| surface.rgba(x, y).map(|v| (v * 255.0).round() as u8)).collect()
}

#[test]
fn clone_and_healing_strokes_ignore_the_frame_settings() {
    for command in ["paint.cloneStamp", "paint.healingBrush"] {
        let plain = stroke_pixels(command, 0, false);
        // The red patch is at x 10..22; the stroke paints around (44, 40). Only the stroke can change pixels from x 30.
        let painted = plain.iter().enumerate().filter(|(i, _)| i % 64 >= 30).any(|(_, p)| p[..3] != [255, 255, 255]);
        assert!(painted, "{command} painted the destination");
        assert_eq!(stroke_pixels(command, 12, true), plain, "{command}");
        assert_eq!(stroke_pixels(command, -999_999, false), plain, "{command}");
    }
}

#[test]
fn frame_settings_add_no_history_and_work_without_a_document() {
    let mut h = panel(true);
    let past = h.state().session.active().unwrap().history.past_len();
    type_frames(&mut h, "3");
    lock_box(&h).click();
    h.run_steps(4);
    assert_eq!(frames(&mut h), (json!(3), json!(true)));
    assert_eq!(h.state().session.active().unwrap().history.past_len(), past, "no History state");

    let mut h = panel(false);
    assert!(h.state().session.active().is_none());
    type_frames(&mut h, "9");
    lock_box(&h).click();
    h.run_steps(4);
    assert_eq!(frames(&mut h), (json!(9), json!(true)), "enabled with no document open");
}

#[test]
fn frame_offset_and_lock_frame_work_by_keyboard() {
    let mut h = panel(true);
    frame_field(&h).focus();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text("21".into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(frames(&mut h).0, json!(21));
    // Tab moves on to Lock Frame; Space switches it.
    frame_field(&h).focus();
    h.run_steps(2);
    h.key_press(egui::Key::Tab);
    h.run_steps(2);
    assert!(lock_box(&h).is_focused(), "Tab reaches Lock Frame");
    h.key_press(egui::Key::Space);
    h.run_steps(4);
    assert_eq!(frames(&mut h), (json!(21), json!(true)));
}

#[test]
fn bad_frame_params_are_refused_or_ignored_without_a_panic() {
    let mut s = photocraft_engine::session();
    s.execute("cloneSource.set", json!({"frameOffset": 4, "lockFrame": true})).unwrap();
    s.execute("cloneSource.set", json!({"frameOffset": null})).expect("null leaves the value alone");
    for params in [json!({"frameOffset": "x"}), json!({"frameOffset": [1]}), json!({"lockFrame": 3}), json!({"lockFrame": "yes"})] {
        assert!(s.execute("cloneSource.set", params.clone()).is_err(), "a wrong type is refused: {params}");
    }
    let slot = s.presets().clone.active().clone();
    let reply = s.execute("cloneSource.list", json!({})).unwrap();
    assert_eq!((reply["sources"][0]["frameOffset"].clone(), reply["sources"][0]["lockFrame"].clone()), (json!(4), json!(true)), "the values stay");
    assert_eq!(slot.rotation, 0.0);
}

#[test]
fn switching_lock_frame_keeps_the_fields_focus_and_a_typed_draft() {
    let mut h = panel(true);
    frame_field(&h).focus();
    h.run_steps(2);
    h.event(egui::Event::Text("7".into()));
    h.run_steps(2);
    h.state_mut().run("cloneSource.set", json!({"lockFrame": true})).unwrap();
    h.run_steps(4);
    assert!(frame_field(&h).is_focused(), "the field, now named Frame, keeps the keyboard");
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(frames(&mut h), (json!(7), json!(true)), "the half-typed value lands");
}
