//! The selected Hand's Cmd and Alt zoom with the Zoom tool's Scrubby Zoom off: Cmd+drag draws the zoom rectangle and
//! Alt+drag steps out once on release (#28536). Driven by real canvas pointer and key input.

use craft::behavior::CanvasView;
use egui::{Event, Modifiers, PointerButton, Pos2, Vec2, vec2};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::active_view;
use crate::state::Tool;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn harness(tool: Tool, scrubby: bool) -> AppHarness {
    let mut h = Harness::builder().with_size(vec2(1000.0, 700.0)).with_pixels_per_point(1.0).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 3000, "height": 2000})).unwrap();
        app.run("prefs.set", json!({"path": "general.animatedZoom", "value": false})).unwrap();
        app.ui.tool = tool;
        app.ui.tool_options.zoom_scrubby = scrubby;
        // No update check: a release found on the network opens a prompt over the canvas, which takes a click.
        app.session.edit_prefs(|p| p.general.automatically_check_updates = false);
        app
    });
    h.run_steps(4);
    h.state_mut().run("view.actualPixels", json!({})).unwrap();
    h.run_steps(2);
    assert_eq!(shown(&h).zoom, 1.0);
    h
}

fn shown(h: &AppHarness) -> CanvasView {
    active_view(h.state()).expect("the document canvas is shown")
}

fn primary() -> Modifiers {
    let macos = cfg!(target_os = "macos");
    Modifiers { command: true, mac_cmd: macos, ctrl: !macos, ..Modifiers::NONE }
}

/// Whether the last pass reported a size readout beside the pointer.
fn reads_out(h: &AppHarness) -> bool {
    h.state().canvas_tools.last_response.as_ref().is_some_and(|response| response.readout.is_some())
}

fn pointer(h: &mut AppHarness, pos: Pos2, modifiers: Modifiers) {
    h.event_modifiers(Event::PointerMoved(pos), modifiers);
    h.step();
}

fn button(h: &mut AppHarness, pos: Pos2, pressed: bool, modifiers: Modifiers) {
    h.event_modifiers(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers }, modifiers);
    h.step();
}

/// Presses off the view's centre with `mods` held and moves by `by` in two moves, letting the keys go between them.
/// Gives the press point and the readout seen at each move; the button is still down.
fn drag(h: &mut AppHarness, mods: Modifiers, by: Vec2) -> (Pos2, [bool; 2]) {
    let from = shown(h).rect.center() - vec2(60.0, 40.0);
    pointer(h, from, Modifiers::NONE);
    h.event(Event::ModifiersChanged(mods));
    h.step();
    button(h, from, true, mods);
    pointer(h, from + by * 0.5, mods);
    let first = reads_out(h);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.step();
    pointer(h, from + by, Modifiers::NONE);
    (from, [first, reads_out(h)])
}

fn let_go(h: &mut AppHarness, at: Pos2) -> CanvasView {
    button(h, at, false, Modifiers::NONE);
    h.run_steps(2);
    shown(h)
}

#[test]
fn a_command_drag_draws_and_fits_the_same_rectangle_as_the_zoom_tool() {
    for by in [vec2(100.0, 50.0), vec2(-100.0, -50.0)] {
        let mut selected = harness(Tool::Zoom, false);
        let (from, _) = drag(&mut selected, Modifiers::NONE, by);
        let expected = let_go(&mut selected, from + by);
        assert!(expected.zoom > 1.0, "{by}: the Zoom tool fits its rectangle");

        // The Zoom tool's Zoom Out mode does not reach the Hand: its Cmd+drag still zooms in.
        for zoom_in in [true, false] {
            let case = format!("{by}, Zoom In mode {zoom_in}");
            let mut hand = harness(Tool::Hand, false);
            hand.state_mut().ui.tool_options.zoom_in = zoom_in;
            let before = shown(&hand);
            let (from, sized) = drag(&mut hand, primary(), by);
            assert_eq!(shown(&hand), before, "{case}: the view stays until the release");
            assert_eq!(sized, [true, true], "{case}: the rectangle shows its size, also once the key is up");
            let after = let_go(&mut hand, from + by);
            assert!((after.zoom / expected.zoom - 1.0).abs() < 1e-6, "{case}: {} is not {}", after.zoom, expected.zoom);
            assert!((after.center - expected.center).hypot() < 0.01, "{case}: {:?} is not {:?}", after.center, expected.center);
            assert_eq!(hand.state().ui.tool, Tool::Hand);
        }
    }
}

#[test]
fn an_alt_drag_steps_out_once_about_the_press_point_on_release() {
    // Level and upright drags too: the direction and the length of the drag do not matter.
    for by in [vec2(100.0, 50.0), vec2(-100.0, -50.0), vec2(100.0, 0.0), vec2(0.0, -80.0)] {
        let mut h = harness(Tool::Hand, false);
        let before = shown(&h);
        let (from, sized) = drag(&mut h, Modifiers::ALT, by);
        assert_eq!(shown(&h), before, "{by}: the view stays until the release");
        assert_eq!(sized, [false, false], "{by}: no rectangle is shown");
        let after = let_go(&mut h, from + by);
        assert!((after.zoom - 2.0 / 3.0).abs() < 1e-4, "{by}: one step out, got {}", after.zoom);
        let moved = (after.to_screen(before.to_doc(from)) - from).length();
        assert!(moved < 1.0, "{by}: the pressed point stays under the press, moved by {moved}");
    }
}

#[test]
fn clicks_step_and_scrubby_zoom_on_still_scrubs() {
    for scrubby in [true, false] {
        for (mods, zoom) in [(primary(), 2.0), (Modifiers::ALT, 2.0 / 3.0)] {
            let mut h = harness(Tool::Hand, scrubby);
            let at = shown(&h).rect.center() - vec2(60.0, 40.0);
            pointer(&mut h, at, mods);
            button(&mut h, at, true, mods);
            button(&mut h, at, false, mods);
            h.run_steps(2);
            let clicked = shown(&h).zoom;
            assert!((clicked - zoom).abs() < 1e-4, "Scrubby Zoom {scrubby}, {mods:?}: a click gives {clicked}");
        }
    }
    for mods in [primary(), Modifiers::ALT] {
        for across in [100.0, -100.0] {
            let mut h = harness(Tool::Hand, true);
            let by = vec2(across, 0.0);
            let (from, _) = drag(&mut h, mods, by);
            let scrubbed = shown(&h).zoom;
            assert_eq!(scrubbed > 1.0, across > 0.0, "{mods:?} {across}: right zooms in and left out, got {scrubbed}");
            assert_ne!(scrubbed, 1.0, "{mods:?} {across}: the zoom follows the drag");
            assert_eq!(let_go(&mut h, from + by).zoom, scrubbed, "{mods:?} {across}: the release keeps it");
        }
    }
}
