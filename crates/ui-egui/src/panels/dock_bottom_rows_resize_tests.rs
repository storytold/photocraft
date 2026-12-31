//! The top edge of the bottom dock resizes all of its rows, not only the upper one (#28300).

use super::*;
use egui::{Event, Modifiers, PointerButton, Pos2, pos2, vec2};
use egui_kittest::Harness;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// A document over two panel rows, Paths over Channels, each at its least height.
fn harness() -> AppHarness {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.run("prefs.set", json!({"path": "interface.language", "value": "en"})).expect("set the fixture's language");
        app.run("file.new", json!({"width": 400, "height": 300})).expect("open a test document");
        app
    });
    h.run_steps(8);
    for panel in ["paths", "channels"] {
        let ctx = h.ctx.clone();
        let place = json!({"panel": panel, "anchor": CANVAS, "placement": DockPlacement::<String>::Edge(DockSide::Bottom)});
        crate::menus::invoke(h.state_mut(), &ctx, "window.panel.move", place).expect("dock the panel below the documents");
        h.run_steps(6);
    }
    // Both rows start at their least height, wherever a new row starts.
    drag_top_edge(&mut h, 2000.0);
    h
}

/// The heights of the two rows as drawn, the upper first.
fn rows(h: &AppHarness) -> [f32; 2] {
    let [paths, channels] = ["paths", "channels"].map(|panel| probe::group_rect(h, panel).expect("the row is drawn"));
    assert!(paths.bottom() <= channels.top() + 1.0, "Paths is the upper row");
    [paths.height(), channels.height()]
}

/// Drags from `from` down by `by` points and releases there.
fn drag(h: &mut AppHarness, from: Pos2, by: f32) {
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    h.event(button(from, true));
    h.run_steps(1);
    for step in 1..=6 {
        h.event(Event::PointerMoved(from + vec2(0.0, by * step as f32 / 6.0)));
        h.run_steps(2);
    }
    h.event(button(from + vec2(0.0, by), false));
    h.run_steps(6);
}

fn drag_top_edge(h: &mut AppHarness, by: f32) {
    let paths = probe::group_rect(h, "paths").expect("the upper row is drawn");
    drag(h, pos2(paths.center().x, paths.top()), by);
}

#[test]
fn the_top_edge_of_the_bottom_dock_resizes_every_row() {
    let mut h = harness();
    let least = rows(&h);

    drag_top_edge(&mut h, -240.0);
    let tall = rows(&h);
    assert!(tall[0] > least[0] + 60.0 && tall[1] > least[1] + 60.0, "both rows grow: {least:?} to {tall:?}");

    drag_top_edge(&mut h, 120.0);
    let lower = rows(&h);
    assert!(lower[0] < tall[0] - 30.0 && lower[1] < tall[1] - 30.0, "both rows shrink: {tall:?} to {lower:?}");

    drag_top_edge(&mut h, 2000.0);
    let end = rows(&h);
    assert!((end[0] - least[0]).abs() < 1.0 && (end[1] - least[1]).abs() < 1.0, "each stops at its least height: {least:?}, {end:?}");
    drag_top_edge(&mut h, 60.0);
    let still = rows(&h);
    assert!((end[0] - still[0]).abs() < 1.0 && (end[1] - still[1]).abs() < 1.0, "neither gets lower: {end:?} to {still:?}");
}

#[test]
fn the_divider_between_two_bottom_rows_moves_only_those_two() {
    let mut h = harness();
    drag_top_edge(&mut h, -240.0);
    let before = rows(&h);
    let canvas = h.state().last_canvas_rect;
    let channels = probe::group_rect(&h, "channels").expect("the lower row is drawn");
    drag(&mut h, pos2(channels.center().x, channels.top()), 40.0);
    let after = rows(&h);
    assert!(after[0] > before[0] + 20.0 && after[1] < before[1] - 20.0, "the divider moved: {before:?} to {after:?}");
    assert!((after.iter().sum::<f32>() - before.iter().sum::<f32>()).abs() < 1.0, "the rows keep their room: {before:?} to {after:?}");
    assert_eq!(h.state().last_canvas_rect, canvas, "the documents stay as they were");
}
