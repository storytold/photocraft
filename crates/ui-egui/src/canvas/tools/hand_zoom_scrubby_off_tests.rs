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

fn harness() -> AppHarness {
    let mut h = Harness::builder().with_size(vec2(1000.0, 700.0)).with_pixels_per_point(1.0).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 3000, "height": 2000})).unwrap();
        app.run("prefs.set", json!({"path": "general.animatedZoom", "value": false})).unwrap();
        // No update check: a release found on the network opens a prompt over the canvas, which takes a click.
        app.session.edit_prefs(|p| p.general.automatically_check_updates = false);
        app
    });
    h.run_steps(4);
    h
}

/// The next case of the shared app: `tool` selected, Scrubby Zoom as given, and the document's middle at 100 %.
fn start(h: &mut AppHarness, tool: Tool, scrubby: bool) -> CanvasView {
    let app = h.state_mut();
    app.ui.tool = tool;
    app.ui.tool_options.zoom_scrubby = scrubby;
    let view = &mut app.ui.views[0];
    (view.zoom, view.center) = (1.0, [1500.0, 1000.0]);
    view.clear_pending();
    h.run_steps(2);
    let view = shown(h);
    assert_eq!(view.zoom, 1.0);
    view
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
fn the_hands_command_and_alt_zoom_follow_scrubby_zoom() {
    let mut h = harness();
    // Up and to the left; the held Zoom's marquee goes down and to the right.
    let by = vec2(-100.0, -50.0);
    start(&mut h, Tool::Zoom, false);
    let (from, _) = drag(&mut h, Modifiers::NONE, by);
    let expected = let_go(&mut h, from + by);
    assert!(expected.zoom > 1.0, "the Zoom tool fits its rectangle");

    // Off, Cmd+drag draws the Zoom tool's rectangle. The Zoom tool's Zoom Out mode does not reach the Hand.
    for zoom_in in [true, false] {
        let case = format!("Cmd+drag, Zoom In mode {zoom_in}");
        h.state_mut().ui.tool_options.zoom_in = zoom_in;
        let before = start(&mut h, Tool::Hand, false);
        let (from, sized) = drag(&mut h, primary(), by);
        assert_eq!(shown(&h), before, "{case}: the view stays until the release");
        assert_eq!(sized, [true, true], "{case}: the rectangle shows its size, also once the key is up");
        let after = let_go(&mut h, from + by);
        assert!((after.zoom / expected.zoom - 1.0).abs() < 1e-6, "{case}: {} is not {}", after.zoom, expected.zoom);
        assert!((after.center - expected.center).hypot() < 0.01, "{case}: {:?} is not {:?}", after.center, expected.center);
        assert_eq!(h.state().ui.tool, Tool::Hand);
    }

    // Off, Alt+drag steps out once about the press point, also when the drag spans no area.
    for (by, zoom_in) in [(vec2(100.0, 50.0), true), (vec2(-100.0, 0.0), false)] {
        h.state_mut().ui.tool_options.zoom_in = zoom_in;
        let before = start(&mut h, Tool::Hand, false);
        let (from, sized) = drag(&mut h, Modifiers::ALT, by);
        assert_eq!(shown(&h), before, "Alt+drag {by}: the view stays until the release");
        assert_eq!(sized, [false, false], "Alt+drag {by}: no rectangle is shown");
        let after = let_go(&mut h, from + by);
        assert!((after.zoom - 2.0 / 3.0).abs() < 1e-4, "Alt+drag {by}: one step out, got {}", after.zoom);
        let moved = (after.to_screen(before.to_doc(from)) - from).length();
        assert!(moved < 1.0, "Alt+drag {by}: the pressed point stays under the press, moved by {moved}");
    }

    h.state_mut().ui.tool_options.zoom_in = true;
    // A click steps, off and on. Each click has a spot of its own, so two are no double-click.
    for (mods, zoom, scrubby, aside) in
        [(primary(), 2.0, false, 60.0), (Modifiers::ALT, 2.0 / 3.0, false, 120.0), (primary(), 2.0, true, -60.0), (Modifiers::ALT, 2.0 / 3.0, true, -120.0)]
    {
        let at = start(&mut h, Tool::Hand, scrubby).rect.center() + vec2(aside, 40.0);
        pointer(&mut h, at, mods);
        button(&mut h, at, true, mods);
        button(&mut h, at, false, mods);
        h.run_steps(2);
        let clicked = shown(&h).zoom;
        assert!((clicked - zoom).abs() < 1e-4, "Scrubby Zoom {scrubby}, {mods:?}: a click gives {clicked}");
    }

    // On, both scrub: right zooms in and left out.
    for (mods, across) in [(primary(), 100.0), (primary(), -100.0), (Modifiers::ALT, 100.0), (Modifiers::ALT, -100.0)] {
        start(&mut h, Tool::Hand, true);
        let by = vec2(across, 0.0);
        let (from, _) = drag(&mut h, mods, by);
        let scrubbed = shown(&h).zoom;
        assert!(if across > 0.0 { scrubbed > 1.0 } else { scrubbed < 1.0 }, "{mods:?} {across}: the zoom follows the drag, got {scrubbed}");
        assert_eq!(let_go(&mut h, from + by).zoom, scrubbed, "{mods:?} {across}: the release keeps it");
    }
}
