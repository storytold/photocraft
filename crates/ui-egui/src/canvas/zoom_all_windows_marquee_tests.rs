//! #28539: with Zoom All Windows on, a zoom rectangle fills the view as with Shift, and the other views (#28537) fill
//! with the same share of their documents. Real pointer input through the application window.

use egui::{Modifiers, Vec2, vec2};

use super::zoom_all_windows_drag_tests::{Window, command, drag, shown, window};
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
fn a_rectangle_drag_that_zooms_out_steps_every_view_out() {
    for tool in [Tool::Zoom, Tool::Hand] {
        let window = framed(tool, Modifiers::ALT, true, true);
        for view in &window.state().ui.views {
            assert!((view.zoom - 2.0 / 3.0).abs() < 1e-3, "{tool:?}: {}", view.zoom);
        }
    }
}
