//! #18168: the New Layer dialog's Alt+letter access keys, as in the reference application: Alt+P toggles and focuses
//! the clipping box, Alt+N reaches the neutral fill box when it is enabled and the Name field otherwise, Alt+C, Alt+M
//! and Alt+O focus Color, Mode and Opacity, and the labels underline their letters while Alt is held.

use craft::host::target::Os;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::BlendMode;
use serde_json::{Value, json};

use super::COMMAND;
use super::testing::{fields, set, top};
use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;

type H = Harness<'static, Box<PhotocraftApp>>;

const CLIP: &str = "Use previous layer to create clipping mask";
const NEUTRAL: &str = "Fill with neutral color";

/// The New Layer dialog open over a document on Windows, in `mode` when given.
fn dialog(mode: Option<BlendMode>) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    let mut h = app_harness(app);
    craft::ui::testing::windows::set_os(&h.ctx, Os::Windows);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
    if let Some(mode) = mode {
        let id = top(h.state());
        set(h.state_mut(), id, "mode", json!(mode.key())).unwrap();
    }
    h.run_steps(6);
    assert!(h.state().dialog_open(), "the New Layer dialog is open");
    h
}

/// Alt with `key`, as a keyboard sends it: the press and the letter it types arrive in one frame, as egui-winit reports
/// them from one key event (queued raw: `Harness::event` would hand them to separate frames).
fn alt(h: &mut H, key: Key, typed: &str) {
    h.input_mut().events.extend([
        Event::ModifiersChanged(Modifiers::ALT),
        Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers: Modifiers::ALT },
        Event::Text(typed.into()),
    ]);
    h.run_steps(2);
    h.input_mut().events.extend([
        Event::Key { key, physical_key: Some(key), pressed: false, repeat: false, modifiers: Modifiers::ALT },
        Event::ModifiersChanged(Modifiers::NONE),
    ]);
    h.run_steps(4);
}

/// The dialog's value `key` as JSON: a check box's tick, a choice's id or a field's text or number.
fn field(h: &H, key: &str) -> Option<Value> {
    let f = fields(h.state(), top(h.state()));
    f.bool(key).map(Value::from).or_else(|| f.text(key).map(Value::from)).or_else(|| f.number(key).map(Value::from))
}

fn focused(h: &H, role: Role, label: &str) -> bool {
    // The options bar behind the dialog has an Opacity field of its own, hidden under the modal.
    h.query_all_by_role_and_label(role, label).any(|node| node.is_focused())
}

#[test]
fn alt_p_toggles_the_clipping_box_and_focuses_it() {
    let mut h = dialog(None);
    let name = field(&h, "name");
    alt(&mut h, Key::P, "p");
    assert_eq!(field(&h, "clipToPrevious"), Some(json!(true)), "Alt+P ticks the clipping box");
    assert!(focused(&h, Role::CheckBox, CLIP), "Alt+P moves the keyboard focus to the clipping box");
    assert_eq!(field(&h, "name"), name, "Alt+P types nothing into the Name field it leaves");
    alt(&mut h, Key::P, "p");
    assert_eq!(field(&h, "clipToPrevious"), Some(json!(false)), "a second Alt+P unticks it");
    assert!(focused(&h, Role::CheckBox, CLIP), "the clipping box keeps the focus");
    assert!(h.state().dialog_open(), "the keys leave the dialog open");
}

#[test]
fn alt_n_reaches_the_neutral_box_only_while_it_is_enabled() {
    let mut h = dialog(None);
    alt(&mut h, Key::C, "c");
    assert!(focused(&h, Role::ComboBox, "Color"), "Alt+C focuses Color");
    alt(&mut h, Key::N, "n");
    assert!(focused(&h, Role::TextInput, "Name"), "with mode Normal the neutral box is greyed: Alt+N focuses Name");
    assert_eq!(field(&h, "fillNeutral"), Some(json!(false)), "the greyed box stays unticked");

    let mut h = dialog(Some(BlendMode::Multiply));
    assert!(focused(&h, Role::TextInput, "Name"), "the dialog opens on Name");
    alt(&mut h, Key::N, "n");
    assert_eq!(field(&h, "fillNeutral"), Some(json!(true)), "with mode Multiply Alt+N from Name ticks the neutral box");
    assert!(focused(&h, Role::CheckBox, NEUTRAL), "and focuses it");
    alt(&mut h, Key::N, "n");
    assert!(focused(&h, Role::TextInput, "Name"), "from the neutral box Alt+N goes back to Name");
    assert_eq!(field(&h, "fillNeutral"), Some(json!(true)), "leaving the box does not untick it");
}

#[test]
fn plain_letters_still_type_into_name() {
    let mut h = dialog(None);
    assert!(focused(&h, Role::TextInput, "Name"), "the dialog opens on Name");
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text("pond".into()));
    h.run_steps(2);
    assert_eq!(field(&h, "name"), Some(json!("pond")), "letters without Alt type into Name");
    assert_eq!(field(&h, "clipToPrevious"), Some(json!(false)), "a plain p does not tick the clipping box");
    assert!(focused(&h, Role::TextInput, "Name"), "and Name keeps the focus");
    alt(&mut h, Key::P, "p");
    assert_eq!(field(&h, "name"), Some(json!("pond")), "Alt+P types nothing into Name");
    assert!(focused(&h, Role::CheckBox, CLIP), "Alt+P moves the focus to the clipping box");
}

#[test]
fn alt_m_and_alt_o_focus_mode_and_opacity_without_changing_them() {
    let mut h = dialog(None);
    let (mode, opacity) = (field(&h, "mode"), field(&h, "opacity"));
    alt(&mut h, Key::M, "m");
    assert!(focused(&h, Role::ComboBox, "Mode"), "Alt+M focuses Mode");
    alt(&mut h, Key::O, "o");
    assert!(focused(&h, Role::SpinButton, "Opacity"), "Alt+O focuses Opacity");
    assert_eq!((field(&h, "mode"), field(&h, "opacity")), (mode, opacity), "the keys only move the focus");
}

/// The underlined pieces of the last frame's text: each piece's byte offset in its text, the piece and the text.
fn underlined(h: &H) -> Vec<(usize, String, String)> {
    let mut found = Vec::new();
    for clipped in &h.output().shapes {
        if let egui::epaint::Shape::Text(text) = &clipped.shape {
            let job = &text.galley.job;
            for section in job.sections.iter().filter(|section| !section.format.underline.is_empty()) {
                let (start, end) = (section.byte_range.start.0, section.byte_range.end.0);
                found.push((start, job.text[start..end].to_owned(), job.text.clone()));
            }
        }
    }
    found
}

#[test]
fn the_labels_underline_their_letters_while_alt_is_held() {
    let mut h = dialog(None);
    let none = underlined(&h);
    h.event(Event::ModifiersChanged(Modifiers::ALT));
    h.run_steps(2);
    let shown = underlined(&h);
    let clip = CLIP.find("clipping").expect("the clipping word");
    let (at, letter, _) = shown.iter().find(|(_, _, text)| text == CLIP).expect("the clipping label underlines a letter while Alt is held");
    assert_eq!((*at, letter.as_str()), (clip + 3, "p"), "on the first p of clipping, not the p of previous");
    for (letter, label) in [("N", "Name"), ("C", "Color"), ("M", "Mode"), ("O", "Opacity")] {
        assert!(shown.iter().any(|(_, l, text)| l == letter && text.starts_with(label)), "{label} underlines {letter}: {shown:?}");
    }
    assert!(!shown.iter().any(|(_, _, text)| text == NEUTRAL), "with mode Normal the greyed neutral box shows no key: {shown:?}");
    assert!(!none.iter().any(|(_, _, text)| text == CLIP), "no underline without Alt");

    // With mode Multiply the neutral box is enabled and underlines its n.
    let mut h = dialog(Some(BlendMode::Multiply));
    h.event(Event::ModifiersChanged(Modifiers::ALT));
    h.run_steps(2);
    let shown = underlined(&h);
    assert!(shown.iter().any(|(_, l, text)| l == "n" && text == NEUTRAL), "the enabled neutral box underlines n: {shown:?}");
}
