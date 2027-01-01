//! #32853: in the whole app, a tool change right after the brush chip's popup closed, with the pointer still on the
//! chip, must not trip the debug assertion "an id is the base of two open stages in one pass", and the chip still
//! explains itself after the change.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use std::sync::mpsc::Sender;

use crate::lifecycle_tests::{answered, app_harness};
use crate::state::Tool;
use crate::{ControlRequest, PhotocraftApp, Services};

const TIP: &str = "Click to open the Brush Preset picker";

type App = Harness<'static, Box<PhotocraftApp>>;

/// `ui.set {"tool": tool}` over the control channel, as the issue's steps choose the tool.
fn set_tool(h: &mut App, transport: &Sender<ControlRequest>, tool: &str) {
    let answer = answered(h, transport, "ui.set", serde_json::json!({ "tool": tool }));
    assert_eq!(answer["ok"], true, "{answer}");
    h.run_steps(4);
}

/// The centre of the options bar's brush chip.
fn chip(h: &App) -> Pos2 {
    h.query_all_by_role(Role::ComboBox)
        .find(|node| node.accesskit_node().label().as_deref() == Some("Brush Preset picker"))
        .expect("the brush chip")
        .rect()
        .center()
}

fn key(h: &mut App, key: Key) {
    for pressed in [true, false] {
        h.event(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
}

/// The issue's steps: Spot Healing, a click on the chip, Escape, the pointer left on the chip, then the Pencil.
fn issue_steps() -> App {
    let (mut h, transport) = app_harness(Services::default(), 1);
    set_tool(&mut h, &transport, "SpotHealing");
    let at = chip(&h);
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(4);
    key(&mut h, Key::Escape);
    h.run_steps(4);
    h.hover_at(at);
    h.run_steps(2);
    set_tool(&mut h, &transport, "pencil");
    h.run_steps(8);
    h
}

#[test]
fn a_tool_change_after_the_chip_popup_does_not_trip_the_stage_assertion() {
    let h = issue_steps();
    assert_eq!(h.state().ui.tool, Tool::Pencil);
}

#[test]
fn the_chip_still_explains_itself_after_the_tool_change() {
    let mut h = issue_steps();
    let at = chip(&h);
    // A press dismisses a tooltip until the pointer leaves, so it leaves first.
    h.hover_at(at + egui::vec2(0.0, 300.0));
    h.run_steps(10);
    h.hover_at(at);
    h.run_steps(45);
    let tips: Vec<String> = h.query_all_by_role(Role::Tooltip).filter_map(|node| node.accesskit_node().label()).collect();
    assert!(tips.iter().any(|tip| tip == TIP), "the Pencil's chip shows its tooltip: {tips:?}");
}
