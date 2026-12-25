//! #28497: Shift+drag with the Eraser's Erase to History (checkbox or Alt) locks to horizontal or
//! vertical, as its plain erase does. Driven through the real canvas input path.

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

const ALT_SHIFT: Modifiers = Modifiers { alt: true, ..Modifiers::SHIFT };

/// A blue layer whose history source is red, with `tool` active.
fn app(tool: Tool, mode: &str, erase_to_history: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    let snapshot = app.run("history.newSnapshot", json!({"name": "Red"})).unwrap()["snapshot"].clone();
    app.run("history.setSource", json!({"snapshot": snapshot})).unwrap();
    app.run("edit.fill", json!({"color": "#0000ff"})).unwrap();
    app.ui.tool = tool;
    app.ui.tool_options.eraser_mode = mode.into();
    app.ui.tool_options.erase_to_history = erase_to_history;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.run("tools.setBrush", json!({"brush": {"size": 16, "hardness": 1.0, "opacity": 1.0, "flow": 1.0, "smoothing": {"amount": 0}}})).unwrap();
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].center = [400.0, 300.0];
    app.ui.views[0].clear_pending();
    app
}

/// A drag from `from` to `to` in ten moves, with `mods` held throughout.
fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], mods: Modifiers) {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, mods);
    for i in 1..=10 {
        let t = f64::from(i) / 10.0;
        tool_event(app, ToolEvent::Move { x: from[0] + (to[0] - from[0]) * t, y: from[1] + (to[1] - from[1]) * t, pressure: 1.0 }, mods);
    }
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, mods);
}

/// The pixels of the active layer that are `restored` (red) or, for a plain erase, empty.
fn marked(app: &PhotocraftApp, restored: bool) -> Vec<(i32, i32)> {
    let st = app.session.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    let hit = |x, y| {
        let [r, _, b, a] = surface.rgba(x, y);
        if restored { r > 0.5 && b < 0.5 && a > 0.5 } else { a < 0.5 }
    };
    (0..600).flat_map(|y| (0..800).map(move |x| (x, y))).filter(|&(x, y)| hit(x, y)).collect()
}

/// Inclusive x and y ranges of `pixels`.
fn bounds(pixels: &[(i32, i32)]) -> [i32; 4] {
    let (xs, ys) = (pixels.iter().map(|p| p.0), pixels.iter().map(|p| p.1));
    [xs.clone().min().unwrap(), xs.max().unwrap(), ys.clone().min().unwrap(), ys.max().unwrap()]
}

/// The restored pixels of an Erase to History drag, set by the checkbox or by Alt.
fn restored(mode: &str, by_alt: bool, from: [f64; 2], to: [f64; 2]) -> Vec<(i32, i32)> {
    let mut app = app(Tool::Eraser, mode, !by_alt);
    drag(&mut app, from, to, if by_alt { ALT_SHIFT } else { Modifiers::SHIFT });
    marked(&app, true)
}

#[test]
fn erase_to_history_restores_the_band_a_plain_shift_drag_erases() {
    for mode in ["brush", "pencil", "block"] {
        for (to, horizontal) in [([300.0, 370.0], true), ([200.0, 340.0], false)] {
            let from = [100.0, 200.0];
            let mut plain = app(Tool::Eraser, mode, false);
            drag(&mut plain, from, to, Modifiers::SHIFT);
            let erased = marked(&plain, false);
            let [x0, x1, y0, y1] = bounds(&erased);
            assert_eq!(x1 - x0 > 100, horizontal, "{mode} to {to:?}: the plain erase's band");
            assert_eq!(y1 - y0 > 100, !horizontal, "{mode} to {to:?}: the plain erase's band");
            for by_alt in [false, true] {
                assert!(restored(mode, by_alt, from, to) == erased, "{mode} to {to:?}, Alt {by_alt}: the plain erase's pixels");
            }
        }
    }
}

/// The reference application's measured bands in Block mode.
#[test]
fn block_restores_the_measured_bands() {
    for by_alt in [false, true] {
        let band = restored("block", by_alt, [100.0, 200.0], [300.0, 260.0]);
        assert_eq!((bounds(&band), band.len()), ([93, 308, 193, 208], 3456), "horizontal, Alt {by_alt}");
        let band = restored("block", by_alt, [500.0, 100.0], [540.0, 350.0]);
        assert_eq!((bounds(&band), band.len()), ([493, 508, 93, 358], 4256), "vertical, Alt {by_alt}");
    }
}

#[test]
fn the_history_brush_keeps_its_45_degree_lock() {
    let mut app = app(Tool::HistoryBrush, "block", false);
    drag(&mut app, [100.0, 200.0], [300.0, 370.0], Modifiers::SHIFT);
    let band = marked(&app, true);
    assert!(band.contains(&(200, 300)), "the diagonal is restored");
    assert!(!band.contains(&(200, 200)), "no horizontal band");
}
