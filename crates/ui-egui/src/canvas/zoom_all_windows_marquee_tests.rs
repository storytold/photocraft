//! #28539: with Zoom All Windows on, a zoom rectangle fills the view as with Shift, and the other views (#28537) fill
//! with the same share of their documents. Real pointer input through the application window.

use egui::{Event, Key, Modifiers, PointerButton, Vec2, vec2};

use super::zoom_all_windows_drag_tests::{Window, command, drag, hold, shown, window};
use crate::state::Tool;

const BY: Vec2 = vec2(100.0, 50.0);

/// The window after a zoom rectangle of 100 × 50 points at 100 %.
fn framed(tool: Tool, mods: Modifiers, tiled: bool, all: bool) -> Window {
    let mut window = window(tool, tiled, |options| (options.zoom_all_windows, options.zoom_scrubby) = (all, false));
    drag(&mut window, mods, BY);
    window
}

#[test]
fn a_zoom_rectangle_fills_the_view_as_with_shift() {
    for (tool, mods) in [(Tool::Zoom, Modifiers::NONE), (Tool::Hand, command())] {
        let zoom = |mods, all| shown(&framed(tool, mods, false, all), 0).zoom;
        let (fits, fills) = (zoom(mods, false), zoom(mods, true));
        assert!(fills > fits * 1.01, "{tool:?}: {fills} fills more than {fits}");
        let shift = zoom(mods | Modifiers::SHIFT, false);
        assert!((fills / shift - 1.0).abs() < 1e-6, "{tool:?}: {fills} is Shift's {shift}");
    }
}

#[test]
fn the_other_view_fills_with_the_same_share_of_its_document() {
    for tiled in [true, false] {
        for (tool, mods) in [(Tool::Zoom, Modifiers::NONE), (Tool::Hand, command())] {
            let case = format!("{tool:?}, tiled {tiled}");
            let window = framed(tool, mods, tiled, true);
            let active = shown(&window, 0);
            let other = &window.state().ui.views[1];
            // A hidden tab has the canvas of the tab in front of it.
            let room = if tiled { shown(&window, 1).rect.size() } else { active.rect.size() };
            // The rectangle is 100 × 50 of 3000 × 2000, so 66.7 × 37.5 of 2000 × 1500.
            let want = (room.x * 1.5 / 100.0).max(room.y / 37.5);
            assert!((other.zoom / want - 1.0).abs() < 1e-3, "{case}: {} is not {want}", other.zoom);
            // Its middle is 27 points left of and 28 above the first centre.
            let middle = [(1500.0 - 27.0) / 1.5, (1000.0 - 28.0) * 0.75];
            assert!((other.center[0] - middle[0]).abs() < 1.0 && (other.center[1] - middle[1]).abs() < 1.0, "{case}: {:?}, wanted {middle:?}", other.center);
        }
    }
}

#[test]
fn the_keys_at_the_press_choose_whether_the_hands_rectangle_fills() {
    let mods = command();
    let zoom = |all| shown(&framed(Tool::Hand, mods, true, all), 0).zoom;
    let (fits, fills) = (zoom(false), zoom(true));
    // Space held from before the press and let go during the drag, or pressed during it and still down at the release.
    for (held, want) in [(true, fits), (false, fills)] {
        let mut window = window(Tool::Hand, true, |options| (options.zoom_all_windows, options.zoom_scrubby) = (true, false));
        let space = |window: &mut Window, pressed| {
            window.event_modifiers(Event::Key { key: Key::Space, physical_key: Some(Key::Space), pressed, repeat: false, modifiers: mods }, mods);
            window.run_steps(2);
        };
        let at = shown(&window, 0).rect.center() + vec2(-77.0, -53.0);
        if held {
            window.event(Event::PointerMoved(at));
            window.event(Event::ModifiersChanged(mods));
            window.step();
            space(&mut window, true);
        }
        hold(&mut window, mods, BY, |_| {});
        space(&mut window, !held);
        window.event_modifiers(Event::PointerButton { pos: at + BY, button: PointerButton::Primary, pressed: false, modifiers: mods }, mods);
        window.run_steps(3);
        let got = shown(&window, 0).zoom;
        assert!((got / want - 1.0).abs() < 1e-3, "Space held at the press {held}: {got} is not {want}, of {fits} and {fills}");
        assert_eq!(window.state().ui.views[1].zoom != 1.0, !held, "the other view follows the Hand's own zoom only");
    }
}

#[test]
fn a_turned_view_shows_the_same_part_of_its_document() {
    // The turns of the pressed and of the other view, and the part's extent on the other view's screen for a rectangle
    // of 100 × 50 on the pressed one: the widths of the documents are 3 to 2, the heights 4 to 3.
    let turns = [(0.0, 90.0, [37.5, 200.0 / 3.0]), (90.0, 0.0, [100.0 / 3.0, 75.0]), (90.0, 90.0, [75.0, 100.0 / 3.0])];
    for (pressed, turned, part) in turns {
        // At 5 % the drag starts off the document, so the rectangle fits instead of filling.
        for (zoom, fills) in [(1.0, true), (0.05, false)] {
            let mut window = window(Tool::Zoom, true, |options| (options.zoom_all_windows, options.zoom_scrubby) = (true, false));
            let views = &mut window.state_mut().ui.views;
            (views[0].rotation, views[0].zoom, views[1].rotation) = (pressed, zoom, turned);
            window.run_steps(4);
            drag(&mut window, Modifiers::NONE, BY);
            let room = shown(&window, 1).rect.size();
            let (across, down) = (room.x / part[0] * zoom, room.y / part[1] * zoom);
            let want = if fills { across.max(down) } else { across.min(down) };
            let got = window.state().ui.views[1].zoom;
            assert!((got / want - 1.0).abs() < 1e-3, "turned by {pressed} and {turned}, fills {fills}: {got} is not {want}");
        }
    }
}

#[test]
fn a_rectangle_drag_that_zooms_out_steps_every_view_out() {
    for tool in [Tool::Zoom, Tool::Hand] {
        let window = framed(tool, Modifiers::ALT, true, true);
        for view in &window.state().ui.views {
            assert!((view.zoom - 2.0 / 3.0).abs() < 1e-3, "{tool:?}: {}", view.zoom);
        }
    }
}

#[test]
fn stretched_pixels_leave_the_other_views_share_of_the_screen() {
    // A tall rectangle, so the width of the view decides the zoom.
    let zoom = |stretched: bool| {
        let mut window = window(Tool::Zoom, true, |options| (options.zoom_all_windows, options.zoom_scrubby) = (true, false));
        let view = &mut window.state_mut().ui.view;
        (view.pixel_aspect_correction, view.pixel_aspect) = (stretched, "custom:2:Test".into());
        window.run_steps(4);
        assert_eq!(shown(&window, 1).aspect != 1.0, stretched);
        drag(&mut window, Modifiers::NONE, vec2(50.0, 100.0));
        window.state().ui.views[1].zoom
    };
    let (square, stretched) = (zoom(false), zoom(true));
    assert!((stretched / square - 1.0).abs() < 1e-3, "{stretched} is not {square}");
}
