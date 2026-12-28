//! The Brush Preset picker's test rigs: the canvas picker opened by a right-click, and the options bar with its chip.

use crate::app::framework::BuildApp as _;
use egui::accesskit::Role;
use egui::{Event, Modifiers, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

pub(crate) type Rig = Harness<'static, Box<PhotocraftApp>>;

/// A document with a pixel layer and `tool` chosen.
fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    crate::tool_memory::select(&mut app, tool);
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.sync_views();
    // The tests click presets of the built-in groups, which start closed (#27093).
    app.ui.brush_picker_state.browser.toggled.clear();
    app
}

/// The canvas with the picker open at its centre, as a right-click opens it, while `tool` is chosen.
pub(crate) fn canvas(tool: Tool) -> Rig {
    let app = app(tool);
    let mut h = Harness::builder().with_size(vec2(1200.0, 900.0)).with_step_dt(1.0 / 60.0).with_context(app.ctx().clone()).build_app(
        |ui, app: &mut PhotocraftApp| {
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            // The canvas shows the picker itself (`canvas_tool_menu::run`).
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
            crate::brush_picker::note_recent(app);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    let c = h.state().last_canvas_rect.center();
    crate::brush_picker::open(h.state_mut(), [c.x, c.y]);
    h.run_steps(3);
    h
}

/// The options bar of `tool`, with its picker chip closed.
pub(crate) fn bar(tool: Tool) -> Rig {
    let mut h = Harness::builder().with_size(vec2(1800.0, 900.0)).with_step_dt(1.0 / 60.0).build_app(
        |ui, app: &mut PhotocraftApp| {
            crate::panels::options_bar(app, ui);
            crate::brush_picker::note_recent(app);
            crate::dialogs::run(app, ui);
        },
        app(tool),
    );
    h.run_steps(4);
    h
}

/// Moves the pointer to `at` and clicks the primary button there.
pub(crate) fn click_at(h: &mut Rig, at: Pos2) {
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
}

/// Drags with the primary button from `from` to `to` in a few moves.
pub(crate) fn drag(h: &mut Rig, from: Pos2, to: Pos2) {
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for step in 1..=6 {
        h.event(Event::PointerMoved(from + (to - from) * (step as f32 / 6.0)));
        h.run_steps(1);
    }
    h.event(Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);
}

/// The rect of the first node of `role` whose accessible name is `label`.
pub(crate) fn rect_of(h: &Rig, role: Role, label: &str) -> Option<egui::Rect> {
    h.query_all_by_role(role).find(|node| node.accesskit_node().label().as_deref() == Some(label)).map(|node| node.rect())
}

/// Every accessible name on screen.
pub(crate) fn names(h: &Rig) -> Vec<String> {
    h.root().children_recursive().filter_map(|node| node.accesskit_node().label()).collect()
}

/// The tooltip shown after the pointer rests on `at`, on the harness clock.
pub(crate) fn tooltip_at(h: &mut Rig, at: Pos2) -> Vec<String> {
    h.hover_at(at);
    h.run_steps(45);
    h.query_all_by_role(Role::Tooltip).filter_map(|node| node.accesskit_node().label()).collect()
}

/// Opens the options bar's picker from its chip.
pub(crate) fn open_chip(h: &mut Rig) {
    let chip = h
        .query_all_by_role(Role::ComboBox)
        .find(|node| node.accesskit_node().label().as_deref() == Some("Brush Preset picker"))
        .expect("the Brush Preset chip")
        .rect();
    click_at(h, chip.center());
}

/// Whether a picker popover is open (the canvas one or the chip's).
pub(crate) fn picker_open(h: &Rig) -> bool {
    h.query_all_by_role(Role::Dialog).any(|node| node.accesskit_node().label().as_deref() == Some("Brush Preset picker"))
}
