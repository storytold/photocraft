//! #28355: picking a preset elsewhere scrolls the Brush Tip Shape grid to its tip, once.

use egui::accesskit::Role;
use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, Rect, TouchPhase, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use serde_json::json;

use crate::PhotocraftApp;
use crate::panels::panel_docking::show_panel;
use crate::state::Tool;
use crate::theme::AppTheme;

type Rig = Harness<'static, Box<PhotocraftApp>>;

/// The app with Brush Settings in front, on Brush Tip Shape.
fn rig() -> Rig {
    let mut app = PhotocraftApp::new(Session::new(), Default::default());
    show_panel(&mut app, "brushSettings", Some(true)).expect("Brush Settings opens");
    let mut ready = false;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(420.0, 800.0)).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            if !ready {
                PhotocraftApp::setup_context(ui.ctx(), AppTheme::pro_medium());
                ready = true;
                return;
            }
            super::super::brush_settings::brush_settings(app, ui);
        },
        app,
    );
    h.run_steps(5);
    h
}

fn grid(h: &Rig) -> Rect {
    h.get_by_role_and_label(Role::ListBox, "Brush tips").rect()
}

/// The tile of `preset`, when some of it shows in the grid.
fn tile(h: &Rig, preset: &str) -> Option<Rect> {
    let grid = grid(h);
    let named = h.root().children_recursive().filter(|n| n.accesskit_node().label().is_some_and(|label| label.starts_with(preset)));
    named.map(|n| n.rect()).find(|rect| rect.width() < grid.width() && grid.shrink(1.0).intersects(*rect))
}

/// The wheel takes the grid back to its top.
fn scroll_to_top(h: &mut Rig) {
    let over = grid(h).center();
    h.hover_at(over);
    h.event(Event::MouseWheel {
        source: MouseWheelSource::Unknown,
        unit: MouseWheelUnit::Point,
        delta: vec2(0.0, 5000.0),
        modifiers: Modifiers::NONE,
        phase: TouchPhase::Move,
    });
    h.run_steps(30);
}

fn pick(h: &mut Rig, name: &str) {
    h.state_mut().run("brush.presets.setCurrent", json!({ "name": name })).expect("picks the preset");
}

/// Chooses `tool` the way the toolbar chooses it.
fn switch_to(h: &mut Rig, tool: Tool) {
    crate::tool_memory::select(h.state_mut(), tool);
    crate::paint_mouse::sync_tool_brush(h.state_mut());
    h.run_steps(30);
}

#[test]
fn a_preset_picked_elsewhere_is_scrolled_to_once() {
    let mut h = rig();
    assert_eq!(tile(&h, "Dual Grain"), None, "the last group starts below the grid's edge");
    h.state_mut().run("brush.presets.setCurrent", json!({ "name": "Dual Grain" })).expect("picks the preset");
    h.run_steps(30);
    let shown = tile(&h, "Dual Grain").expect("the grid scrolls to the picked tip");
    assert!(grid(&h).expand(0.5).contains_rect(shown), "the whole tile {shown:?} shows in {:?}", grid(&h));

    scroll_to_top(&mut h);
    assert_eq!(tile(&h, "Dual Grain"), None, "scrolling back to the top by hand stays");
}

#[test]
fn a_preset_picked_and_picked_back_while_another_page_shows_is_scrolled_to() {
    let mut h = rig();
    h.state_mut().run("brush.presets.setCurrent", json!({ "name": "Dual Grain" })).expect("picks the preset");
    h.run_steps(30);
    assert!(tile(&h, "Dual Grain").is_some(), "the grid scrolls to the picked tip");
    scroll_to_top(&mut h);
    assert_eq!(tile(&h, "Dual Grain"), None, "scrolled back to the top by hand");

    h.state_mut().ui.brush_section = 1;
    h.run_steps(5);
    for name in ["Hard Pencil", "Dual Grain"] {
        h.state_mut().run("brush.presets.setCurrent", json!({ "name": name })).expect("picks the preset");
        h.run_steps(5);
    }
    h.state_mut().ui.brush_section = 0;
    h.run_steps(30);
    assert!(tile(&h, "Dual Grain").is_some(), "the preset picked again meanwhile is shown when the grid returns");
}

#[test]
fn a_pending_scroll_happens_when_the_grid_next_shows_whichever_tool_is_active() {
    let mut h = rig();
    switch_to(&mut h, Tool::Brush);
    h.state_mut().ui.brush_section = 1;
    h.run_steps(5);
    pick(&mut h, "Dual Grain");
    h.run_steps(5);

    switch_to(&mut h, Tool::Eraser);
    h.state_mut().ui.brush_section = 0;
    h.run_steps(30);
    assert_eq!(h.state().session.tools.current_preset, None, "the Eraser has no preset");
    assert!(tile(&h, "Dual Grain").is_some(), "the shared grid scrolls to the Brush's pick when it next shows");

    scroll_to_top(&mut h);
    switch_to(&mut h, Tool::Brush);
    assert_eq!(tile(&h, "Dual Grain"), None, "back on the Brush, the scroll by hand stays");
}

#[test]
fn a_tool_without_a_preset_and_back_keeps_a_hand_scroll() {
    let mut h = rig();
    switch_to(&mut h, Tool::Brush);
    pick(&mut h, "Dual Grain");
    h.run_steps(30);
    scroll_to_top(&mut h);
    assert_eq!(tile(&h, "Dual Grain"), None, "scrolled back to the top by hand");

    switch_to(&mut h, Tool::Eraser);
    assert_eq!(h.state().session.tools.current_preset, None, "the Eraser has no preset");
    switch_to(&mut h, Tool::Brush);
    assert_eq!(tile(&h, "Dual Grain"), None, "the Brush's preset did not change");

    switch_to(&mut h, Tool::Eraser);
    pick(&mut h, "Dual Grain");
    h.run_steps(30);
    assert!(tile(&h, "Dual Grain").is_some(), "a pick on the tool that had none is scrolled to");
}
