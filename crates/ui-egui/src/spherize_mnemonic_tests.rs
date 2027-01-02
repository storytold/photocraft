//! #32053: Alt+A focuses Spherize's Amount field with its text selected, underlines the A while Alt
//! is held, keeps Alt -> Reset, and leaves macOS and other dialogs unchanged.

use craft::host::target::Os;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;

type H = Harness<'static, Box<PhotocraftApp>>;

fn open_dialog(os: Os, cmd: &str) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    let mut h = app_harness(app);
    craft::ui::testing::windows::set_os(&h.ctx, os);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, cmd, json!({})).unwrap();
    h.run_steps(6);
    assert!(h.state().dialog_open());
    h
}

fn press_alt_a(h: &mut H) {
    h.input_mut().events.extend([
        Event::ModifiersChanged(Modifiers::ALT),
        Event::Key { key: Key::A, physical_key: Some(Key::A), pressed: true, repeat: false, modifiers: Modifiers::ALT },
        Event::Text("a".into()),
    ]);
    h.run_steps(2);
    h.input_mut().events.extend([
        Event::Key { key: Key::A, physical_key: Some(Key::A), pressed: false, repeat: false, modifiers: Modifiers::ALT },
        Event::ModifiersChanged(Modifiers::NONE),
    ]);
    h.run_steps(4);
}

fn underlined(h: &H) -> Vec<(usize, String, String)> {
    let mut found = Vec::new();
    for clipped in &h.output().shapes {
        if let egui::epaint::Shape::Text(text) = &clipped.shape {
            let job = &text.galley.job;
            for section in job.sections.iter().filter(|s| !s.format.underline.is_empty()) {
                let (start, end) = (section.byte_range.start.0, section.byte_range.end.0);
                found.push((start, job.text[start..end].to_owned(), job.text.clone()));
            }
        }
    }
    found
}

#[test]
fn spherize_alt_a_focuses_amount_field_with_text_selected_and_underlines_while_alt_held() {
    let mut h = open_dialog(Os::Windows, "filter.distort.spherize");

    // No underline before Alt; Mode focused first or move focus away from Amount field.
    assert!(underlined(&h).is_empty(), "no underline without Alt");
    h.get_by_role_and_label(Role::ComboBox, "Mode").click();
    h.run_steps(2);
    assert!(!h.get_by_role_and_label(Role::SpinButton, "Amount").is_focused());

    // Holding Alt underlines only Amount's 'A' and switches Cancel -> Reset.
    h.event(Event::ModifiersChanged(Modifiers::ALT));
    h.run_steps(2);
    let shown = underlined(&h);
    assert!(shown.iter().any(|(at, ch, text)| *at == 0 && ch == "A" && text.starts_with("Amount")), "expected Amount 'A' underline, got {shown:?}");
    assert!(!shown.iter().any(|(_, _, text)| text.starts_with("Mode")), "Mode has no underline: {shown:?}");
    assert!(h.query_by_role_and_label(Role::Button, "Reset").is_some(), "holding Alt turns Cancel into Reset");
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(2);
    assert!(underlined(&h).is_empty(), "underline disappears when Alt is released");

    // Alt+A focuses the Amount SpinButton (not Slider) with text selected so typing replaces it.
    press_alt_a(&mut h);
    assert!(h.get_by_role_and_label(Role::SpinButton, "Amount").is_focused(), "Amount SpinButton should have focus");
    assert!(!h.get_by_role_and_label(Role::Slider, "Amount").is_focused(), "Slider should not have focus");

    h.event(egui::Event::Text("42".into()));
    h.run_steps(1);
    h.key_press(Key::Tab);
    h.run_steps(4);
    assert_eq!(h.get_by_role_and_label(Role::SpinButton, "Amount").accesskit_node().value().as_deref(), Some("42 %"));
}

#[test]
fn spherize_mnemonic_is_inactive_on_macos_and_absent_from_other_dialogs() {
    let mut mac = open_dialog(Os::Mac, "filter.distort.spherize");
    mac.get_by_role_and_label(Role::ComboBox, "Mode").click();
    mac.run_steps(2);
    mac.event(Event::ModifiersChanged(Modifiers::ALT));
    mac.run_steps(2);
    assert!(underlined(&mac).is_empty(), "macOS should not underline mnemonics");
    press_alt_a(&mut mac);
    assert!(!mac.get_by_role_and_label(Role::SpinButton, "Amount").is_focused(), "macOS Option+A must not focus Amount");

    // Unsharp Mask has an Amount row too, so only the command check keeps the binding off it.
    for cmd in ["filter.blur.gaussianBlur", "filter.sharpen.unsharpMask"] {
        let mut other = open_dialog(Os::Windows, cmd);
        other.event(Event::ModifiersChanged(Modifiers::ALT));
        other.run_steps(2);
        assert!(underlined(&other).is_empty(), "{cmd} keeps no underline while Alt is held");
    }
}
