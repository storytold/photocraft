//! #28268: Layer > New Adjustment Layer has the reference application's letters. A letter one entry holds opens its New
//! Layer dialog, the L of Light and Levels moves between the two until Enter runs one, and a greyed entry's does nothing.

use craft::host::target::Os;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::shortcut_dispatch::tests::app_harness;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The letters measured in the reference application.
const MEASURED: [(&str, Option<&str>); 18] = [
    ("Light…", Some("L")),
    ("Color and vibrance…", Some("R")),
    ("Clarity and dehaze…", Some("C")),
    ("Grain…", Some("G")),
    ("Levels…", Some("L")),
    ("Curves…", Some("V")),
    ("Exposure…", Some("E")),
    ("Hue/Saturation…", Some("H")),
    ("Color Balance…", Some("B")),
    ("Black & White…", Some("K")),
    ("Photo Filter…", Some("F")),
    ("Channel Mixer…", Some("X")),
    ("Color Lookup…", None),
    ("Selective Color…", Some("S")),
    ("Invert…", Some("I")),
    ("Posterize…", Some("P")),
    ("Threshold…", Some("T")),
    ("Gradient Map…", Some("M")),
];

/// A small document in `mode`, with Layer > New Adjustment Layer opened by Alt+L, J.
fn open_submenu(mode: Option<&str>) -> Result<H, String> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48}))?;
    if let Some(mode) = mode {
        app.run(mode, json!({}))?;
    }
    craft::ui::testing::windows::set_os(app.ctx(), Os::Windows);
    let mut h = app_harness(app);
    // Tall enough for the whole Layer menu: the submenu of a row scrolled out of view closes again.
    h.set_size(egui::vec2(1440.0, 1400.0));
    h.run_steps(4);
    let key = |pressed| Event::Key { key: Key::L, physical_key: Some(Key::L), pressed, repeat: false, modifiers: Modifiers::ALT };
    h.input_mut().events.extend([Event::ModifiersChanged(Modifiers::ALT), key(true), key(false)]);
    h.run_steps(2);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(4);
    press(&mut h, Key::J, "j");
    assert!(h.query_by_label("Posterize…").is_some(), "Alt+L, J opens New Adjustment Layer");
    Ok(h)
}

/// Presses and releases `key`, with the text it types when it types any.
fn press(h: &mut H, key: Key, typed: &str) {
    let event = |pressed| Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: Modifiers::NONE };
    // The key and its text come in one frame, as a keyboard sends them.
    let text = (!typed.is_empty()).then(|| Event::Text(typed.into()));
    h.input_mut().events.extend([event(true)].into_iter().chain(text));
    h.run_steps(1);
    h.event(event(false));
    h.run_steps(6);
}

fn access_key(h: &H, label: &str) -> Option<String> {
    h.get_by_role_and_label(Role::MenuItem, label).accesskit_node().data().access_key().map(str::to_owned)
}

fn focused(h: &H, label: &str) -> bool {
    h.get_by_role_and_label(Role::MenuItem, label).is_focused()
}

/// The name the open New Layer dialog offers, `None` with no dialog.
fn dialog_name(h: &H) -> Option<String> {
    h.state().dialog_open().then(|| h.get_by_role_and_label(Role::TextInput, "Name").value().unwrap_or_default())
}

#[test]
fn a_letter_opens_its_entry_and_the_shared_l_moves_between_light_and_levels() -> Result<(), String> {
    let _english = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = open_submenu(None)?;
    for (label, letter) in MEASURED {
        assert_eq!(access_key(&h, label).as_deref(), letter, "{label}");
    }
    let extra = access_key(&h, "Brightness/Contrast…");
    assert!(MEASURED.iter().all(|(_, letter)| *letter != extra.as_deref()), "Brightness/Contrast holds another entry's letter: {extra:?}");
    // Opened with J, the first entry is highlighted already.
    assert!(focused(&h, "Light…"));
    for entry in ["Levels…", "Light…", "Levels…"] {
        press(&mut h, Key::L, "l");
        assert_eq!(dialog_name(&h), None, "L runs nothing");
        assert!(focused(&h, entry), "L moves to {entry}");
    }
    press(&mut h, Key::Enter, "");
    assert_eq!(dialog_name(&h).as_deref(), Some("Levels 1"), "Enter runs the highlighted entry");

    let mut h = open_submenu(None)?;
    press(&mut h, Key::V, "v");
    assert_eq!(dialog_name(&h).as_deref(), Some("Curves 1"), "V runs Curves");
    Ok(())
}

#[test]
fn a_greyed_entrys_letter_leaves_the_submenu_open() -> Result<(), String> {
    let _english = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = open_submenu(Some("image.mode.grayscale"))?;
    assert!(h.get_by_role_and_label(Role::MenuItem, "Color and vibrance…").accesskit_node().is_disabled());
    press(&mut h, Key::R, "r");
    assert_eq!(dialog_name(&h), None, "R opens nothing");
    assert!(h.query_by_label("Posterize…").is_some(), "the submenu stays open");
    Ok(())
}
