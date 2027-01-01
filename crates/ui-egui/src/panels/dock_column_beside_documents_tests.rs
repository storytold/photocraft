//! A panel dropped at the left or right edge of the documents becomes a dock column with a collapse bar, like the
//! column a drop at the toolbar's edge makes (#28295). The drags run through the whole app, as a user makes them.

use super::*;
use craft::behavior::dock::Column;
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn harness() -> AppHarness {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.run("prefs.set", json!({"path": "interface.language", "value": "en"})).expect("set the fixture's language");
        app.run("file.new", json!({"width": 400, "height": 300})).expect("open a test document");
        app
    });
    h.run_steps(8);
    h
}

fn invoke(h: &mut AppHarness, command: &str, params: Value) -> Result<Value, String> {
    let ctx = h.ctx.clone();
    let reply = crate::menus::invoke(h.state_mut(), &ctx, command, params);
    h.run_steps(6);
    reply
}

/// The dock column holding `panel`, and the dock's edge.
fn column(h: &AppHarness, panel: &str) -> Option<(DockEdge, Column<String>)> {
    let layout = h.state().ui.docking.layout();
    let place = layout.place(&panel.to_owned())?;
    let PanelPlace::Dock { path, .. } = &place else { return None };
    let edge = [DockEdge::Start, DockEdge::End].into_iter().find(|edge| layout.dock_path(*edge).as_ref() == Some(path))?;
    Some((edge, layout.column(&place)?.clone()))
}

/// The rect of the tab group holding `panel`, as drawn.
fn shown(h: &AppHarness, panel: &str) -> Rect {
    probe::group_rect(h, panel).unwrap_or_else(|| panic!("{panel} is drawn"))
}

/// How far inside the documents a drop still lies in the band along the edge of the dock beside them, which reaches half
/// the dock's edge band (12 pt) past the edge.
const REACH_INTO_DOCUMENTS: f32 = 6.0;

/// A point just inside the documents' left or right edge, past the edge of the dock beside them.
fn beside_documents(h: &AppHarness, left: bool) -> Pos2 {
    let middle = h.state().last_canvas_rect.center();
    let columns = probe::dock_columns(&h.ctx);
    let x = if left {
        columns.iter().map(|rect| rect.right()).filter(|x| *x < middle.x).fold(0.0, f32::max) + REACH_INTO_DOCUMENTS
    } else {
        columns.iter().map(|rect| rect.left()).filter(|x| *x > middle.x).fold(f32::INFINITY, f32::min) - REACH_INTO_DOCUMENTS
    };
    pos2(x, middle.y)
}

/// Drags the tab labelled `label` to `to` and releases it there.
fn drag_tab(h: &mut AppHarness, label: &str, to: Pos2) {
    let from =
        h.query_all_by_label(label).find(|node| node.accesskit_node().role() == egui::accesskit::Role::Tab).expect("the panel's tab shows").rect().center();
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    h.event(button(from, true));
    h.run_steps(1);
    for step in 1..=6 {
        h.event(Event::PointerMoved(from.lerp(to, step as f32 / 6.0)));
        h.run_steps(2);
    }
    h.event(button(to, false));
    h.run_steps(6);
}

/// The left edge of the documents takes a panel as the toolbar's right edge does: the same column, as wide, next to the
/// toolbar. It runs past a bottom dock, which gets narrower, and collapses to icons from its bar's command.
#[test]
fn a_panel_dropped_at_the_documents_left_edge_becomes_a_full_height_column() {
    let mut beside_toolbar = harness();
    invoke(&mut beside_toolbar, "window.panel.move", json!({"panel": "layers", "anchor": "toolbar", "zone": "right"})).unwrap();

    let mut h = harness();
    let at = beside_documents(&h, true);
    drag_tab(&mut h, "Layers", at);
    let (edge, layers) = column(&h, "layers").expect("a dock column, not a split beside the documents");
    assert_eq!((edge, &layers), (DockEdge::Start, &column(&beside_toolbar, "layers").unwrap().1));
    assert_eq!(h.state().last_canvas_rect, beside_toolbar.state().last_canvas_rect, "the documents get the same room");

    let expanded = h.state().last_canvas_rect;
    invoke(&mut h, "window.panel.iconic", json!({"panel": "layers"})).expect("the column collapses");
    assert!(column(&h, "layers").unwrap().1.iconic && h.state().last_canvas_rect.left() < expanded.left());

    let mut h = harness();
    invoke(&mut h, "window.panel.move", json!({"panel": "paths", "anchor": "canvas", "zone": "bottom"})).unwrap();
    let bottom = shown(&h, "paths");
    let at = beside_documents(&h, true);
    drag_tab(&mut h, "Layers", at);
    let (layers, narrowed) = (shown(&h, "layers"), shown(&h, "paths"));
    assert!(layers.bottom() >= narrowed.bottom() - 1.0 && layers.right() <= narrowed.left() + 1.0, "{layers:?} beside {narrowed:?}");
    assert!(narrowed.width() < bottom.width(), "the bottom dock gives the column its room");
}

/// The documents' left edge is one drop spot over its whole height: a drop alongside the bottom dock, below the
/// documents, makes the same full-height column as one at the documents' height (the issue asked for a split there).
#[test]
fn a_panel_dropped_at_the_documents_left_edge_at_the_bottom_docks_height_becomes_the_column() {
    let mut h = harness();
    invoke(&mut h, "window.panel.move", json!({"panel": "paths", "anchor": "canvas", "zone": "bottom"})).unwrap();
    let bottom = shown(&h, "paths");
    let documents = h.state().last_canvas_rect;
    let at = pos2(beside_documents(&h, true).x, bottom.center().y);
    assert!(at.y > documents.bottom(), "the drop lies below the documents, alongside the bottom dock: {at:?} {documents:?}");
    drag_tab(&mut h, "Layers", at);
    let (edge, _) = column(&h, "layers").expect("a dock column, not a split beside the bottom dock");
    assert_eq!(edge, DockEdge::Start);
    let (layers, narrowed) = (shown(&h, "layers"), shown(&h, "paths"));
    assert!(layers.bottom() >= narrowed.bottom() - 1.0 && layers.right() <= narrowed.left() + 1.0, "{layers:?} beside {narrowed:?}");
    assert!(narrowed.width() < bottom.width(), "the bottom dock gives the column its room");
}

/// The right edge of the documents makes the column between them and the right dock.
#[test]
fn a_panel_dropped_at_the_documents_right_edge_becomes_a_column_beside_the_right_dock() {
    let mut h = harness();
    invoke(&mut h, "window.panel.move", json!({"panel": "paths", "anchor": "canvas", "zone": "bottom"})).unwrap();
    let at = beside_documents(&h, false);
    drag_tab(&mut h, "Layers", at);
    let (edge, _) = column(&h, "layers").expect("a dock column, not a split beside the documents");
    assert_eq!(edge, DockEdge::End);
    let (layers, paths, color) = (shown(&h, "layers"), shown(&h, "paths"), shown(&h, "color"));
    assert!(paths.right() <= layers.left() + 1.0 && layers.right() <= color.left() + 1.0, "{paths:?} {layers:?} {color:?}");
    assert!(layers.bottom() >= paths.bottom() - 1.0, "past the bottom dock");

    let expanded = h.state().last_canvas_rect;
    invoke(&mut h, "window.panel.iconic", json!({"panel": "layers", "iconic": true})).expect("the column collapses");
    assert!(column(&h, "layers").unwrap().1.iconic && h.state().last_canvas_rect.right() > expanded.right());

    // Its own edge takes it nowhere: the release leaves the column where it is, as wide, instead of floating the panel.
    invoke(&mut h, "window.panel.iconic", json!({"panel": "layers", "iconic": false})).unwrap();
    crate::panel_docking::apply(h.state_mut(), vec![Action::resize_column("layers".to_owned(), 380.0)]).unwrap();
    h.run_steps(6);
    let before = column(&h, "layers");
    assert!(before.as_ref().is_some_and(|(_, layers)| layers.width.is_some()), "the user's own width: {before:?}");
    let at = beside_documents(&h, false);
    drag_tab(&mut h, "Layers", at);
    assert_eq!(column(&h, "layers"), before, "the same column, as wide as the user made it");
}

/// A layout saved while such a drop still made a split opens with the split, and the panel moves on from there.
#[test]
fn a_saved_split_beside_the_documents_still_opens() {
    let mut h = harness();
    let split = Action::move_beside("layers".to_owned(), registry::CANVAS.to_owned(), DockPlacement::Edge(DockSide::Start));
    Arc::make_mut(&mut h.state_mut().ui.docking).apply(split, false, |_: &String| Permissions::ALL).unwrap();
    let saved = snapshot(h.state());

    let mut h = harness();
    crate::dock::apply(h.state_mut(), &saved);
    h.run_steps(6);
    let layout = h.state().ui.docking.layout();
    assert!(matches!(layout.place(&"layers".to_owned()), Some(PanelPlace::Node(_))), "{layout:?}");
    assert!(shown(&h, "layers").right() <= h.state().last_canvas_rect.left() + 1.0);
    let error = invoke(&mut h, "window.panel.iconic", json!({"panel": "layers"})).expect_err("a split has no column to collapse");
    assert!(error.contains("not in a dock column") && !error.contains("hidden"), "{error}");
    invoke(&mut h, "window.panel.move", json!({"panel": "layers", "anchor": "toolbar", "zone": "right"})).unwrap();
    assert_eq!(column(&h, "layers").map(|(edge, _)| edge), Some(DockEdge::Start));
}
