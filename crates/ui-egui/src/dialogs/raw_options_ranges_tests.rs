//! Raw Options holds Width, Height and Header Size to what the file can hold (#29368).

use super::*;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

type H = Harness<'static, Box<PhotocraftApp>>;

/// Raw Options open over a file of `len` bytes.
fn dialog_for(len: u64) -> (H, DialogId) {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let mut h = Harness::<'static, Box<PhotocraftApp>>::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(900.0, 800.0))
        .build_ui_state(|ui: &mut egui::Ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    let id = open(h.state_mut(), json!({"path": "notes.txt", "as": "raw"}), "notes.txt", len);
    h.run_steps(3);
    (h, id)
}

/// The value of `key` in the dialog `id`.
fn value(h: &H, id: DialogId, key: &str) -> Option<i64> {
    h.state().framework.dialogs.open_dialogs().iter().find(|d| d.id == id)?.fields.as_ref()?.get(key)?.as_i64()
}

/// Types `text` over the number field `label`, leaves it with Tab, and closes the range alert, returning its message.
fn type_past(h: &mut H, label: &str, text: &str) -> String {
    h.get_by_role_and_label(Role::SpinButton, label).click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.get_by_role_and_label(Role::SpinButton, label).type_text(text);
    h.run_steps(2);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
    let open = h.state().framework.dialogs.open_dialogs();
    let message = open.iter().find_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).expect("a range alert");
    h.get_by_role(Role::AlertDialog).get_by_label("OK").click();
    h.run_steps(4);
    message
}

#[test]
fn a_size_the_file_cannot_hold_takes_the_closest_value_and_says_so() {
    let (mut h, id) = dialog_for(16);
    for (label, key, typed, want) in [
        ("Width (pixels)", "width", "0", 1),
        ("Width (pixels)", "width", "99999", 16),
        ("Height (pixels)", "height", "0", 1),
        ("Height (pixels)", "height", "99999", 16),
        ("Size (bytes)", "header", "99999", 15),
    ] {
        let message = type_past(&mut h, label, typed);
        assert!(message.contains(if key == "header" { "between 0 and 15 " } else { "between 1 and 16 " }), "{label} {typed}: {message}");
        assert_eq!(value(&h, id, key), Some(want), "{label} {typed}");
    }
}

#[test]
fn a_large_file_keeps_the_side_limit_and_a_header_up_to_its_last_byte() {
    let len = u64::from(MAX_SIDE) + 100;
    let (mut h, id) = dialog_for(len);
    for (label, key) in [("Width (pixels)", "width"), ("Height (pixels)", "height")] {
        type_past(&mut h, label, "999999");
        assert_eq!(value(&h, id, key), Some(i64::from(MAX_SIDE)), "{label}");
    }
    type_past(&mut h, "Size (bytes)", "999999");
    assert_eq!(value(&h, id, "header"), i64::try_from(len - 1).ok());
}

#[test]
fn a_file_with_no_proposed_size_opens_without_one() {
    // 17 bytes make no square, and an empty file has no size at all.
    for len in [17, 0] {
        let (h, id) = dialog_for(len);
        assert_eq!([value(&h, id, "width"), value(&h, id, "height")], [Some(0), Some(0)], "{len} bytes");
    }
}
