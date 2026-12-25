//! #13463: a right-click on the canvas with the Custom Shape tool opens the Shape picker at the pointer, never a
//! context menu, also in Path mode and with Shift held. Escape closes it.

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use serde_json::json;

use super::tests::{harness, right_click, screen_of};
use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

fn custom_shape() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 300, "height": 200})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.ui.tool = Tool::CustomShape;
    harness(app)
}

fn picker_open(h: &H) -> bool {
    crate::panels::preset_browser::shape_popover_at(h.state()).is_some()
}

fn menu_open(h: &H) -> bool {
    h.state().ui.canvas_tool_menu.is_some()
}

#[test]
fn a_right_click_opens_the_shape_picker_at_the_pointer_not_a_menu() {
    let mut h = custom_shape();
    let at = screen_of(h.state(), [150.0, 100.0]);
    right_click(&mut h, at, Modifiers::NONE);
    assert!(picker_open(&h), "the Shape picker opens");
    let opened = crate::panels::preset_browser::shape_popover_at(h.state()).unwrap();
    assert!((opened[0] - at.x).abs() < 1.0 && (opened[1] - at.y).abs() < 1.0, "at the pointer: {opened:?} vs {at:?}");
    assert!(!menu_open(&h), "no context menu");
    h.key_press(Key::Escape);
    h.run_steps(2);
    assert!(!picker_open(&h), "Escape closes it");
}

/// Command / Ctrl + right-click keeps the layer picker for every tool: the Shape picker doesn't take it over
/// (CodeRabbit on #16181).
#[test]
fn command_right_click_does_not_open_the_picker() {
    let mut h = custom_shape();
    let p = screen_of(h.state(), [150.0, 100.0]);
    right_click(&mut h, p, Modifiers::COMMAND);
    assert!(!picker_open(&h), "no Shape picker");
    // Over the white Background: the layer picker lists it.
    assert!(h.state().ui.canvas_tool_menu.as_ref().is_some_and(|m| matches!(m.kind, super::MenuKind::Layers { .. })), "the layer picker");
}

/// autocraft-bot review on #16181: only the on-image states were measured, so a right-click outside the image keeps
/// today's behaviour, the canvas-colour (pasteboard) menu, and opens no Shape picker.
#[test]
fn a_right_click_outside_the_image_keeps_the_pasteboard_menu() {
    let mut h = custom_shape();
    let p = screen_of(h.state(), [-40.0, 100.0]);
    right_click(&mut h, p, Modifiers::NONE);
    assert!(!picker_open(&h), "no Shape picker outside the image");
    assert!(h.state().ui.canvas_tool_menu.as_ref().is_some_and(|m| m.kind == super::MenuKind::Pasteboard), "the pasteboard colour menu");
}

#[test]
fn a_pick_in_the_popover_sets_the_tools_shape() {
    use egui_kittest::kittest::{NodeT, Queryable};
    let mut h = custom_shape();
    let current = h.state().ui.presets_ui.shape().to_string();
    let (group, other) = photocraft_engine::presets::shapes::all_groups(&h.state().session)
        .iter()
        .flat_map(|g| g.items.iter().map(move |s| (g.name.clone(), s.name.clone())))
        .find(|(_, name)| *name != current)
        .expect("another shape");
    let p = screen_of(h.state(), [150.0, 100.0]);
    // Path mode and Shift open the same picker.
    h.state_mut().ui.tool_options.shape_mode = craft::draw::ui::VectorMode::Path;
    right_click(&mut h, p, Modifiers::SHIFT);
    assert!(!menu_open(&h), "no context menu");
    // This is thumbnail-selection setup, so use the grid's explicit Expand action on its actual header.
    let headers: Vec<_> = h
        .query_all_by_label(&group)
        .filter(|node| {
            matches!(node.accesskit_node().role(), egui::accesskit::Role::Heading | egui::accesskit::Role::ListBoxOption)
                && node.accesskit_node().data().is_expanded().is_some()
        })
        .collect();
    assert_eq!(headers.len(), 1, "one actual expandable folder");
    assert_eq!(headers[0].accesskit_node().data().is_expanded(), Some(false), "the folder starts closed");
    let (target_node, target_tree) = headers[0].accesskit_node().locate();
    h.event(egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
        action: egui::accesskit::Action::Expand,
        target_node,
        target_tree,
        data: None,
    }));
    h.run_steps(3);
    let expansion = h.query_all_by_label(&group).find_map(|node| node.accesskit_node().data().is_expanded());
    assert_eq!(expansion, Some(true), "the folder responds to AccessKit Expand");
    h.query_all_by_label(&other).next().unwrap_or_else(|| panic!("{other} is listed")).click();
    h.run_steps(3);
    assert_eq!(h.state().ui.presets_ui.shape(), other, "the picked shape is the tool's");
}
