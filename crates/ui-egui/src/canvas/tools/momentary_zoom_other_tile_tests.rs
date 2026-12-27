//! #28534: a drag with the temporary Zoom (Ctrl or Alt with the Hand, Ctrl+Space or Alt+Space with another tool) zooms
//! the tile it was pressed on, and leaves the document tiled beside it alone.

use craft::behavior::CanvasView;
use craft::ui::canvas::ToolHost;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::document_display::CanvasHost;
use crate::state::Tool;

type Window = Harness<'static, Box<PhotocraftApp>>;

/// Two documents of 3000 × 2000 and 2000 × 1500 tiled side by side at 100 %, with `active` the active one, `tool`
/// selected and Zoom All Windows off.
fn window(tool: Tool, active: usize) -> Window {
    let mut window = Harness::builder().with_size(vec2(1400.0, 900.0)).with_pixels_per_point(1.0).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.background_jobs = false;
        app.ui.panels.context_task_bar = false;
        for (name, width, height) in [("first", 3000, 2000), ("second", 2000, 1500)] {
            app.run("file.new", json!({"width": width, "height": height, "name": name})).unwrap();
        }
        app.session.edit_prefs(|prefs| {
            prefs.general.animated_zoom = false;
            prefs.general.automatically_check_updates = false;
        });
        app
    });
    window.run_steps(6);
    let ctx = window.ctx.clone();
    crate::menus::invoke(window.state_mut(), &ctx, "window.arrange.twoUpVertical", json!({})).unwrap();
    window.run_steps(6);
    let app = window.state_mut();
    app.session.set_active(active);
    app.ui.tool = tool;
    for (view, center) in app.ui.views.iter_mut().zip([[1500.0, 1000.0], [1000.0, 750.0]]) {
        view.zoom = 1.0;
        view.center = center;
        view.clear_pending();
    }
    window.run_steps(4);
    assert_eq!(window.state().session.active_index(), Some(active));
    assert!(!window.state().ui.tool_options.zoom_all_windows, "Zoom All Windows is off by default");
    let overlap = shown(&window, 0).rect.intersect(shown(&window, 1).rect);
    assert!(!overlap.is_positive(), "the documents are tiled beside each other, not tabbed: {overlap:?}");
    window
}

/// The view the tile of document `doc` shows.
fn shown(window: &Window, doc: usize) -> CanvasView {
    ToolHost::shown_space(&window.ctx, CanvasHost::main(doc).canvas_id()).expect("the tile is shown").view
}

fn camera(window: &Window, doc: usize) -> (f32, [f32; 2]) {
    let view = &window.state().ui.views[doc];
    (view.zoom, view.center)
}

fn command() -> Modifiers {
    let macos = cfg!(target_os = "macos");
    Modifiers { command: true, mac_cmd: macos, ctrl: !macos, ..Modifiers::NONE }
}

fn button(window: &mut Window, pos: Pos2, pressed: bool, modifiers: Modifiers) {
    window.event_modifiers(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers }, modifiers);
    window.step();
}

fn move_to(window: &mut Window, pos: Pos2, modifiers: Modifiers) {
    window.event_modifiers(Event::PointerMoved(pos), modifiers);
    window.step();
}

fn space(window: &mut Window, pressed: bool, modifiers: Modifiers) {
    window.event(Event::ModifiersChanged(modifiers));
    window.event_modifiers(Event::Key { key: Key::Space, physical_key: Some(Key::Space), pressed, repeat: false, modifiers }, modifiers);
    window.step();
}

/// Drags `across` points sideways in the active tile with `modifiers` held, and Space too with `with_space`. The other
/// tile stays as it is in every pass; the pressed one zooms in (`across` > 0) or out about the pressed point.
fn drag_zooms_only_its_tile(tool: Tool, active: usize, modifiers: Modifiers, with_space: bool, across: f32) {
    let case = format!("{tool:?}, document {active}, {modifiers:?}, Space {with_space}");
    let mut window = window(tool, active);
    let other = 1 - active;
    let (before, untouched) = (shown(&window, active), camera(&window, other));
    // Off the centre, so a zoom about another point would show.
    let from = before.rect.center() + vec2(-60.0, 40.0);
    let pressed_point = before.to_doc(from);

    move_to(&mut window, from, Modifiers::NONE);
    if with_space {
        space(&mut window, true, modifiers);
    } else {
        window.event(Event::ModifiersChanged(modifiers));
        window.step();
    }
    button(&mut window, from, true, modifiers);
    for step in 1..=5 {
        move_to(&mut window, from + vec2(across * step as f32 / 5.0, 0.0), modifiers);
        assert_eq!(camera(&window, other), untouched, "{case}: the other tile stays during the drag, move {step}");
    }
    button(&mut window, from + vec2(across, 0.0), false, modifiers);
    if with_space {
        space(&mut window, false, Modifiers::NONE);
    } else {
        window.event(Event::ModifiersChanged(Modifiers::NONE));
    }
    window.run_steps(3);

    assert_eq!(camera(&window, other), untouched, "{case}: the other tile stays after the drag");
    let after = shown(&window, active);
    if across > 0.0 {
        assert!(after.zoom > before.zoom, "{case}: the pressed tile zooms in, to {}", after.zoom);
    } else {
        assert!(after.zoom < before.zoom, "{case}: the pressed tile zooms out, to {}", after.zoom);
    }
    let moved = after.to_screen(pressed_point) - from;
    assert!(moved.length() < 1.0, "{case}: the pressed point stays under the press, moved by {moved:?}");
}

#[test]
fn a_hand_drag_with_ctrl_or_alt_zooms_only_the_pressed_tile() {
    // Both tiles take the press in turn: the tile drawn first and the one drawn last.
    for active in [0, 1] {
        drag_zooms_only_its_tile(Tool::Hand, active, command(), false, 100.0);
        drag_zooms_only_its_tile(Tool::Hand, active, Modifiers::ALT, false, -100.0);
    }
}

#[test]
fn a_space_zoom_drag_over_the_brush_zooms_only_the_pressed_tile() {
    for active in [0, 1] {
        drag_zooms_only_its_tile(Tool::Brush, active, command(), true, 100.0);
        drag_zooms_only_its_tile(Tool::Brush, active, Modifiers::ALT, true, -100.0);
    }
}
