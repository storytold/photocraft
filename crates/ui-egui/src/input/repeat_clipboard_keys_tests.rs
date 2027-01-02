//! Every ⌘V and ⌘C pastes and copies, not only the first (#17855).
//!
//! On the Mac the menu bar takes ⌘V's key-down as Edit › Paste's key equivalent and asks the window for the clipboard,
//! which comes back as a Paste event in the next frame; ⌘C's comes back as a Copy event. egui-winit never saw the
//! key-down, so it drops the key-up as well. `clipboard_keys` reads a clipboard event as the chord's press for the
//! pixel commands. With no release after it, the runtime kept the key held and read the next ⌘V as a repeat, which
//! runs no command: one paste, then nothing until a focus change or a right Option press forgot the held keys.

use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::shortcut_dispatch::tests::app_harness;

/// A document with a marquee selection over painted pixels, and no panels around it.
fn painted() -> Box<PhotocraftApp> {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({"name": "paint"})).unwrap();
    s.execute("select.rect", json!({"x": 8, "y": 8, "width": 20, "height": 16})).unwrap();
    s.execute("edit.fill", json!({"color": "#3070c0"})).unwrap();
    let mut app = PhotocraftApp::new(s, crate::Services::default());
    crate::panel_docking::probe::only_documents(&mut app);
    app
}

fn layers(h: &Harness<'static, Box<PhotocraftApp>>) -> usize {
    h.state().session.active().map_or(0, |d| d.doc.layers.len())
}

/// One chord as the Mac menu bar delivers it: ⌘ goes down, the clipboard event stands for the chord (no key events:
/// AppKit took the key-down and egui-winit drops its key-up), ⌘ comes up.
fn chord(h: &mut Harness<'static, Box<PhotocraftApp>>, event: egui::Event) {
    h.input_mut().events.extend([egui::Event::ModifiersChanged(Modifiers::COMMAND), event, egui::Event::ModifiersChanged(Modifiers::NONE)]);
    h.run_steps(3);
}

#[test]
fn every_menu_paste_pastes() {
    let mut h = app_harness(painted());
    h.state_mut().run("edit.copy", json!({})).unwrap();
    let before = layers(&h);
    for n in 1..=3 {
        chord(&mut h, egui::Event::Paste(String::new()));
        assert_eq!(layers(&h), before + n, "⌘V number {n} pastes");
    }
}

#[test]
fn every_menu_copy_copies() {
    let mut h = app_harness(painted());
    for n in 1..=3 {
        *h.state_mut().session.clipboard = None;
        chord(&mut h, egui::Event::Copy);
        assert!(h.state().session.clipboard.is_some(), "⌘C number {n} copies");
    }
}
