//! #589: layers dragged onto another document's tab, then dropped on its canvas, are copied there.

use craft::behavior::kurbo::Point;
use craft::ui::canvas::ToolHost;
use egui::{Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::CanvasHost;
use crate::state::Tool;

/// Document `d`'s view of `rect` (the canvas area, or a tile of it), as the transfer maps the pointer.
fn view_of(app: &PhotocraftApp, d: usize, rect: Rect) -> craft::behavior::CanvasView {
    app.ui.views[d].canvas_view(rect, app.canvas_ppp(), app.ui.view.flip_horizontal, app.ui.view.display_aspect())
}

/// The active document's view of the canvas area.
fn active_view(app: &PhotocraftApp) -> craft::behavior::CanvasView {
    view_of(app, app.session.active_index().unwrap(), app.last_canvas_rect)
}

fn to_screen(view: &craft::behavior::CanvasView, x: f64, y: f64) -> Pos2 {
    view.to_screen(Point::new(x, y))
}

fn to_doc(view: &craft::behavior::CanvasView, p: Pos2) -> [f64; 2] {
    let at = view.to_doc(p);
    [at.x, at.y]
}

/// Lays the open documents out side by side, as Window › Arrange › 2-up Vertical does, and returns the
/// two tiles `(document, rect)`.
fn tile(h: &mut Harness<'_, Box<PhotocraftApp>>) -> Vec<(usize, Rect)> {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.twoUpVertical", json!({})).unwrap();
    h.run_steps(3);
    crate::canvas::arranged_cells(h.state(), h.state().last_canvas_rect).expect("the documents are tiled")
}

/// "source-doc" (40×30) with a red 10×10 square at (4, 6) on layer "paint", and "dest-doc"
/// (60×50). The source is active.
fn harness() -> (Harness<'static, Box<PhotocraftApp>>, LayerId) {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 40, "height": 30, "name": "source-doc"})).unwrap();
    let paint = LayerId(s.execute("layer.new.layer", json!({"name": "paint"})).unwrap()["layer"].as_u64().unwrap());
    s.execute("select.rect", json!({"x": 4, "y": 6, "width": 10, "height": 10})).unwrap();
    s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("file.new", json!({"width": 60, "height": 50, "name": "dest-doc"})).unwrap();
    s.set_active(0);
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default())
    });
    h.run_steps(8);
    (h, paint)
}

/// A document tab of the strip, found by its accessible name (the document's name, then its detail). The document's
/// canvas carries the name too, so the query takes the tab.
fn tab(h: &Harness<'_, Box<PhotocraftApp>>, name: &str) -> Pos2 {
    let name = name.to_owned();
    h.get_by(move |n| n.role() == egui::accesskit::Role::Tab && n.label().is_some_and(|l| l.starts_with(&name))).rect().center()
}

/// Press at `path[0]`, move through the rest (a few frames at each) and release at the last
/// point with `release` held.
fn drag_along(h: &mut Harness<'_, Box<PhotocraftApp>>, path: &[Pos2], release: Modifiers) {
    drag_along_pressed(h, path, Modifiers::NONE, release);
}

/// [`drag_along`], with `press` held from the press on (⌥ for a Move-tool copy).
fn drag_along_pressed(h: &mut Harness<'_, Box<PhotocraftApp>>, path: &[Pos2], press: Modifiers, release: Modifiers) {
    let first = path[0];
    h.event(egui::Event::ModifiersChanged(press));
    h.event(egui::Event::PointerMoved(first));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: first, button: PointerButton::Primary, pressed: true, modifiers: press });
    h.run_steps(1);
    for w in path.windows(2) {
        for k in 1..=4 {
            h.event(egui::Event::PointerMoved(w[0] + (w[1] - w[0]) * (k as f32 / 4.0)));
            h.run_steps(1);
        }
        h.run_steps(2);
    }
    let last = path[path.len() - 1];
    h.event(egui::Event::ModifiersChanged(release));
    h.event(egui::Event::PointerButton { pos: last, button: PointerButton::Primary, pressed: false, modifiers: release });
    h.run_steps(3);
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(1);
}

/// The copy in "dest-doc" (its active layer) and its bounds.
fn copy(h: &Harness<'_, Box<PhotocraftApp>>) -> (String, Rect) {
    let st = h.state().session.active().unwrap();
    assert_eq!(st.doc.name, "dest-doc", "the destination is shown");
    let l = st.active_layer.and_then(|id| st.doc.layer(id)).unwrap();
    let b = photocraft_engine::layer_multi_cmds::layer_bounds(l).unwrap();
    (l.name.clone(), Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32)))
}

fn source_square(h: &Harness<'_, Box<PhotocraftApp>>, paint: LayerId) -> photocraft_geom::Rect {
    let doc = &h.state().session.documents()[0].doc;
    photocraft_engine::layer_multi_cmds::layer_bounds(doc.layer(paint).unwrap()).unwrap()
}

#[test]
fn move_selection_across_tab_copies_only_selected_pixels_and_keeps_source_history() {
    let (mut h, paint) = harness();
    h.state_mut().ui.tool = Tool::Move;
    h.state_mut().run("select.rect", json!({"x": 7, "y": 8, "width": 3, "height": 4})).unwrap();
    h.run_steps(2);
    let before = h.state().session.documents()[0].doc.clone();
    let history = h.state().session.documents()[0].history.entries().len();
    let grab = to_screen(&active_view(h.state()), 8.0, 10.0);
    let over_tab = tab(&h, "dest-doc");
    let drop = h.state().last_canvas_rect.center();
    drag_along(&mut h, &[grab, over_tab, drop], Modifiers::NONE);
    let (_, r) = copy(&h);
    assert_eq!(r.size(), vec2(3.0, 4.0));
    let at = to_doc(&active_view(h.state()), drop);
    assert!((r.min.x - (7.0 + at[0] - 8.0) as f32).abs() <= 1.0);
    assert_eq!(*h.state().session.documents()[0].doc, *before);
    assert_eq!(h.state().session.documents()[0].history.entries().len(), history);
    assert_eq!(source_square(&h, paint), photocraft_geom::Rect::new(4, 6, 14, 16));
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(h.state().session.documents()[1].doc.layers.len(), 1);
}

/// #27053: pressed outside the selection, the drag takes the whole layer to the other document, as without a selection.
#[test]
fn a_drag_from_outside_the_selection_onto_a_tab_copies_the_whole_layer() {
    let (mut h, paint) = harness();
    h.state_mut().ui.tool = Tool::Move;
    h.state_mut().run("select.rect", json!({"x": 7, "y": 8, "width": 3, "height": 4})).unwrap();
    h.run_steps(2);
    let before = h.state().session.documents()[0].doc.clone();
    let square = source_square(&h, paint);
    // On the painted square, beside the selected pixels.
    let grab = to_screen(&active_view(h.state()), 12.5, 14.5);
    let over_tab = tab(&h, "dest-doc");
    let drop = h.state().last_canvas_rect.center();
    drag_along(&mut h, &[grab, over_tab, drop], Modifiers::NONE);
    let (name, r) = copy(&h);
    assert_eq!((name.as_str(), r.size()), ("paint", vec2(square.width() as f32, square.height() as f32)));
    assert_eq!(*h.state().session.documents()[0].doc, *before, "the source and its selection stay");
}

#[test]
fn a_selection_dropped_outside_documents_copies_nothing() {
    let (mut h, _) = harness();
    h.state_mut().ui.tool = Tool::Move;
    h.state_mut().run("select.rect", json!({"x": 7, "y": 8, "width": 3, "height": 4})).unwrap();
    h.run_steps(2);
    let before = h.state().session.documents()[0].doc.clone();
    let grab = to_screen(&active_view(h.state()), 8.0, 10.0);
    let dest = tab(&h, "dest-doc");
    drag_along(&mut h, &[grab, dest, Pos2::new(-10.0, -10.0)], Modifiers::NONE);
    assert_eq!(*h.state().session.documents()[0].doc, *before);
    assert_eq!(h.state().session.documents()[1].doc.layers.len(), 1);
}

#[test]
fn a_selection_can_be_dragged_directly_between_tiled_canvases() {
    let (mut h, _) = harness();
    h.state_mut().ui.tool = Tool::Move;
    h.state_mut().run("select.rect", json!({"x": 7, "y": 8, "width": 3, "height": 4})).unwrap();
    let cells = tile(&mut h);
    let before = h.state().session.documents()[0].doc.clone();
    let grab = to_screen(&view_of(h.state(), 0, cells[0].1.shrink(1.0)), 8.0, 10.0);
    let drop = cells[1].1.center();
    drag_along(&mut h, &[grab, drop], Modifiers::NONE);
    assert_eq!(copy(&h).1.size(), vec2(3.0, 4.0));
    assert_eq!(*h.state().session.documents()[0].doc, *before);
}

#[test]
fn a_plain_layer_can_be_dragged_directly_between_tiled_canvases() {
    let (mut h, paint) = harness();
    h.state_mut().ui.tool = Tool::Move;
    let cells = tile(&mut h);
    let before = source_square(&h, paint);
    let grab = to_screen(&view_of(h.state(), 0, cells[0].1.shrink(1.0)), 9.0, 11.0);
    let drop = cells[1].1.center();
    drag_along(&mut h, &[grab, drop], Modifiers::NONE);
    let (name, copied) = copy(&h);
    assert_eq!(name, "paint");
    assert_eq!(copied.size(), vec2(10.0, 10.0));
    assert_eq!(source_square(&h, paint), before, "the tiled transfer preserves the source layer");
}

#[test]
fn a_tiled_selection_drag_that_returns_to_its_source_still_moves_there() {
    let (mut h, _) = harness();
    h.state_mut().ui.tool = Tool::Move;
    h.state_mut().run("select.rect", json!({"x": 7, "y": 8, "width": 3, "height": 4})).unwrap();
    let cells = tile(&mut h);
    let before = h.state().session.documents()[0].doc.clone();
    let history = h.state().session.documents()[0].history.past_len();
    let source_view = view_of(h.state(), 0, cells[0].1.shrink(1.0));
    let grab = to_screen(&source_view, 8.0, 10.0);
    let moved = to_screen(&source_view, 13.0, 10.0);
    assert!(cells[0].1.contains(moved), "release {moved:?} is outside source cell {:?}", cells[0].1);
    drag_along(&mut h, &[grab, cells[1].1.center(), moved], Modifiers::NONE);
    let state = h.state();
    assert_eq!(*state.session.documents()[0].doc, *before, "a selection move remains floating until it is dropped");
    let floating = state.session.documents()[0].floating.as_ref().expect("returning to the source preserves and releases the original move drag");
    assert!(floating.moved);
    assert_ne!(floating.offset, (0, 0));
    assert_eq!(state.session.documents()[0].history.past_len(), history);
    assert_eq!(h.state().session.documents()[1].doc.layers.len(), 1);
}

#[test]
fn an_option_drag_of_a_moved_float_onto_a_tab_keeps_the_source_float() {
    let (mut h, _) = harness();
    h.state_mut().ui.tool = Tool::Move;
    h.state_mut().run("select.rect", json!({"x": 7, "y": 8, "width": 3, "height": 4})).unwrap();
    h.state_mut().run("select.float", json!({"dx": 5, "dy": 0})).unwrap();
    h.run_steps(2);
    let source = &h.state().session.documents()[0];
    let (before, history) = (source.doc.clone(), source.history.past_len());
    assert!(photocraft_engine::float_cmds::floating(source).is_some_and(|f| f.offset == (5, 0)));
    let grab = to_screen(&active_view(h.state()), 13.0, 10.0);
    let over_tab = tab(&h, "dest-doc");
    let drop = h.state().last_canvas_rect.center();
    drag_along_pressed(&mut h, &[grab, over_tab, drop], Modifiers::ALT, Modifiers::NONE);
    assert_eq!(copy(&h).1.size(), vec2(3.0, 4.0));
    let source = &h.state().session.documents()[0];
    assert_eq!(*source.doc, *before);
    assert_eq!(source.history.past_len(), history);
    // The rollback of the ⌥-drag's drop-and-copy raised the revision: the restored float must
    // still count as floating over it, or the earlier move is lost.
    let float = photocraft_engine::float_cmds::floating(source).expect("the moved float survives the transfer");
    assert_eq!(float.offset, (5, 0));
}

/// A moved float in "source-doc", the Move tool, and an ⌥-press on it, moved a little so the
/// drag has dropped the float and floats its copy. Returns the tab of "dest-doc".
fn option_drag_of_a_moved_float(h: &mut Harness<'_, Box<PhotocraftApp>>) -> Pos2 {
    h.state_mut().ui.tool = Tool::Move;
    h.state_mut().run("select.rect", json!({"x": 7, "y": 8, "width": 3, "height": 4})).unwrap();
    h.state_mut().run("select.float", json!({"dx": 5, "dy": 0})).unwrap();
    h.run_steps(2);
    let grab = to_screen(&active_view(h.state()), 13.0, 10.0);
    h.event(egui::Event::ModifiersChanged(Modifiers::ALT));
    h.event(egui::Event::PointerMoved(grab));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: grab, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::ALT });
    h.run_steps(1);
    for k in 1..=4 {
        h.event(egui::Event::PointerMoved(grab + vec2(0.0, 10.0 * k as f32)));
        h.run_steps(1);
    }
    tab(h, "dest-doc")
}

fn release_at(h: &mut Harness<'_, Box<PhotocraftApp>>, p: Pos2) {
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.event(egui::Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);
}

#[test]
fn an_edit_during_an_option_drag_of_a_float_is_not_taken_back_by_a_tab_hover() {
    let (mut h, paint) = harness();
    let over_tab = option_drag_of_a_moved_float(&mut h);
    // An edit lands while the button is still held (as an opacity key would).
    h.state_mut().run("layer.setProps", json!({"layer": paint.0, "opacity": 0.3})).unwrap();
    h.run_steps(1);
    for k in 1..=4 {
        h.event(egui::Event::PointerMoved(over_tab + vec2(0.0, k as f32)));
        h.run_steps(1);
    }
    let opacity = |h: &Harness<'_, Box<PhotocraftApp>>| h.state().session.documents()[0].doc.layer(paint).unwrap().opacity;
    assert!((opacity(&h) - 0.3).abs() < 1e-6, "the hover took the opacity edit back");
    release_at(&mut h, over_tab);
    assert!((opacity(&h) - 0.3).abs() < 1e-6, "the release took the opacity edit back");
    assert_eq!(h.state().session.documents()[1].doc.layers.len(), 1, "nothing is copied over a later edit");
}

/// The same for an ⌥-drag of the whole layer, also one pressed outside a selection (#27053): the copy is under the
/// edit, so it can't be taken back alone.
#[test]
fn an_edit_during_an_option_drag_of_a_layer_is_not_taken_back_by_a_tab_hover() {
    let (mut h, paint) = harness();
    h.state_mut().ui.tool = Tool::Move;
    h.state_mut().run("select.rect", json!({"x": 7, "y": 8, "width": 3, "height": 4})).unwrap();
    h.run_steps(2);
    let grab = to_screen(&active_view(h.state()), 12.5, 14.5);
    h.event(egui::Event::ModifiersChanged(Modifiers::ALT));
    h.event(egui::Event::PointerMoved(grab));
    h.event(egui::Event::PointerButton { pos: grab, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::ALT });
    h.run_steps(1);
    for k in 1..=4 {
        h.event(egui::Event::PointerMoved(grab + vec2(0.0, 10.0 * k as f32)));
        h.run_steps(1);
    }
    assert!(crate::move_mods::duplicated(h.state()), "the drag made its copy");
    h.state_mut().run("layer.setProps", json!({"layer": paint.0, "opacity": 0.3})).unwrap();
    h.run_steps(1);
    let over_tab = tab(&h, "dest-doc");
    for k in 1..=4 {
        h.event(egui::Event::PointerMoved(over_tab + vec2(0.0, k as f32)));
        h.run_steps(1);
    }
    let opacity = h.state().session.documents()[0].doc.layer(paint).unwrap().opacity;
    assert!((opacity - 0.3).abs() < 1e-6, "the hover took the opacity edit back");
    release_at(&mut h, over_tab);
    assert_eq!(h.state().session.documents()[1].doc.layers.len(), 1, "nothing is copied over a later edit");
}

#[test]
fn a_tab_hover_that_cannot_take_the_option_drag_back_keeps_the_move_going() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let (mut h, _) = harness();
    let over_tab = option_drag_of_a_moved_float(&mut h);
    // A background job locks the source: the rollback can't run.
    let gate = Arc::new(AtomicBool::new(false));
    let open = gate.clone();
    h.state_mut()
        .session
        .start_job(
            "test.slow",
            json!({}),
            "Slow",
            true,
            move |ctx| {
                while !open.load(Ordering::Relaxed) {
                    ctx.check()?;
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                Ok(())
            },
            |_, ()| Ok(json!({})),
        )
        .unwrap();
    assert!(h.state().session.active_job().is_some());
    for k in 1..=4 {
        h.event(egui::Event::PointerMoved(over_tab + vec2(0.0, k as f32)));
        h.run_steps(1);
    }
    // Still the same ⌥-drag of the copy, its modifier state intact.
    assert_eq!(h.state().session.active().unwrap().doc.name, "source-doc");
    assert!(crate::layer_transfer::pointer_if_armed(h.state(), &h.ctx).is_some(), "the Move drag is still under way");
    assert!(crate::move_mods::copying(h.state(), false), "the drag's move state was cleared");
    gate.store(true, Ordering::Relaxed);
    release_at(&mut h, over_tab);
}

#[test]
fn a_layers_panel_drag_onto_a_tab_drops_the_layer_where_it_is_released() {
    let (mut h, _) = harness();
    let row = crate::layers_panel_nodes::row(&h, "paint").center();
    let over_tab = tab(&h, "dest-doc");
    let drop = h.state().last_canvas_rect.center();
    drag_along(&mut h, &[row, over_tab, drop], Modifiers::NONE);
    let at = to_doc(&active_view(h.state()), drop);
    let (name, r) = copy(&h);
    assert_eq!(name, "paint");
    assert!((r.center().x - at[0] as f32).abs() <= 1.0 && (r.center().y - at[1] as f32).abs() <= 1.0, "centred on the drop point {at:?}: {r:?}");
    assert_eq!(h.state().session.documents()[0].doc.layers.len(), 2, "the source keeps its layers");
    assert_eq!(h.state().session.active().unwrap().doc.layers.len(), 2);
}

/// Full Screen Mode With Menu Bar: the toolbar and the panels lie over the canvas rect (#32065). A point on the
/// toolbar's Move Tool button, a dock point inside it.
fn dock_over_canvas(h: &mut Harness<'static, Box<PhotocraftApp>>) -> Pos2 {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "view.screenMode.fullScreenWithMenuBar", json!({})).unwrap();
    h.run_steps(8);
    let tools: Vec<Pos2> = h.query_all_by_label_contains("Move Tool").map(|n| n.rect().center()).collect();
    let at = *tools.iter().find(|at| h.state().dock_model.covers(**at)).unwrap_or_else(|| panic!("a tool of the toolbar lies over the canvas: {tools:?}"));
    assert!(h.state().last_canvas_rect.contains(at), "the canvas rect reaches under the dock");
    at
}

/// This mode shows no tabs, so the drag takes the other document in as a tab's hover does ([`over_tab`]).
#[test]
fn a_layers_panel_drag_released_over_a_dock_that_lies_over_the_canvas_copies_nothing() {
    for on_dock in [true, false] {
        let (mut h, _) = harness();
        let dock = dock_over_canvas(&mut h);
        let release = if on_dock { dock } else { h.state().last_canvas_rect.center() };
        let row = crate::layers_panel_nodes::row(&h, "paint").center();
        h.event(egui::Event::PointerMoved(row));
        h.run_steps(1);
        h.event(egui::Event::PointerButton { pos: row, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
        h.run_steps(1);
        for k in 1..=4 {
            h.event(egui::Event::PointerMoved(row + vec2(-20.0, 5.0) * k as f32));
            h.run_steps(1);
        }
        let (ctx, dest) = (h.ctx.clone(), crate::canvas::document_windows::front_key(h.state(), 1).expect("the destination has a view"));
        super::over_tab(h.state_mut(), &ctx, dest);
        h.run_steps(2);
        assert_eq!(h.state().session.active().unwrap().doc.name, "dest-doc", "the destination shows during the drag");
        h.event(egui::Event::PointerMoved(release));
        h.run_steps(2);
        release_at(&mut h, release);
        let copies = usize::from(!on_dock);
        assert_eq!(h.state().session.documents()[1].doc.layers.len(), 1 + copies, "only the bare canvas takes a copy (on the dock: {on_dock})");
        assert_eq!(h.state().session.documents()[0].doc.layers.len(), 2, "the source keeps its layers");
    }
}

#[test]
fn a_layer_row_reordered_over_a_filled_frame_beneath_the_dock_keeps_the_frame_content() {
    // One 3000 × 1500 document at 100 %, so its frame, which fills it, lies under the dock as well.
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 3000, "height": 1500, "name": "framed"})).unwrap();
    let painted = |s: &mut photocraft_engine::Session, name: &str, x: u32| {
        let id = s.execute("layer.new.layer", json!({"name": name})).unwrap()["layer"].as_u64().unwrap();
        s.execute("select.rect", json!({"x": x, "y": 0, "width": 200, "height": 200})).unwrap();
        s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        id
    };
    let old = painted(&mut s, "Old", 0);
    painted(&mut s, "Dragged", 300);
    painted(&mut s, "Other", 600);
    let frame = s.execute("layer.new.frame", json!({"name": "Frame", "x": 0, "y": 0, "width": 3000, "height": 1500})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.frame.setContent", json!({"layer": frame, "content": old})).unwrap();
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default())
    });
    h.run_steps(8);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "view.actualPixels", json!({})).unwrap();
    let dock = dock_over_canvas(&mut h);
    let view = crate::canvas::active_view(h.state()).expect("the canvas shows");
    let doc_at = view.to_doc(dock);
    assert!((0.0..3000.0).contains(&doc_at.x) && (0.0..1500.0).contains(&doc_at.y), "the frame lies beneath the dock point: {doc_at:?}");
    let order = |h: &Harness<'_, Box<PhotocraftApp>>| h.state().session.active().unwrap().doc.layers.iter().map(|l| l.id).collect::<Vec<_>>();
    let content = |h: &Harness<'_, Box<PhotocraftApp>>| {
        let st = h.state().session.active().unwrap();
        st.doc.layer(LayerId(frame)).and_then(|l| l.children().map(|c| c.iter().map(|c| c.id).collect::<Vec<_>>())).unwrap_or_default()
    };
    let (before, held) = (order(&h), content(&h));
    assert_eq!(held, [LayerId(old)], "the frame holds Old");
    // The row goes to the top of the "Other" row, which is above it: a reorder among the root layers, released on a row
    // of the dock.
    let row = crate::layers_panel_nodes::row(&h, "Dragged");
    let top = crate::layers_panel_nodes::row(&h, "Other");
    let release = egui::pos2(top.center().x, top.top() + 2.0);
    assert!(h.state().dock_model.covers(release), "the Layers panel lies over the canvas, where the frame is");
    drag_along(&mut h, &[row.center(), release], Modifiers::NONE);
    assert_eq!(content(&h), held, "the frame keeps its content");
    assert_ne!(order(&h), before, "the stacking order changed");
}

#[test]
fn shift_centres_the_copy_when_the_documents_differ_in_size() {
    let (mut h, _) = harness();
    let row = crate::layers_panel_nodes::row(&h, "paint").center();
    let over_tab = tab(&h, "dest-doc");
    let drop = h.state().last_canvas_rect.center() + vec2(80.0, 60.0);
    drag_along(&mut h, &[row, over_tab, drop], Modifiers::SHIFT);
    assert_eq!(copy(&h).1, Rect::from_min_max(egui::pos2(25.0, 20.0), egui::pos2(35.0, 30.0)));
}

#[test]
fn a_move_tool_drag_onto_a_tab_copies_the_layer_under_the_pointer_and_leaves_the_source() {
    let (mut h, paint) = harness();
    h.state_mut().ui.tool = Tool::Move;
    h.run_steps(2);
    let before = source_square(&h, paint);
    let steps = h.state().session.documents()[0].history.entries().len();
    let grab = to_screen(&active_view(h.state()), 9.0, 11.0);
    let grab_doc = to_doc(&active_view(h.state()), grab);
    let over_tab = tab(&h, "dest-doc");
    let drop = h.state().last_canvas_rect.center();
    drag_along(&mut h, &[grab, over_tab, drop], Modifiers::NONE);
    let at = to_doc(&active_view(h.state()), drop);
    let (name, r) = copy(&h);
    assert_eq!(name, "paint");
    // The grabbed pixel lands under the pointer.
    let want = egui::pos2((9.0 + at[0] - grab_doc[0]) as f32, (11.0 + at[1] - grab_doc[1]) as f32);
    assert!((r.center() - want).length() <= 1.5, "{r:?} around {want:?}");
    assert_eq!(source_square(&h, paint), before, "the source layer did not move");
    assert_eq!(h.state().session.documents()[0].history.entries().len(), steps, "no Move step in the source");
}

#[test]
fn dropping_back_on_the_source_copies_nothing() {
    let (mut h, _) = harness();
    let row = crate::layers_panel_nodes::row(&h, "paint").center();
    let (dest_tab, source_tab) = (tab(&h, "dest-doc"), tab(&h, "source-doc"));
    let drop = h.state().last_canvas_rect.center();
    drag_along(&mut h, &[row, dest_tab, source_tab, drop], Modifiers::NONE);
    let docs = h.state().session.documents();
    assert_eq!((docs[0].doc.layers.len(), docs[1].doc.layers.len()), (2, 1));
    assert_eq!(h.state().session.active_index(), Some(0));
}

#[test]
fn a_transfer_over_one_of_two_tabs_of_a_document_shows_that_tabs_view() {
    // dest-doc has two tabs (Window › Arrange › New Window), its second view in front. Layers dragged over the first
    // tab show the first view, not the document's front view.
    let (mut h, paint) = harness();
    let dest = h.state().session.documents()[1].doc.id;
    let source = h.state().session.documents()[0].doc.id;
    let ctx = h.ctx.clone();
    h.state_mut().session.set_active(1);
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.newWindowForDocument", json!({})).unwrap();
    h.run_steps(2);
    let first = crate::state::ViewKey::first(dest);
    assert_ne!(crate::canvas::document_windows::active_key(h.state()), Some(first), "the new view is in front");
    crate::canvas::document_windows::activate_view(h.state_mut(), crate::state::ViewKey::first(source));
    h.run_steps(2);
    // A transfer under way, as a Layers panel or Move-tool drag of "paint" arms it, with the pointer over the first tab.
    assert!(super::begin(h.state(), &ctx, vec![paint], [8.0, 10.0], None, false, false));
    super::over_tab(h.state_mut(), &ctx, first);
    assert_eq!(crate::canvas::document_windows::active_key(h.state()), Some(first), "the hovered tab's view is shown");
}

#[test]
fn a_tiled_drop_target_is_the_view_under_the_pointer() {
    // source-doc, dest-doc's first view and its second view (in front) side by side. The drop target over the first
    // view's pane is that view, not the document's front view: the release activates it (#21700 review).
    let (mut h, _) = harness();
    let ctx = h.ctx.clone();
    let dest = h.state().session.documents()[1].doc.id;
    let source = h.state().session.documents()[0].doc.id;
    h.state_mut().session.set_active(1);
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.newWindowForDocument", json!({})).unwrap();
    h.run_steps(2);
    let first = crate::state::ViewKey::first(dest);
    assert_ne!(crate::canvas::document_windows::active_key(h.state()), Some(first), "the new view is in front");
    crate::canvas::document_windows::activate_view(h.state_mut(), crate::state::ViewKey::first(source));
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.threeUpVertical", json!({})).unwrap();
    h.run_steps(3);
    let cells = crate::canvas::document_area::arranged_view_cells(h.state(), h.state().last_canvas_rect).expect("the views are tiled");
    assert_eq!(cells.len(), 3, "{cells:?}");
    for (host, d, rect) in cells {
        let (view, index, _) = super::target_at(h.state(), rect.center()).expect("a pane is a drop target");
        assert_eq!((index, view.view), (d, host.view), "the pane's own view");
    }
}

/// Float All in Windows with document 1 in front (the active document's window comes last), then document 0 active.
fn float_all_with_dest_in_front(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    let ctx = h.ctx.clone();
    h.state_mut().session.set_active(1);
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.floatAllInWindows", json!({})).unwrap();
    h.state_mut().session.set_active(0);
}

#[test]
fn a_layers_panel_drag_with_floating_windows() {
    let (mut h, _) = harness();
    float_all_with_dest_in_front(&mut h);
    h.run_steps(4);
    assert_eq!(h.state().ui.document_windows.floating.len(), 2, "2 floating windows before drag");
    let row = crate::layers_panel_nodes::row(&h, "paint").center();
    // Start drag from the Layers panel
    h.event(egui::Event::PointerMoved(row));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: row, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(egui::Event::PointerMoved(row + vec2(-50.0, 0.0)));
    h.run_steps(2);
    assert_eq!(h.state().ui.document_windows.floating.len(), 2);
    let dest_rect =
        h.state().ui.document_windows.floating.iter().find(|(g, _)| g.documents.iter().any(|k| k.doc == h.state().session.documents()[1].doc.id)).unwrap().1;
    let target_center = dest_rect.center();
    h.event(egui::Event::PointerMoved(target_center));
    h.run_steps(2);
    h.event(egui::Event::PointerButton { pos: target_center, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(4);
    assert_eq!(h.state().session.documents()[1].doc.layers.len(), 2, "dest document should receive the dragged layer");
    assert_eq!(h.state().session.documents()[1].doc.layers[1].name, "paint");
    assert_eq!(h.state().session.active_index(), Some(1), "dest document becomes active after drop");
    assert_eq!(h.state().session.documents()[0].doc.layers.len(), 2, "source retains its layers");
    assert_eq!(h.state().ui.document_windows.floating.len(), 2, "floating windows remain open");
}

#[test]
fn a_move_drag_between_floating_windows() {
    let (mut h, paint) = harness();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.floatAllInWindows", json!({})).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().ui.document_windows.floating.len(), 2);
    // Position windows side-by-side so they don't occlude each other
    h.state_mut().ui.document_windows.floating[0].1 = Rect::from_min_size(egui::pos2(50.0, 80.0), vec2(500.0, 400.0));
    h.state_mut().ui.document_windows.floating[1].1 = Rect::from_min_size(egui::pos2(600.0, 80.0), vec2(500.0, 400.0));
    // Set distinct views for source and destination floating windows
    h.state_mut().ui.views[0].zoom = 1.5;
    h.state_mut().ui.views[1].zoom = 2.0;
    h.state_mut().ui.views[1].center = [35.0, 20.0];
    h.state_mut().session.set_active(0);
    h.state_mut().ui.tool = Tool::Move;
    h.run_steps(4);
    let before = source_square(&h, paint);
    let host0 = CanvasHost::primary(h.state(), 0);
    let view0 = ToolHost::shown_space(&h.ctx, host0.canvas_id()).unwrap().view;
    let grab_doc = [9.0, 11.0];
    let grab = to_screen(&view0, grab_doc[0], grab_doc[1]);

    let host1 = CanvasHost::primary(h.state(), 1);
    let view1 = ToolHost::shown_space(&h.ctx, host1.canvas_id()).unwrap().view;
    assert_ne!(view0.zoom, view1.zoom, "source and destination views must have distinct zoom transforms");
    // Known off-center drop point in destination document coordinates (dest-doc size is 60×50, center is (30, 25))
    let drop_doc = [25.0, 35.0];
    let drop = to_screen(&view1, drop_doc[0], drop_doc[1]);

    drag_along(&mut h, &[grab, drop], Modifiers::NONE);
    assert_eq!(h.state().session.documents()[1].doc.layers.len(), 2, "dest document should receive the dragged layer from move tool");
    assert_eq!(h.state().session.documents()[1].doc.layers[1].name, "paint");

    let (name, copied) = copy(&h);
    assert_eq!(name, "paint");
    let offset_x = (drop_doc[0] - grab_doc[0]).round() as i32;
    let offset_y = (drop_doc[1] - grab_doc[1]).round() as i32;
    let expected_bounds = before.translate(offset_x, offset_y);
    let expected_rect =
        Rect::from_min_max(egui::pos2(expected_bounds.x0 as f32, expected_bounds.y0 as f32), egui::pos2(expected_bounds.x1 as f32, expected_bounds.y1 as f32));
    assert_eq!(copied, expected_rect, "copied layer bounds should match source bounds translated by drop-minus-grab offset");

    assert_eq!(h.state().session.active_index(), Some(1), "dest document becomes active after drop");
    assert_eq!(source_square(&h, paint), before, "the move transfer preserves the source layer");
    assert_eq!(h.state().ui.document_windows.floating.len(), 2);
}

#[test]
fn a_move_drag_from_docked_to_floating_window() {
    let (mut h, paint) = harness();
    let ctx = h.ctx.clone();
    let dest_id = h.state().session.documents()[1].doc.id;
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.floatInWindow", json!({"document": dest_id.0})).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().ui.document_windows.floating.len(), 1);

    // Position the floating window
    let dest_rect = Rect::from_min_size(egui::pos2(600.0, 80.0), vec2(500.0, 400.0));
    h.state_mut().ui.document_windows.floating[0].1 = dest_rect;
    h.state_mut().ui.views[1].zoom = 2.0;
    h.state_mut().ui.views[1].center = [35.0, 20.0];
    h.state_mut().session.set_active(0);
    h.state_mut().ui.tool = Tool::Move;
    h.run_steps(4);

    let before = source_square(&h, paint);
    let host0 = CanvasHost::primary(h.state(), 0);
    let view0 = ToolHost::shown_space(&h.ctx, host0.canvas_id()).unwrap().view;
    let grab_doc = [9.0, 11.0];
    let grab = to_screen(&view0, grab_doc[0], grab_doc[1]);

    let host1 = CanvasHost::primary(h.state(), 1);
    let view1 = ToolHost::shown_space(&h.ctx, host1.canvas_id()).unwrap().view;
    let drop_doc = [25.0, 35.0];
    let drop = to_screen(&view1, drop_doc[0], drop_doc[1]);

    drag_along(&mut h, &[grab, drop], Modifiers::NONE);
    assert_eq!(h.state().session.documents()[1].doc.layers.len(), 2, "dest document should receive the dragged layer from move tool");
    assert_eq!(h.state().session.documents()[1].doc.layers[1].name, "paint");

    let (name, copied) = copy(&h);
    assert_eq!(name, "paint");
    let offset_x = (drop_doc[0] - grab_doc[0]).round() as i32;
    let offset_y = (drop_doc[1] - grab_doc[1]).round() as i32;
    let expected_bounds = before.translate(offset_x, offset_y);
    let expected_rect =
        Rect::from_min_max(egui::pos2(expected_bounds.x0 as f32, expected_bounds.y0 as f32), egui::pos2(expected_bounds.x1 as f32, expected_bounds.y1 as f32));
    assert_eq!(copied, expected_rect, "copied layer bounds should match source bounds translated by drop-minus-grab offset");

    assert_eq!(h.state().session.active_index(), Some(1), "dest document becomes active after drop");
    assert_eq!(source_square(&h, paint), before, "the move transfer preserves the source layer");
    assert_eq!(h.state().ui.document_windows.floating.len(), 1);
}

#[test]
fn a_move_drag_from_docked_to_floating_viewport_transfers_layer() {
    let (mut h, paint) = harness();
    let ctx = h.ctx.clone();
    let dest_id = h.state().session.documents()[1].doc.id;
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.floatInWindow", json!({"document": dest_id.0})).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().ui.document_windows.floating.len(), 1);

    let group_id = h.state().ui.document_windows.floating[0].0.id;
    let dest_rect = Rect::from_min_size(egui::pos2(600.0, 80.0), vec2(500.0, 400.0));
    h.state_mut().ui.document_windows.floating[0].1 = dest_rect;
    h.state_mut().ui.views[1].zoom = 2.0;
    h.state_mut().ui.views[1].center = [35.0, 20.0];
    h.state_mut().session.set_active(0);
    h.state_mut().ui.tool = Tool::Move;
    h.run_steps(4);

    let vp = egui::ViewportId::from_hash_of(("test-floating-vp", group_id));
    let vp_key = egui::Id::unique(("floating document viewport", group_id));
    h.ctx.data_mut(|d| d.insert_temp(vp_key, vp));

    let mut viewports = egui::ViewportIdMap::default();
    viewports.insert(
        egui::ViewportId::ROOT,
        egui::ViewportInfo { inner_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1440.0, 900.0))), ..Default::default() },
    );
    viewports
        .insert(vp, egui::ViewportInfo { inner_rect: Some(dest_rect), outer_rect: Some(dest_rect), native_pixels_per_point: Some(1.0), ..Default::default() });

    let before = source_square(&h, paint);
    let host0 = CanvasHost::primary(h.state(), 0);
    let view0 = ToolHost::shown_space(&h.ctx, host0.canvas_id()).unwrap().view;
    let grab_doc = [9.0, 11.0];
    let grab = to_screen(&view0, grab_doc[0], grab_doc[1]);

    let host1 = CanvasHost::primary(h.state(), 1);
    let view1 = ToolHost::shown_space(&h.ctx, host1.canvas_id()).unwrap().view;
    let drop_doc = [25.0, 35.0];
    let drop = to_screen(&view1, drop_doc[0], drop_doc[1]);

    // Press and initiate drag in ROOT
    h.event(egui::Event::PointerMoved(grab));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: grab, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(2);

    // Release occurs in the floating viewport `vp` (e.g. Linux multi-window), not ROOT
    let drop_local = drop - dest_rect.min.to_vec2();
    let root_input = egui::RawInput { viewport_id: egui::ViewportId::ROOT, viewports: viewports.clone(), ..Default::default() };
    let _ = h.ctx.run_ui(root_input, |_| {});

    let vp_input = egui::RawInput {
        viewport_id: vp,
        viewports: viewports.clone(),
        events: vec![
            egui::Event::PointerMoved(drop_local),
            egui::Event::PointerButton { pos: drop_local, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE },
        ],
        ..Default::default()
    };
    let _ = h.ctx.run_ui(vp_input, |_| {});

    h.ctx.data_mut(|d| d.insert_temp(vp_key, vp));
    h.run_steps(4);

    assert_eq!(h.state().session.documents()[1].doc.layers.len(), 2, "dest document should receive the dragged layer from move tool via floating viewport");
    assert_eq!(h.state().session.documents()[1].doc.layers[1].name, "paint");

    let (name, copied) = copy(&h);
    assert_eq!(name, "paint");
    let offset_x = (drop_doc[0] - grab_doc[0]).round() as i32;
    let offset_y = (drop_doc[1] - grab_doc[1]).round() as i32;
    let expected_bounds = before.translate(offset_x, offset_y);
    let expected_rect =
        Rect::from_min_max(egui::pos2(expected_bounds.x0 as f32, expected_bounds.y0 as f32), egui::pos2(expected_bounds.x1 as f32, expected_bounds.y1 as f32));
    assert_eq!(copied, expected_rect, "copied layer bounds should match source bounds translated by drop-minus-grab offset");

    assert_eq!(h.state().session.active_index(), Some(1), "dest document becomes active after drop");
    assert_eq!(source_square(&h, paint), before, "the move transfer preserves the source layer");
    assert_eq!(h.state().jobs.focus, None, "jobs.focus should be cleared after transfer");
    assert_eq!(h.state().ui.document_windows.floating.len(), 1);
}

#[test]
fn drop_target_at_uses_maximized_bounds_for_maximized_floating_window() {
    let (mut h, _) = harness();
    float_all_with_dest_in_front(&mut h);
    h.run_steps(4);
    assert_eq!(h.state().ui.document_windows.floating.len(), 2);

    let group_id = h.state().ui.document_windows.floating[1].0.id;
    let normal_rect = Rect::from_min_size(egui::pos2(50.0, 50.0), vec2(200.0, 200.0));
    h.state_mut().ui.document_windows.floating[1].1 = normal_rect;

    let vp = egui::ViewportId::from_hash_of(("test-maximized-vp", group_id));
    let vp_key = egui::Id::unique(("floating document viewport", group_id));
    h.ctx.data_mut(|d| d.insert_temp(vp_key, vp));

    let max_rect = Rect::from_min_size(egui::pos2(0.0, 0.0), vec2(1200.0, 900.0));
    let mut viewports = egui::ViewportIdMap::default();
    viewports.insert(
        egui::ViewportId::ROOT,
        egui::ViewportInfo { inner_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 900.0))), ..Default::default() },
    );
    viewports.insert(
        vp,
        egui::ViewportInfo {
            inner_rect: Some(max_rect),
            outer_rect: Some(max_rect),
            maximized: Some(true),
            native_pixels_per_point: Some(1.0),
            ..Default::default()
        },
    );

    let root_input = egui::RawInput { viewport_id: egui::ViewportId::ROOT, viewports: viewports.clone(), ..Default::default() };
    let _ = h.ctx.run_ui(root_input, |_| {});
    let input = egui::RawInput { viewport_id: vp, viewports, ..Default::default() };
    let _ = h.ctx.run_ui(input, |_| {});

    let vp_key = egui::Id::unique(("floating document viewport", group_id));
    h.ctx.data_mut(|d| d.insert_temp(vp_key, vp));

    let p = egui::pos2(400.0, 20.0);
    assert!(!normal_rect.contains(p), "point is outside the normal placement rectangle");
    assert!(max_rect.contains(p), "point is inside the maximized window rectangle");

    let target = super::target_at(h.state(), p);
    assert_eq!(target.map(|(_, d, at)| (d, at)), Some((1, None)), "drop hits the maximized floating window despite stale normal placement rect");
}

#[test]
fn drop_target_at_skips_minimized_floating_windows() {
    let (mut h, _) = harness();
    float_all_with_dest_in_front(&mut h);
    h.run_steps(4);
    assert_eq!(h.state().ui.document_windows.floating.len(), 2);

    let group_id = h.state().ui.document_windows.floating[1].0.id;
    let normal_rect = Rect::from_min_size(egui::pos2(50.0, 50.0), vec2(200.0, 200.0));
    h.state_mut().ui.document_windows.floating[1].1 = normal_rect;

    let vp = egui::ViewportId::from_hash_of(("test-minimized-vp", group_id));
    let vp_key = egui::Id::unique(("floating document viewport", group_id));
    h.ctx.data_mut(|d| d.insert_temp(vp_key, vp));

    let mut viewports = egui::ViewportIdMap::default();
    viewports.insert(
        egui::ViewportId::ROOT,
        egui::ViewportInfo { inner_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 900.0))), ..Default::default() },
    );
    viewports.insert(
        vp,
        egui::ViewportInfo {
            inner_rect: Some(normal_rect),
            outer_rect: Some(normal_rect),
            minimized: Some(true),
            native_pixels_per_point: Some(1.0),
            ..Default::default()
        },
    );

    let root_input = egui::RawInput { viewport_id: egui::ViewportId::ROOT, viewports: viewports.clone(), ..Default::default() };
    let _ = h.ctx.run_ui(root_input, |_| {});
    let input = egui::RawInput { viewport_id: vp, viewports, ..Default::default() };
    let _ = h.ctx.run_ui(input, |_| {});

    let vp_key = egui::Id::unique(("floating document viewport", group_id));
    h.ctx.data_mut(|d| d.insert_temp(vp_key, vp));

    let p = normal_rect.center();
    let target = super::target_at(h.state(), p);
    assert_ne!(target.map(|(_, d, _)| d), Some(1), "drop should not target a minimized floating window");
}

#[test]
fn drop_target_at_translates_root_pointer_to_desktop_coordinates() {
    let (mut h, _) = harness();
    float_all_with_dest_in_front(&mut h);
    h.run_steps(4);
    assert_eq!(h.state().ui.document_windows.floating.len(), 2);

    let group_id = h.state().ui.document_windows.floating[1].0.id;
    let desktop_bounds = Rect::from_min_size(egui::pos2(500.0, 50.0), vec2(200.0, 200.0));
    h.state_mut().ui.document_windows.floating[1].1 = desktop_bounds;

    let vp = egui::ViewportId::from_hash_of(("test-desktop-vp", group_id));
    let vp_key = egui::Id::unique(("floating document viewport", group_id));
    h.ctx.data_mut(|d| d.insert_temp(vp_key, vp));

    let root_origin = egui::pos2(100.0, 50.0);
    let mut viewports = egui::ViewportIdMap::default();
    viewports
        .insert(egui::ViewportId::ROOT, egui::ViewportInfo { inner_rect: Some(Rect::from_min_size(root_origin, vec2(1200.0, 900.0))), ..Default::default() });
    viewports.insert(
        vp,
        egui::ViewportInfo { inner_rect: Some(desktop_bounds), outer_rect: Some(desktop_bounds), native_pixels_per_point: Some(1.0), ..Default::default() },
    );

    let root_input = egui::RawInput { viewport_id: egui::ViewportId::ROOT, viewports: viewports.clone(), ..Default::default() };
    let _ = h.ctx.run_ui(root_input, |_| {});
    let input = egui::RawInput { viewport_id: vp, viewports, ..Default::default() };
    let _ = h.ctx.run_ui(input, |_| {});

    let vp_key = egui::Id::unique(("floating document viewport", group_id));
    h.ctx.data_mut(|d| d.insert_temp(vp_key, vp));

    let p = egui::pos2(450.0, 10.0);
    assert!(!desktop_bounds.contains(p), "root-local p is outside desktop bounds");
    assert!(desktop_bounds.contains(p + root_origin.to_vec2()), "translated desktop point is inside bounds");

    let target = super::target_at(h.state(), p);
    assert_eq!(target.map(|(_, d, at)| (d, at)), Some((1, None)), "drop hits the floating window using translated desktop coordinates");
}

#[test]
fn drop_clears_jobs_focus_when_destination_already_active() {
    let (mut h, paint) = harness();
    let ctx = h.ctx.clone();

    // 1. Cross-document drop with dest already active:
    h.state_mut().session.set_active(1);
    let job = photocraft_engine::jobs::JobId(42);
    h.state_mut().jobs.focus = Some(job);
    assert_eq!(h.state().jobs.focus, Some(job));

    let t = super::Transfer {
        source: h.state().session.documents()[0].doc.id,
        layers: vec![paint.0],
        grab: None,
        label: "paint".to_string(),
        selection_only: false,
        prepared_target: None,
        locked: None,
        background: false,
    };
    ctx.data_mut(|d| d.insert_temp(super::key(), t));

    super::drop(h.state_mut(), &ctx, 1, super::DropTarget::Tab, false);
    assert_eq!(h.state().jobs.focus, None, "jobs.focus should be cleared after cross-doc drop even when dest is already active");

    // 2. Same-document drop with dest already active:
    h.state_mut().session.set_active(0);
    h.state_mut().jobs.focus = Some(job);
    assert_eq!(h.state().jobs.focus, Some(job));

    let t_same = super::Transfer {
        source: h.state().session.documents()[0].doc.id,
        layers: vec![paint.0],
        grab: None,
        label: "paint".to_string(),
        selection_only: false,
        prepared_target: None,
        locked: None,
        background: false,
    };
    ctx.data_mut(|d| d.insert_temp(super::key(), t_same));

    super::drop(h.state_mut(), &ctx, 0, super::DropTarget::Canvas([10.0, 10.0]), false);
    assert_eq!(h.state().jobs.focus, None, "jobs.focus should be cleared after same-doc drop when dest is already active");
}

#[test]
fn drop_target_at_ignores_floating_canvas_when_outside_window_bounds() {
    let (mut h, _) = harness();
    float_all_with_dest_in_front(&mut h);
    h.run_steps(4);
    assert_eq!(h.state().ui.document_windows.floating.len(), 2);

    let group_id = h.state().ui.document_windows.floating[1].0.id;
    // Window 1 is placed far away on the desktop
    let desktop_bounds = Rect::from_min_size(egui::pos2(1500.0, 500.0), vec2(400.0, 300.0));
    h.state_mut().ui.document_windows.floating[1].1 = desktop_bounds;

    let vp = egui::ViewportId::from_hash_of(("test-faraway-vp", group_id));
    let vp_key = egui::Id::unique(("floating document viewport", group_id));
    h.ctx.data_mut(|d| d.insert_temp(vp_key, vp));

    let mut viewports = egui::ViewportIdMap::default();
    viewports.insert(
        egui::ViewportId::ROOT,
        egui::ViewportInfo { inner_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 900.0))), ..Default::default() },
    );
    viewports.insert(
        vp,
        egui::ViewportInfo { inner_rect: Some(desktop_bounds), outer_rect: Some(desktop_bounds), native_pixels_per_point: Some(1.0), ..Default::default() },
    );

    let root_input = egui::RawInput { viewport_id: egui::ViewportId::ROOT, viewports: viewports.clone(), ..Default::default() };
    let _ = h.ctx.run_ui(root_input, |_| {});
    let input = egui::RawInput { viewport_id: vp, viewports, ..Default::default() };
    let _ = h.ctx.run_ui(input, |_| {});

    let vp_key = egui::Id::unique(("floating document viewport", group_id));
    h.ctx.data_mut(|d| d.insert_temp(vp_key, vp));

    // A pointer at (100, 100) on the root window might fall inside window 1's local canvas rect,
    // but desktop_p (100, 100) is outside window 1's desktop bounds (1500, 500).
    let p = egui::pos2(100.0, 100.0);
    let target = super::target_at(h.state(), p);
    assert_ne!(target.map(|(_, d, _)| d), Some(1), "drop at (100, 100) must not hit floating window located at (1500, 500)");
}

#[test]
fn drop_target_at_uses_root_pointer_for_embedded_floating_windows() {
    let (mut h, _) = harness();
    float_all_with_dest_in_front(&mut h);
    h.run_steps(4);
    assert_eq!(h.state().ui.document_windows.floating.len(), 2);

    let embedded_rect = Rect::from_min_size(egui::pos2(200.0, 100.0), vec2(300.0, 200.0));
    h.state_mut().ui.document_windows.floating[1].1 = embedded_rect;

    // Simulate root window having an offset on desktop
    let root_origin = egui::pos2(500.0, 400.0);
    let mut viewports = egui::ViewportIdMap::default();
    viewports
        .insert(egui::ViewportId::ROOT, egui::ViewportInfo { inner_rect: Some(Rect::from_min_size(root_origin, vec2(1200.0, 900.0))), ..Default::default() });
    let root_input = egui::RawInput { viewport_id: egui::ViewportId::ROOT, viewports, ..Default::default() };
    let _ = h.ctx.run_ui(root_input, |_| {});

    // Embedded window has no viewport facts (it's embedded).
    let p = egui::pos2(250.0, 150.0);
    assert!(embedded_rect.contains(p), "root-local p is inside embedded_rect");
    assert!(!embedded_rect.contains(p + root_origin.to_vec2()), "desktop_p is outside embedded_rect");

    let target = super::target_at(h.state(), p);
    assert_eq!(target.map(|(_, d, _)| d), Some(1), "drop hits embedded floating window using root-local coordinates");
}

fn same_size_harness() -> (Harness<'static, Box<PhotocraftApp>>, LayerId) {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 40, "height": 30, "name": "source-doc"})).unwrap();
    let paint = LayerId(s.execute("layer.new.layer", json!({"name": "paint"})).unwrap()["layer"].as_u64().unwrap());
    s.execute("select.rect", json!({"x": 4, "y": 6, "width": 10, "height": 10})).unwrap();
    s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("file.new", json!({"width": 40, "height": 30, "name": "dest-doc"})).unwrap();
    s.set_active(0);
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default())
    });
    h.run_steps(8);
    (h, paint)
}

#[test]
fn frame_drop_always_centres_layer_even_on_same_size_documents() {
    let (mut h, paint) = same_size_harness();
    let ctx = h.ctx.clone();
    let t = super::Transfer {
        source: h.state().session.documents()[0].doc.id,
        layers: vec![paint.0],
        grab: None,
        label: "paint".to_string(),
        selection_only: false,
        prepared_target: None,
        locked: None,
        background: false,
    };
    ctx.data_mut(|d| d.insert_temp(super::key(), t));

    super::drop(h.state_mut(), &ctx, 1, super::DropTarget::Frame, false);

    let (name, r) = copy(&h);
    assert_eq!(name, "paint");
    // Dest doc is 40×30, layer is 10×10. Centering puts it at min=(15, 10), max=(25, 20).
    assert_eq!(r, Rect::from_min_max(egui::pos2(15.0, 10.0), egui::pos2(25.0, 20.0)));
}

#[test]
fn tab_drop_preserves_position_on_same_size_documents() {
    let (mut h, paint) = same_size_harness();
    let ctx = h.ctx.clone();
    let t = super::Transfer {
        source: h.state().session.documents()[0].doc.id,
        layers: vec![paint.0],
        grab: None,
        label: "paint".to_string(),
        selection_only: false,
        prepared_target: None,
        locked: None,
        background: false,
    };
    ctx.data_mut(|d| d.insert_temp(super::key(), t));

    super::drop(h.state_mut(), &ctx, 1, super::DropTarget::Tab, false);

    let (name, r) = copy(&h);
    assert_eq!(name, "paint");
    // Source was at (4, 6) to (14, 16); same-size tab drop keeps position.
    assert_eq!(r, Rect::from_min_max(egui::pos2(4.0, 6.0), egui::pos2(14.0, 16.0)));
}

#[test]
fn shift_canvas_drop_preserves_position_on_same_size_documents() {
    let (mut h, paint) = same_size_harness();
    h.event(egui::Event::ModifiersChanged(Modifiers::SHIFT));
    h.run_steps(1);
    let ctx = h.ctx.clone();
    let t = super::Transfer {
        source: h.state().session.documents()[0].doc.id,
        layers: vec![paint.0],
        grab: None,
        label: "paint".to_string(),
        selection_only: false,
        prepared_target: None,
        locked: None,
        background: false,
    };
    ctx.data_mut(|d| d.insert_temp(super::key(), t));

    super::drop(h.state_mut(), &ctx, 1, super::DropTarget::Canvas([30.0, 20.0]), true);

    let (name, r) = copy(&h);
    assert_eq!(name, "paint");
    // Shift-drop on same size keeps original position.
    assert_eq!(r, Rect::from_min_max(egui::pos2(4.0, 6.0), egui::pos2(14.0, 16.0)));
}

#[test]
fn floating_window_frame_drop_centres_on_same_size_document() {
    let (mut h, _) = same_size_harness();
    float_all_with_dest_in_front(&mut h);
    h.run_steps(4);
    assert_eq!(h.state().ui.document_windows.floating.len(), 2);

    let dest_rect = Rect::from_min_size(egui::pos2(500.0, 80.0), vec2(400.0, 300.0));
    h.state_mut().ui.document_windows.floating[1].1 = dest_rect;
    h.run_steps(2);

    // Verify target_at returns (1, None) for frame point outside canvas
    let frame_point = dest_rect.min + vec2(50.0, 5.0);
    let target = super::target_at(h.state(), frame_point);
    assert_eq!(target.map(|(_, d, at)| (d, at)), Some((1, None)), "frame point hits floating window frame chrome without canvas point");

    let row = crate::layers_panel_nodes::row(&h, "paint").center();
    drag_along(&mut h, &[row, frame_point], Modifiers::NONE);

    let (name, r) = copy(&h);
    assert_eq!(name, "paint");
    assert_eq!(r, Rect::from_min_max(egui::pos2(15.0, 10.0), egui::pos2(25.0, 20.0)));
}

#[test]
fn stale_release_in_inactive_floating_viewport_does_not_fire_on_new_root_drag() {
    let (mut h, paint) = harness();
    let ctx = h.ctx.clone();
    let dest_id = h.state().session.documents()[1].doc.id;
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.floatInWindow", json!({"document": dest_id.0})).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().ui.document_windows.floating.len(), 1);

    let group_id = h.state().ui.document_windows.floating[0].0.id;
    let dest_rect = Rect::from_min_size(egui::pos2(600.0, 80.0), vec2(500.0, 400.0));
    h.state_mut().ui.document_windows.floating[0].1 = dest_rect;
    h.state_mut().session.set_active(0);
    h.state_mut().ui.tool = Tool::Move;
    h.run_steps(4);

    // Register an external floating viewport and record an earlier pointer release in it.
    let vp = egui::ViewportId::from_hash_of(("test-stale-release-vp", group_id));
    let vp_key = egui::Id::unique(("floating document viewport", group_id));
    h.ctx.data_mut(|d| d.insert_temp(vp_key, vp));

    let mut viewports = egui::ViewportIdMap::default();
    viewports.insert(
        egui::ViewportId::ROOT,
        egui::ViewportInfo { inner_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1440.0, 900.0))), ..Default::default() },
    );
    viewports
        .insert(vp, egui::ViewportInfo { inner_rect: Some(dest_rect), outer_rect: Some(dest_rect), native_pixels_per_point: Some(1.0), ..Default::default() });

    let inside_local = egui::pos2(100.0, 100.0);
    let _ = h.ctx.run_ui(
        egui::RawInput {
            viewport_id: vp,
            viewports: viewports.clone(),
            events: vec![
                egui::Event::PointerMoved(inside_local),
                egui::Event::PointerButton { pos: inside_local, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE },
            ],
            ..Default::default()
        },
        |_| {},
    );
    assert!(h.ctx.input_for(vp, |i| i.pointer.any_released()), "precondition: vp holds a release");

    // An idle `prepare` / `finish` pass must retire the stale release in `vp` while `vp` still holds it.
    super::prepare(h.state_mut(), &ctx);
    assert!(ctx.input_for(vp, |i| i.pointer.primary_released()), "vp still retains raw primary_released()");
    assert!(!super::pointer_status(h.state(), &ctx).released, "retired release in vp must not report as a new release");

    // Even if a transfer arms on ROOT in the same pass before `vp` advances, `finish` must not drop into `vp`.
    let source_doc = h.state().session.documents()[0].doc.id;
    ctx.data_mut(|d| {
        d.insert_temp(
            super::key(),
            super::Transfer {
                source: source_doc,
                layers: vec![paint.0],
                grab: None,
                label: "paint".to_string(),
                selection_only: false,
                prepared_target: None,
                locked: None,
                background: false,
            },
        );
    });
    super::finish(h.state_mut(), &ctx);
    assert_eq!(h.state().session.documents()[1].doc.layers.len(), 1, "stale release in vp must not drop a newly armed transfer");
    super::clear(&ctx);

    // Start a new Move drag in ROOT without advancing vp's input.
    let before = source_square(&h, paint);
    let host0 = CanvasHost::primary(h.state(), 0);
    let view0 = ToolHost::shown_space(&h.ctx, host0.canvas_id()).unwrap().view;
    let grab = to_screen(&view0, 9.0, 11.0);
    let drag = to_screen(&view0, 15.0, 17.0);

    h.event(egui::Event::PointerMoved(grab));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: grab, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(egui::Event::PointerMoved(drag));
    h.run_steps(2);

    assert!(super::transfer(h.state(), &h.ctx).is_none(), "stale release in vp must not arm a transfer");
    assert_eq!(h.state().session.documents()[1].doc.layers.len(), 1, "stale release in vp must not copy into floating document");
    assert_eq!(h.state().session.active_index(), Some(0), "source document remains active during ROOT drag");

    // Releasing in ROOT completes the in-document Move instead of transferring.
    h.event(egui::Event::PointerButton { pos: drag, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert_ne!(source_square(&h, paint), before, "in-document Move drag still completes in source document");
    assert_eq!(h.state().session.documents()[1].doc.layers.len(), 1);
}

#[test]
fn drop_target_at_prefers_most_recently_focused_floating_window_without_reordering() {
    let (mut h, _) = harness();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.floatAllInWindows", json!({})).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().ui.document_windows.floating.len(), 2);

    let overlap = Rect::from_min_size(egui::pos2(200.0, 120.0), vec2(400.0, 300.0));
    h.state_mut().ui.document_windows.floating[0].1 = overlap;
    h.state_mut().ui.document_windows.floating[1].1 = overlap;
    let id0 = h.state().ui.document_windows.floating[0].0.id;
    let id1 = h.state().ui.document_windows.floating[1].0.id;
    let doc0 = crate::canvas::tabs::document_index(h.state(), h.state().ui.document_windows.floating[0].0.documents[0].doc).unwrap();
    let doc1 = crate::canvas::tabs::document_index(h.state(), h.state().ui.document_windows.floating[1].0.documents[0].doc).unwrap();

    // Without prior focus, reverse creation order selects the second floating window.
    assert_eq!(super::target_at(h.state(), overlap.center()).map(|(_, d, _)| d), Some(doc1));

    // Raising the first floating window in focus stacking selects it on overlap while keeping `floating` order intact.
    crate::canvas::document_windows::raise_in_stacking(&ctx, Some(id1));
    crate::canvas::document_windows::raise_in_stacking(&ctx, Some(id0));
    assert_eq!(super::target_at(h.state(), overlap.center()).map(|(_, d, _)| d), Some(doc0));
    let order: Vec<u64> = h.state().ui.document_windows.floating.iter().map(|(g, _)| g.id).collect();
    assert_eq!(order, vec![id0, id1], "floating window order must remain stable across focus changes");
}

#[test]
fn drop_target_at_prefers_main_canvas_over_native_floating_window_behind_root() {
    let (mut h, _) = harness();
    let ctx = h.ctx.clone();
    let dest_id = h.state().session.documents()[1].doc.id;
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.floatInWindow", json!({"document": dest_id.0})).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().ui.document_windows.floating.len(), 1);

    let group_id = h.state().ui.document_windows.floating[0].0.id;
    let main_canvas = h.state().last_canvas_rect;
    let probe = main_canvas.center();

    // Place the native floating window so its desktop bounds overlap the main canvas.
    let vp = egui::ViewportId::from_hash_of(("test-behind-root-vp", group_id));
    let vp_key = egui::Id::unique(("floating document viewport", group_id));
    h.ctx.data_mut(|d| d.insert_temp(vp_key, vp));

    let mut viewports = egui::ViewportIdMap::default();
    viewports.insert(
        egui::ViewportId::ROOT,
        egui::ViewportInfo { inner_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1440.0, 900.0))), ..Default::default() },
    );
    viewports.insert(
        vp,
        egui::ViewportInfo { inner_rect: Some(main_canvas), outer_rect: Some(main_canvas), native_pixels_per_point: Some(1.0), ..Default::default() },
    );
    let _ = h.ctx.run_ui(egui::RawInput { viewport_id: egui::ViewportId::ROOT, viewports: viewports.clone(), ..Default::default() }, |_| {});
    let _ = h.ctx.run_ui(egui::RawInput { viewport_id: vp, viewports, ..Default::default() }, |_| {});

    // When the floating window is in front of ROOT, it wins on overlap.
    crate::canvas::document_windows::raise_in_stacking(&ctx, None);
    crate::canvas::document_windows::raise_in_stacking(&ctx, Some(group_id));
    assert_eq!(super::target_at(h.state(), probe).map(|(_, d, _)| d), Some(1));

    // When ROOT is raised in front of the native floating window, the main canvas wins instead.
    crate::canvas::document_windows::raise_in_stacking(&ctx, None);
    assert_eq!(super::target_at(h.state(), probe).map(|(_, d, _)| d), Some(0));
}

/// A dock over the canvas (Full Screen Mode With Menu Bar, #32065) keeps a drop from a floating window hidden behind the
/// main window, as the canvas itself does.
#[test]
fn drop_target_at_stops_at_a_dock_over_the_canvas_in_front_of_a_native_floating_window() {
    let (mut h, _) = harness();
    let ctx = h.ctx.clone();
    let dest_id = h.state().session.documents()[1].doc.id;
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.floatInWindow", json!({"document": dest_id.0})).unwrap();
    let dock = dock_over_canvas(&mut h);
    let group_id = h.state().ui.document_windows.floating[0].0.id;

    let vp = egui::ViewportId::from_hash_of(("test-behind-dock-vp", group_id));
    h.ctx.data_mut(|d| d.insert_temp(egui::Id::unique(("floating document viewport", group_id)), vp));
    let window = Rect::from_min_size(egui::Pos2::ZERO, vec2(1440.0, 900.0));
    let mut viewports = egui::ViewportIdMap::default();
    viewports.insert(egui::ViewportId::ROOT, egui::ViewportInfo { inner_rect: Some(window), ..Default::default() });
    viewports.insert(vp, egui::ViewportInfo { inner_rect: Some(window), outer_rect: Some(window), native_pixels_per_point: Some(1.0), ..Default::default() });
    let _ = h.ctx.run_ui(egui::RawInput { viewport_id: egui::ViewportId::ROOT, viewports: viewports.clone(), ..Default::default() }, |_| {});
    let _ = h.ctx.run_ui(egui::RawInput { viewport_id: vp, viewports, ..Default::default() }, |_| {});

    crate::canvas::document_windows::raise_in_stacking(&ctx, None);
    assert_eq!(super::target_at(h.state(), dock).map(|(_, d, _)| d), None, "the hidden window behind the dock takes no drop");
    crate::canvas::document_windows::raise_in_stacking(&ctx, Some(group_id));
    assert_eq!(super::target_at(h.state(), dock).map(|(_, d, _)| d), Some(1), "in front of the main window it takes the drop");
}

/// Two flat documents, "source-doc" (40×30) and "dest-doc" (60×50), each with only a Background, the Move tool active.
fn flat_harness(mode: &str, depth: u32, auto_select: bool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut s = photocraft_engine::Session::new();
    for (name, w, h) in [("source-doc", 40, 30), ("dest-doc", 60, 50)] {
        s.execute("file.new", json!({"width": w, "height": h, "name": name, "mode": mode, "depth": depth, "background": "white"})).unwrap();
        assert!(s.active().unwrap().doc.background().is_some(), "{name} is flat");
    }
    s.set_active(0);
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default())
    });
    h.state_mut().ui.tool = Tool::Move;
    h.state_mut().ui.tool_options.move_auto_select = auto_select;
    h.run_steps(8);
    h
}

/// The Background arrived in "dest-doc" as an ordinary layer, the source is as `before` with no alert open, and one
/// Undo takes the copy back.
fn assert_background_copied(h: &mut Harness<'_, Box<PhotocraftApp>>, before: &photocraft_doc::Document, steps: usize, case: &str) {
    let docs = h.state().session.documents();
    assert_eq!(docs[1].doc.layers.len(), 2, "{case}: the image arrives");
    let copied = &docs[1].doc.layers[1];
    assert!(!docs[1].doc.is_background(copied.id) && !copied.locks.position, "{case}: an ordinary layer");
    let size = photocraft_engine::layer_multi_cmds::layer_bounds(copied).unwrap();
    assert_eq!((size.width(), size.height()), (40, 30), "{case}: the whole image");
    assert_eq!(*docs[0].doc, *before, "{case}: the source document is unchanged");
    assert_eq!(docs[0].history.entries().len(), steps, "{case}: no step in the source");
    assert_eq!(docs[0].selected_layers(), [docs[0].doc.layers[0].id], "{case}: the source keeps its layer selection");
    assert!(!h.state().dialog_open(), "{case}: no conversion offer or lock alert");
    assert_eq!(h.state().session.active_index(), Some(1), "{case}: the destination is shown");
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(h.state().session.documents()[1].doc.layers.len(), 1, "{case}: one Undo removes the copy");
}

#[test]
fn a_lone_background_dragged_onto_a_tab_is_copied_and_leaves_the_source() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("cmyk", 8)] {
        for auto_select in [false, true] {
            let case = format!("{mode} {depth}, Auto-Select {auto_select}");
            let mut h = flat_harness(mode, depth, auto_select);
            let source = &h.state().session.documents()[0];
            let (before, steps) = (source.doc.clone(), source.history.entries().len());
            let grab = to_screen(&active_view(h.state()), 9.0, 11.0);
            let over_tab = tab(&h, "dest-doc");
            let drop = h.state().last_canvas_rect.center();
            drag_along(&mut h, &[grab, over_tab, drop], Modifiers::NONE);
            assert_background_copied(&mut h, &before, steps, &case);
        }
    }
}

/// Auto-Select deselects a lone Background on a click or a marquee over it: the next drag copies it all the same.
#[test]
fn a_deselected_lone_background_is_still_copied_with_auto_select() {
    for depth in [8, 16] {
        let mut h = flat_harness("rgb", depth, true);
        h.state_mut().run("select.deselectLayers", json!({})).unwrap();
        h.run_steps(2);
        let source = &h.state().session.documents()[0];
        assert!(source.selected_layers().is_empty());
        let (before, steps) = (source.doc.clone(), source.history.entries().len());
        let grab = to_screen(&active_view(h.state()), 9.0, 11.0);
        let over_tab = tab(&h, "dest-doc");
        let drop = h.state().last_canvas_rect.center();
        drag_along(&mut h, &[grab, over_tab, drop], Modifiers::NONE);
        assert_background_copied(&mut h, &before, steps, &format!("depth {depth}"));
    }
}

#[test]
fn a_lone_background_can_be_dragged_directly_between_tiles_and_floating_windows() {
    for floating in [false, true] {
        let case = if floating { "windows" } else { "tiles" };
        let mut h = flat_harness("rgb", 8, true);
        if floating {
            let ctx = h.ctx.clone();
            crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.floatAllInWindows", json!({})).unwrap();
            h.run_steps(4);
            for (_, rect) in &mut h.state_mut().ui.document_windows.floating {
                *rect = Rect::from_min_size(egui::pos2(50.0, 80.0), vec2(500.0, 400.0));
            }
            h.state_mut().ui.document_windows.floating[1].1 = Rect::from_min_size(egui::pos2(600.0, 80.0), vec2(500.0, 400.0));
        } else {
            tile(&mut h);
        }
        h.state_mut().session.set_active(0);
        h.run_steps(4);
        let view = |d| ToolHost::shown_space(&h.ctx, CanvasHost::primary(h.state(), d).canvas_id()).unwrap().view;
        let (grab, drop) = (to_screen(&view(0), 9.0, 11.0), to_screen(&view(1), 25.0, 35.0));
        let source = &h.state().session.documents()[0];
        let (before, steps) = (source.doc.clone(), source.history.entries().len());
        drag_along(&mut h, &[grab, drop], Modifiers::NONE);
        let copied = photocraft_engine::layer_multi_cmds::layer_bounds(&h.state().session.documents()[1].doc.layers[1]).unwrap();
        assert!((copied.x0 - 16).abs() <= 1 && (copied.y0 - 24).abs() <= 1, "{case}: the grabbed point lands under the pointer: {copied:?}");
        assert_background_copied(&mut h, &before, steps, case);
    }
}

#[test]
fn a_lone_background_released_in_its_own_document_still_asks_and_copies_nothing() {
    for depth in [8, 16] {
        let mut h = flat_harness("rgb", depth, false);
        let cells = tile(&mut h);
        let before = h.state().session.documents()[0].doc.clone();
        let view = view_of(h.state(), 0, cells[0].1.shrink(1.0));
        let (grab, drop) = (to_screen(&view, 9.0, 11.0), to_screen(&view, 20.0, 15.0));
        drag_along(&mut h, &[grab, cells[1].1.center(), drop], Modifiers::NONE);
        assert!(h.state().dialog_open(), "depth {depth}: the conversion offer or the lock alert opens");
        let docs = h.state().session.documents();
        assert_eq!(*docs[0].doc, *before, "depth {depth}");
        assert_eq!(docs[1].doc.layers.len(), 1, "depth {depth}: nothing is copied");
    }
}

#[test]
fn a_lone_background_that_visits_another_tab_and_comes_back_still_asks() {
    // (depth, Auto-Select, a dialog opens): a 16-bit drag with Auto-Select on is the marquee, which opens nothing.
    for (depth, auto_select, asks) in [(8, false, true), (8, true, true), (16, false, true), (16, true, false)] {
        let mut h = flat_harness("rgb", depth, auto_select);
        let before = h.state().session.documents()[0].doc.clone();
        let grab = to_screen(&active_view(h.state()), 9.0, 11.0);
        let (over_dest, over_source) = (tab(&h, "dest-doc"), tab(&h, "source-doc"));
        let back = to_screen(&active_view(h.state()), 20.0, 15.0);
        drag_along(&mut h, &[grab, over_dest, over_source, back], Modifiers::NONE);
        let docs = h.state().session.documents();
        let case = format!("depth {depth}, Auto-Select {auto_select}");
        assert_eq!(h.state().dialog_open(), asks, "{case}");
        assert_eq!(h.state().session.active_index(), Some(0), "{case}: the source is shown");
        assert_eq!(*docs[0].doc, *before, "{case}: the source is unchanged");
        assert_eq!(docs[1].doc.layers.len(), 1, "{case}: nothing is copied");
    }
}

/// An edit while the button is held, after the transfer began, ends what the drag may do with the Background.
#[test]
fn a_background_edited_during_its_transfer_is_neither_copied_nor_called_locked() {
    use crate::canvas::tools::move_tool::LockedRelease;
    for (edit, dest) in [("layer.new.layer", 1), ("layer.new.layerFromBackground", 1), ("layer.new.layerFromBackground", 0)] {
        let mut h = flat_harness("rgb", 16, false);
        let ctx = h.ctx.clone();
        let background = h.state().session.documents()[0].doc.layers[0].id;
        assert!(super::begin(h.state(), &ctx, vec![background], [9.0, 11.0], Some(LockedRelease::Alert), true, false));
        h.state_mut().run(edit, json!({})).unwrap();
        super::drop(h.state_mut(), &ctx, dest, super::DropTarget::Tab, false);
        assert_eq!(h.state().session.documents()[1].doc.layers.len(), 1, "{edit} to {dest}: nothing is copied");
        assert!(!h.state().dialog_open(), "{edit} to {dest}: no stale lock alert");
    }
}

#[test]
fn a_duotone_background_which_no_document_takes_is_refused_as_locked() {
    let mut h = flat_harness("grayscale", 8, false);
    h.state_mut().run("image.mode.duotone", json!({"type": "monotone"})).unwrap();
    h.run_steps(2);
    assert!(h.state().session.active().unwrap().doc.background().is_some());
    let grab = to_screen(&active_view(h.state()), 9.0, 11.0);
    let over_tab = tab(&h, "dest-doc");
    drag_along(&mut h, &[grab, over_tab], Modifiers::NONE);
    assert!(h.state().dialog_open(), "the lock alert opens");
    assert!(!h.state().ui.status_error, "no failed copy: {}", h.state().ui.status);
    assert_eq!(h.state().session.documents()[1].doc.layers.len(), 1);
}
