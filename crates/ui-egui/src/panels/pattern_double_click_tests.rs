//! A double click on a pattern in the Patterns panel does what a single click does, then opens the rename for that
//! pattern. It adds no fill layer. A double click on a group row keeps what it did before.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::patterns_panel;
use super::test_rig::panel_only;
use crate::PhotocraftApp;

const PATTERN: &str = "Checkerboard";
const GROUP: &str = "Geometric";

type H = Harness<'static, Box<PhotocraftApp>>;

/// A new document (its Background active) and the Patterns panel open.
fn panel() -> Result<H, String> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48}))?;
    Ok(panel_only(app, vec2(360.0, 700.0), patterns_panel))
}

fn press(h: &mut H, at: Pos2, pressed: bool) {
    h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(1);
}

fn click(h: &mut H, label: &str, times: usize) {
    // A group's name also heads the panel: take its row button.
    let at = match h.query_by_role_and_label(Role::Button, label) {
        Some(node) => node.rect().center(),
        None => h.get_by_label(label).rect().center(),
    };
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    for _ in 0..times {
        press(h, at, true);
        press(h, at, false);
    }
    h.run_steps(3);
}

fn layers(h: &H) -> usize {
    h.state().session.active().map_or(0, |entry| entry.doc.layers.len())
}

/// The text of the focused text field: the rename, once one is open.
fn rename_field(h: &H) -> Option<String> {
    h.query_all_by_role(Role::TextInput).find(|node| node.accesskit_node().is_focused()).and_then(|node| node.accesskit_node().value())
}

/// The panel's selected pattern row.
fn selected(h: &H) -> Option<String> {
    h.state().ui.presets_ui.selected.get("patterns").cloned()
}

#[test]
fn a_double_click_opens_the_rename_without_adding_a_layer() -> Result<(), String> {
    let mut h = panel()?;
    let before = layers(&h);
    assert_eq!(rename_field(&h), None, "no rename is open at first");

    click(&mut h, PATTERN, 2);
    assert_eq!(layers(&h), before, "no fill layer is added");
    assert!(selected(&h).is_some(), "the double click selected the pattern, as a single click does");
    assert_eq!(rename_field(&h).as_deref(), Some(PATTERN), "the rename of that pattern is open");

    let id = selected(&h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text("Renamed".into()));
    h.run_steps(1);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(h.state().session.patterns.items.iter().any(|p| Some(&p.id) == id.as_ref() && p.name == "Renamed"), "the rename is committed");
    assert_eq!(selected(&h), id, "the renamed pattern stays selected");
    Ok(())
}

#[test]
fn a_single_click_opens_no_rename_and_adds_no_layer() -> Result<(), String> {
    let mut h = panel()?;
    let before = layers(&h);
    click(&mut h, PATTERN, 1);
    assert!(selected(&h).is_some());
    assert_eq!(rename_field(&h), None);
    assert_eq!(layers(&h), before);
    Ok(())
}

/// The Patterns and Gradients commands open their panels in the window, and a floating panel's rows take a double click.
#[test]
fn the_window_commands_open_the_patterns_and_gradients_panels() -> Result<(), String> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48}))?;
    crate::panels::panel_docking::probe::only_documents(&mut app);
    let mut h = crate::input::shortcut_dispatch::tests::app_harness(app);
    let ctx = h.ctx.clone();
    for (panel, preset) in [("gradients", "Black, White"), ("patterns", PATTERN)] {
        assert!(h.query_by_label(preset).is_none(), "{panel} is closed at first");
        crate::menus::invoke(h.state_mut(), &ctx, &format!("window.panel.{panel}"), json!({"show": true}))?;
        h.run_steps(6);
        assert!(h.query_by_label(preset).is_some(), "{panel} shows its presets");
        crate::menus::invoke(h.state_mut(), &ctx, "window.panel.float", json!({"panel": panel}))?;
        h.run_steps(6);
        click(&mut h, preset, 2);
        assert_eq!(rename_field(&h).as_deref(), Some(preset), "{panel}, floating");
        h.key_press(Key::Escape);
        h.run_steps(20);
    }
    Ok(())
}

/// Not measured in the reference: a double click on a group row keeps what it did before.
#[test]
fn a_double_click_on_a_group_row_opens_no_rename_and_changes_no_document() -> Result<(), String> {
    let mut h = panel()?;
    let before = layers(&h);
    let selection = selected(&h);
    let shown = h.query_by_label(PATTERN).is_some();
    click(&mut h, GROUP, 2);
    assert_eq!(layers(&h), before, "no fill layer is added");
    assert_eq!(selected(&h), selection, "the selected pattern is unchanged");
    assert_eq!(rename_field(&h), None, "no pattern rename opens");
    assert_eq!(h.query_by_label(PATTERN).is_some(), shown, "the group is open or closed as it was");
    Ok(())
}
