//! #28299: docks can be resized until only a strip of the document area is left, the open document panes survive that,
//! and a column with Layers gets as narrow as in the reference application.

use craft::behavior::dock::Action;
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};
use egui_kittest::Harness;
use serde_json::json;

use super::layers_min_width_tests::assert_layers_header_whole;
use super::{PhotocraftApp, apply, probe};
use crate::canvas::arranged_cells;
use crate::theme::AppTheme;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// The app with `documents` open and Layers, with Channels behind it, in a column of its own left of them.
fn harness(documents: usize) -> AppHarness {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("prefs.set", json!({"path": "interface.language", "value": "en"})).unwrap();
        for i in 0..documents {
            app.run("file.new", json!({"width": 400, "height": 300, "name": format!("W{i}")})).unwrap();
        }
        app
    });
    h.run_steps(6);
    invoke(&mut h, "window.panel.move", json!({"panel": "layers", "anchor": "toolbar", "zone": "right", "group": true}));
    h
}

fn invoke(h: &mut AppHarness, id: &str, params: serde_json::Value) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, id, params).unwrap();
    h.run_steps(6);
}

fn drag(h: &mut AppHarness, from: Pos2, to: Pos2) {
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    h.event(button(from, true));
    h.run_steps(1);
    for step in 1..=4 {
        h.event(Event::PointerMoved(from + (to - from) * (step as f32 / 4.0)));
        h.run_steps(1);
    }
    h.event(button(to, false));
    h.run_steps(6);
}

/// The document area.
fn area(h: &AppHarness) -> Rect {
    h.state().last_canvas_rect
}

/// The canvases of the arranged panes, in pane order.
fn panes(h: &AppHarness) -> Vec<Rect> {
    arranged_cells(h.state(), area(h)).expect("the arrangement still shows").into_iter().map(|(_, rect)| rect).collect()
}

fn assert_same_panes(before: &[Rect], after: &[Rect]) {
    assert_eq!(before.len(), after.len(), "no pane closes or merges");
    for (was, is) in before.iter().zip(after) {
        assert!((was.min - is.min).length() < 2.0 && (was.max - is.max).length() < 2.0, "a pane comes back to its place: {was:?} -> {is:?}");
    }
}

#[test]
fn a_side_column_widens_until_a_strip_of_the_documents_is_left_and_six_panes_survive() {
    let mut h = harness(6);
    invoke(&mut h, "window.arrange.sixUp", json!({}));
    let (start, before) = (area(&h), panes(&h));
    assert_eq!(before.len(), 6);
    let edge = |h: &AppHarness| pos2(probe::group_rect(h, "layers").expect("the Layers column").right() - 1.0, start.center().y);
    let from = edge(&h);

    drag(&mut h, from, pos2(start.right(), from.y));
    let least = area(&h);
    assert!(least.width() > 0.0 && least.width() < 45.0, "about 30 points of the documents stay: {start:?} -> {least:?}");
    assert_eq!(panes(&h).len(), 6, "no pane closes or merges");

    let at = edge(&h);
    drag(&mut h, at, from);
    assert_same_panes(&before, &panes(&h));
}

#[test]
fn the_bottom_dock_rises_until_a_strip_of_the_documents_is_left_and_six_panes_survive() {
    let mut h = harness(6);
    invoke(&mut h, "window.panel.move", json!({"panel": "paths", "anchor": "canvas", "zone": "bottom"}));
    invoke(&mut h, "window.arrange.sixUp", json!({}));
    let (start, before) = (area(&h), panes(&h));
    assert_eq!(before.len(), 6);
    let edge = |h: &AppHarness| pos2(start.center().x, probe::group_rect(h, "paths").expect("Paths below the documents").top() - 1.0);
    let from = edge(&h);

    drag(&mut h, from, pos2(from.x, 0.0));
    let least = area(&h);
    assert!(least.height() > 0.0 && least.height() < 45.0, "a strip of the documents stays: {start:?} -> {least:?}");
    assert_eq!(panes(&h).len(), 6, "no pane closes or merges");

    let at = edge(&h);
    drag(&mut h, at, from);
    assert_same_panes(&before, &panes(&h));
}

#[test]
fn a_layers_column_narrows_with_its_header_controls_whole() {
    let mut h = harness(1);
    h.state_mut().run("layer.new.layer", json!({"name": "Layer 1"})).unwrap();
    assert!(probe::group_of(h.state(), "layers").contains(&"channels".to_owned()), "Channels shares the column, as measured");
    apply(h.state_mut(), vec![Action::resize_column("layers".to_owned(), 100.0)]).unwrap();
    h.run_steps(6);
    let width = probe::group_rect(&h, "layers").expect("the Layers column").width();
    assert!(width > 195.0 && width < 215.0, "the column narrows to about 208 points: {width}");
    assert_layers_header_whole(&h, "narrowed column");
}
