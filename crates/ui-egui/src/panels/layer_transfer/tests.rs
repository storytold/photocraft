//! #589: layers dragged onto another document's tab, then dropped on its canvas, are copied there.

use craft::behavior::kurbo::Point;
use craft::ui::canvas::ToolHost;
use egui::{Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::LayerId;
use photocraft_engine::Session;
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

/// "source-doc" (40×30) with a red 10×10 square at (4, 6) on layer "paint", and "dest-doc" of size `dest`. The source
/// is active.
fn documents(dest: [u32; 2]) -> (Session, LayerId) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 40, "height": 30, "name": "source-doc"})).unwrap();
    let paint = LayerId(s.execute("layer.new.layer", json!({"name": "paint"})).unwrap()["layer"].as_u64().unwrap());
    s.execute("select.rect", json!({"x": 4, "y": 6, "width": 10, "height": 10})).unwrap();
    s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("file.new", json!({"width": dest[0], "height": dest[1], "name": "dest-doc"})).unwrap();
    s.set_active(0);
    (s, paint)
}

/// The app with the Move tool. Without `panels` the dock holds only the documents: drawing the panels is most of what a
/// frame costs, and only drags from the Layers panel need them.
fn open(s: Session, panels: bool) -> Harness<'static, Box<PhotocraftApp>> {
    use craft::behavior::dock::{Layout, Node, Workspace};
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default());
        if !panels {
            let documents = Node::tabs(vec![crate::panels::registry::CANVAS.to_owned()], 0);
            app.ui.docking = std::sync::Arc::new(Workspace::new(Layout::new(Some(documents), Vec::new())));
        }
        app.ui.tool = Tool::Move;
        app
    });
    h.run_steps(4);
    h
}

/// The documents of [`documents`], "dest-doc" being 60×50, with no panels.
fn harness() -> (Harness<'static, Box<PhotocraftApp>>, LayerId) {
    let (s, paint) = documents([60, 50]);
    (open(s, false), paint)
}

/// Shows document `d` again after a drop showed the other one.
fn show(h: &mut Harness<'_, Box<PhotocraftApp>>, d: usize) {
    h.state_mut().session.set_active(d);
    h.run_steps(2);
}

/// Takes the copy in the active "dest-doc" back and shows "source-doc" again.
fn undo_copy(h: &mut Harness<'_, Box<PhotocraftApp>>) {
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(h.state().session.documents()[1].doc.layers.len(), 1, "one Undo removes the copy");
    show(h, 0);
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
        for k in 1..=2 {
            h.event(egui::Event::PointerMoved(w[0] + (w[1] - w[0]) * (k as f32 / 2.0)));
            h.run_steps(1);
        }
        h.run_steps(1);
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

/// Selects 3×4 pixels of the painted square.
fn select_pixels(h: &mut Harness<'_, Box<PhotocraftApp>>) {
    h.state_mut().run("select.rect", json!({"x": 7, "y": 8, "width": 3, "height": 4})).unwrap();
    h.run_steps(1);
}

#[test]
fn a_move_drag_onto_a_tab_copies_the_layer_or_the_selected_pixels_and_leaves_the_source() {
    let (mut h, paint) = harness();
    let over_tab = tab(&h, "dest-doc");
    let drop = h.state().last_canvas_rect.center();
    let grab = |h: &Harness<'_, Box<PhotocraftApp>>, x, y| to_screen(&active_view(h.state()), x, y);

    // The whole layer: the grabbed pixel lands under the pointer.
    let (before, steps) = (h.state().session.documents()[0].doc.clone(), h.state().session.documents()[0].history.entries().len());
    let at = grab(&h, 9.0, 11.0);
    drag_along(&mut h, &[at, over_tab, drop], Modifiers::NONE);
    let at = to_doc(&active_view(h.state()), drop);
    let (name, r) = copy(&h);
    assert_eq!((name.as_str(), r.size()), ("paint", vec2(10.0, 10.0)));
    assert!((r.center() - egui::pos2(at[0] as f32, at[1] as f32)).length() <= 1.5, "{r:?} around {at:?}");
    assert_eq!(*h.state().session.documents()[0].doc, *before, "the source layer did not move");
    assert_eq!(h.state().session.documents()[0].history.entries().len(), steps, "no Move step in the source");
    undo_copy(&mut h);

    // Selected pixels, released outside every document: nothing is copied.
    select_pixels(&mut h);
    let (before, steps) = (h.state().session.documents()[0].doc.clone(), h.state().session.documents()[0].history.entries().len());
    let at = grab(&h, 8.0, 10.0);
    drag_along(&mut h, &[at, over_tab, Pos2::new(-10.0, -10.0)], Modifiers::NONE);
    assert_eq!(*h.state().session.documents()[0].doc, *before);
    assert_eq!(h.state().session.documents()[1].doc.layers.len(), 1, "a release outside the documents copies nothing");
    show(&mut h, 0);

    // The same released on the canvas: only those pixels are copied.
    let at = grab(&h, 8.0, 10.0);
    drag_along(&mut h, &[at, over_tab, drop], Modifiers::NONE);
    let at = to_doc(&active_view(h.state()), drop);
    let r = copy(&h).1;
    assert_eq!(r.size(), vec2(3.0, 4.0));
    assert!((r.min.x - (7.0 + at[0] - 8.0) as f32).abs() <= 1.0);
    assert_eq!(*h.state().session.documents()[0].doc, *before);
    assert_eq!(h.state().session.documents()[0].history.entries().len(), steps);
    undo_copy(&mut h);

    // #27053: pressed on the painted square beside the selected pixels, the drag takes the whole layer.
    let square = source_square(&h, paint);
    let at = grab(&h, 12.5, 14.5);
    drag_along(&mut h, &[at, over_tab, drop], Modifiers::NONE);
    let (name, r) = copy(&h);
    assert_eq!((name.as_str(), r.size()), ("paint", vec2(square.width() as f32, square.height() as f32)));
    assert_eq!(*h.state().session.documents()[0].doc, *before, "the source and its selection stay");
}

#[test]
fn a_selection_dragged_between_tiled_canvases_is_copied_and_one_that_returns_moves_in_its_source() {
    let (mut h, _) = harness();
    select_pixels(&mut h);
    let cells = tile(&mut h);
    let before = h.state().session.documents()[0].doc.clone();
    let source_view = view_of(h.state(), 0, cells[0].1.shrink(1.0));
    let grab = to_screen(&source_view, 8.0, 10.0);
    drag_along(&mut h, &[grab, cells[1].1.center()], Modifiers::NONE);
    assert_eq!(copy(&h).1.size(), vec2(3.0, 4.0));
    assert_eq!(*h.state().session.documents()[0].doc, *before);
    undo_copy(&mut h);

    // Over the other tile and back: the drag was never taken from the source.
    let history = h.state().session.documents()[0].history.past_len();
    let moved = to_screen(&source_view, 13.0, 10.0);
    assert!(cells[0].1.contains(moved), "release {moved:?} is outside source cell {:?}", cells[0].1);
    drag_along(&mut h, &[grab, cells[1].1.center(), moved], Modifiers::NONE);
    let docs = h.state().session.documents();
    assert_eq!(*docs[0].doc, *before, "a selection move remains floating until it is dropped");
    let floating = docs[0].floating.as_ref().expect("returning to the source preserves and releases the original move drag");
    assert!(floating.moved);
    assert_ne!(floating.offset, (0, 0));
    assert_eq!(docs[0].history.past_len(), history);
    assert_eq!(docs[1].doc.layers.len(), 1);
}

/// A moved float of the selected pixels in "source-doc" (#10059).
fn moved_float(h: &mut Harness<'_, Box<PhotocraftApp>>) {
    select_pixels(h);
    h.state_mut().run("select.float", json!({"dx": 5, "dy": 0})).unwrap();
    h.run_steps(1);
}

/// An ⌥-press on `at` of "source-doc", moved a little so the drag has made its copy. Returns the tab of "dest-doc".
fn option_drag(h: &mut Harness<'_, Box<PhotocraftApp>>, at: [f64; 2]) -> Pos2 {
    let grab = to_screen(&active_view(h.state()), at[0], at[1]);
    h.event(egui::Event::ModifiersChanged(Modifiers::ALT));
    h.event(egui::Event::PointerMoved(grab));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: grab, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::ALT });
    h.run_steps(1);
    for k in 1..=2 {
        h.event(egui::Event::PointerMoved(grab + vec2(0.0, 20.0 * k as f32)));
        h.run_steps(1);
    }
    tab(h, "dest-doc")
}

fn hover(h: &mut Harness<'_, Box<PhotocraftApp>>, over_tab: Pos2) {
    for k in 1..=2 {
        h.event(egui::Event::PointerMoved(over_tab + vec2(0.0, k as f32)));
        h.run_steps(1);
    }
}

fn release_at(h: &mut Harness<'_, Box<PhotocraftApp>>, p: Pos2) {
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.event(egui::Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);
}

/// An opacity edit lands while the button of an ⌥-drag is still held (as an opacity key would): the drag's copy is under
/// it and can't be taken back alone, so the hover and the release change nothing.
fn edit_then_hover_and_release(h: &mut Harness<'_, Box<PhotocraftApp>>, paint: LayerId, over_tab: Pos2) {
    h.state_mut().run("layer.setProps", json!({"layer": paint.0, "opacity": 0.3})).unwrap();
    h.run_steps(1);
    let opacity = |h: &Harness<'_, Box<PhotocraftApp>>| h.state().session.documents()[0].doc.layer(paint).unwrap().opacity;
    hover(h, over_tab);
    assert!((opacity(h) - 0.3).abs() < 1e-6, "the hover took the opacity edit back");
    release_at(h, over_tab);
    assert!((opacity(h) - 0.3).abs() < 1e-6, "the release took the opacity edit back");
    assert_eq!(h.state().session.documents()[1].doc.layers.len(), 1, "nothing is copied over a later edit");
}

/// #10059.
#[test]
fn an_option_drag_of_a_moved_float_onto_a_tab_keeps_the_source_float_and_a_later_edit() {
    let (mut h, paint) = harness();
    moved_float(&mut h);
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
    undo_copy(&mut h);

    let over_tab = option_drag(&mut h, [13.0, 10.0]);
    assert!(crate::move_mods::copying(h.state(), false), "the drag floats its copy");
    edit_then_hover_and_release(&mut h, paint, over_tab);
}

/// The same for an ⌥-drag of the whole layer, also one pressed outside a selection (#27053).
#[test]
fn an_edit_during_an_option_drag_of_a_layer_is_not_taken_back_by_a_tab_hover() {
    let (mut h, paint) = harness();
    select_pixels(&mut h);
    let over_tab = option_drag(&mut h, [12.5, 14.5]);
    assert!(crate::move_mods::duplicated(h.state()), "the drag made its copy");
    edit_then_hover_and_release(&mut h, paint, over_tab);
}

/// #10059.
#[test]
fn a_tab_hover_that_cannot_take_the_option_drag_back_keeps_the_move_going() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let (mut h, _) = harness();
    moved_float(&mut h);
    let over_tab = option_drag(&mut h, [13.0, 10.0]);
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
    hover(&mut h, over_tab);
    // Still the same ⌥-drag of the copy, its modifier state intact.
    assert_eq!(h.state().session.active().unwrap().doc.name, "source-doc");
    assert!(crate::layer_transfer::pointer_if_armed(h.state(), &h.ctx).is_some(), "the Move drag is still under way");
    assert!(crate::move_mods::copying(h.state(), false), "the drag's move state was cleared");
    gate.store(true, Ordering::Relaxed);
    release_at(&mut h, over_tab);
}

#[test]
fn a_layers_panel_drag_drops_the_layer_where_it_is_released() {
    let (s, _) = documents([40, 30]);
    let mut h = open(s, true);
    let row = crate::layers_panel_nodes::row(&h, "paint").center();
    let (over_tab, source_tab) = (tab(&h, "dest-doc"), tab(&h, "source-doc"));
    let drop = h.state().last_canvas_rect.center() + vec2(80.0, 60.0);

    // Over the tab and back to the source: nothing is copied.
    drag_along(&mut h, &[row, over_tab, source_tab, drop], Modifiers::NONE);
    let docs = h.state().session.documents();
    assert_eq!((docs[0].doc.layers.len(), docs[1].doc.layers.len()), (2, 1));
    assert_eq!(h.state().session.active_index(), Some(0));

    drag_along(&mut h, &[row, over_tab, drop], Modifiers::NONE);
    let at = to_doc(&active_view(h.state()), drop);
    let (name, r) = copy(&h);
    assert_eq!(name, "paint");
    assert!((r.center().x - at[0] as f32).abs() <= 1.0 && (r.center().y - at[1] as f32).abs() <= 1.0, "centred on the drop point {at:?}: {r:?}");
    assert_eq!(h.state().session.documents()[0].doc.layers.len(), 2, "the source keeps its layers");
    undo_copy(&mut h);

    // With Shift held at the release the layer keeps its place, as the documents have the same size.
    drag_along(&mut h, &[row, over_tab, drop], Modifiers::SHIFT);
    assert_eq!(copy(&h).1, Rect::from_min_max(egui::pos2(4.0, 6.0), egui::pos2(14.0, 16.0)));
    undo_copy(&mut h);

    // Onto the frame of a floating window: centred.
    float_all_with_dest_in_front(&mut h);
    h.run_steps(2);
    let window = Rect::from_min_size(egui::pos2(500.0, 80.0), vec2(400.0, 300.0));
    h.state_mut().ui.document_windows.floating[1].1 = window;
    h.run_steps(2);
    let frame = window.min + vec2(50.0, 5.0);
    assert_eq!(super::target_at(h.state(), frame).map(|(_, d, at)| (d, at)), Some((1, None)), "the frame is no canvas point");
    let row = crate::layers_panel_nodes::row(&h, "paint").center();
    drag_along(&mut h, &[row, frame], Modifiers::NONE);
    assert_eq!(copy(&h), ("paint".to_owned(), Rect::from_min_max(egui::pos2(15.0, 10.0), egui::pos2(25.0, 20.0))));
    assert_eq!(h.state().ui.document_windows.floating.len(), 2, "the windows stay open");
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
        let mut h = open(documents([60, 50]).0, true);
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

/// #16893.
#[test]
fn a_transfer_shows_the_view_whose_tab_or_tile_is_under_the_pointer() {
    // dest-doc has two views (Window › Arrange › New Window), the second in front. Layers dragged over the first tab show
    // the first view, not the document's front view.
    let (mut h, paint) = harness();
    let ctx = h.ctx.clone();
    let dest = h.state().session.documents()[1].doc.id;
    let source = h.state().session.documents()[0].doc.id;
    h.state_mut().session.set_active(1);
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.newWindowForDocument", json!({})).unwrap();
    h.run_steps(2);
    let first = crate::state::ViewKey::first(dest);
    let second = crate::canvas::document_windows::active_key(h.state()).unwrap();
    assert_ne!(second, first, "the new view is in front");
    crate::canvas::document_windows::activate_view(h.state_mut(), crate::state::ViewKey::first(source));
    h.run_steps(1);
    // A transfer under way, as a Layers panel or Move-tool drag of "paint" arms it, with the pointer over the first tab.
    assert!(super::begin(h.state(), &ctx, vec![paint], [8.0, 10.0], None, false, false));
    super::over_tab(h.state_mut(), &ctx, first);
    assert_eq!(crate::canvas::document_windows::active_key(h.state()), Some(first), "the hovered tab's view is shown");
    super::clear(&ctx);

    // The three views side by side, the second one in front of its document: each pane is a target for its own view, which
    // the release activates (#21700 review).
    crate::canvas::document_windows::activate_view(h.state_mut(), second);
    crate::canvas::document_windows::activate_view(h.state_mut(), crate::state::ViewKey::first(source));
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.threeUpVertical", json!({})).unwrap();
    h.run_steps(2);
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

/// Shows "dest-doc" in a floating window at `rect`, with a view of its own, and "source-doc" docked. Returns the window's id.
fn float_dest(h: &mut Harness<'static, Box<PhotocraftApp>>, rect: Rect) -> u64 {
    let ctx = h.ctx.clone();
    let dest = h.state().session.documents()[1].doc.id;
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.floatInWindow", json!({"document": dest.0})).unwrap();
    h.run_steps(2);
    assert_eq!(h.state().ui.document_windows.floating.len(), 1);
    h.state_mut().ui.document_windows.floating[0].1 = rect;
    h.state_mut().ui.views[1].zoom = 2.0;
    h.state_mut().ui.views[1].center = [35.0, 20.0];
    show(h, 0);
    h.state().ui.document_windows.floating[0].0.id
}

/// Runs a pass of an OS window for floating window `group` that is as `info` says and gets `events`, after one of a main
/// window at `root`. The app isn't drawn in them.
fn os_window(h: &Harness<'_, Box<PhotocraftApp>>, group: u64, root: Rect, info: egui::ViewportInfo, events: Vec<egui::Event>) -> egui::ViewportId {
    let vp = egui::ViewportId::from_hash_of(("test-vp", group));
    let register = || h.ctx.data_mut(|d| d.insert_temp(egui::Id::unique(("floating document viewport", group)), vp));
    register();
    let mut viewports = egui::ViewportIdMap::default();
    viewports.insert(egui::ViewportId::ROOT, egui::ViewportInfo { inner_rect: Some(root), ..Default::default() });
    viewports.insert(vp, egui::ViewportInfo { outer_rect: info.inner_rect, native_pixels_per_point: Some(1.0), ..info });
    let _ = h.ctx.run_ui(egui::RawInput { viewport_id: egui::ViewportId::ROOT, viewports: viewports.clone(), ..Default::default() }, |_| {});
    let _ = h.ctx.run_ui(egui::RawInput { viewport_id: vp, viewports, events, ..Default::default() }, |_| {});
    register();
    vp
}

fn at(rect: Rect) -> egui::ViewportInfo {
    egui::ViewportInfo { inner_rect: Some(rect), ..Default::default() }
}

const ROOT: Rect = Rect::from_min_max(Pos2::ZERO, egui::pos2(1440.0, 900.0));

/// "paint" arrived in "dest-doc", which is shown, with the point grabbed at `grab` on `drop`.
fn assert_landed(h: &Harness<'_, Box<PhotocraftApp>>, before: photocraft_geom::Rect, paint: LayerId, grab: [f64; 2], drop: [f64; 2]) {
    let want = before.translate((drop[0] - grab[0]).round() as i32, (drop[1] - grab[1]).round() as i32);
    let want = Rect::from_min_max(egui::pos2(want.x0 as f32, want.y0 as f32), egui::pos2(want.x1 as f32, want.y1 as f32));
    assert_eq!(copy(h), ("paint".to_owned(), want), "the source bounds moved by the way from the grab to the drop");
    assert_eq!(source_square(h, paint), before, "the source layer stays");
    assert_eq!(h.state().session.documents()[1].doc.layers.len(), 2, "exactly one copy arrived");
}

fn shown_view(h: &Harness<'_, Box<PhotocraftApp>>, d: usize) -> craft::behavior::CanvasView {
    ToolHost::shown_space(&h.ctx, CanvasHost::primary(h.state(), d).canvas_id()).unwrap().view
}

/// #16076.
#[test]
fn a_move_drag_between_floating_windows() {
    let (mut h, paint) = harness();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.floatAllInWindows", json!({})).unwrap();
    h.run_steps(2);
    assert_eq!(h.state().ui.document_windows.floating.len(), 2);
    // Side by side, so they don't cover each other, each with a view of its own.
    h.state_mut().ui.document_windows.floating[0].1 = Rect::from_min_size(egui::pos2(50.0, 80.0), vec2(500.0, 400.0));
    h.state_mut().ui.document_windows.floating[1].1 = Rect::from_min_size(egui::pos2(600.0, 80.0), vec2(500.0, 400.0));
    h.state_mut().ui.views[0].zoom = 1.5;
    h.state_mut().ui.views[1].zoom = 2.0;
    h.state_mut().ui.views[1].center = [35.0, 20.0];
    show(&mut h, 0);
    let before = source_square(&h, paint);
    let (view0, view1) = (shown_view(&h, 0), shown_view(&h, 1));
    assert_ne!(view0.zoom, view1.zoom, "source and destination views must have distinct zoom transforms");
    let (grab, drop) = ([6.0, 8.0], [25.0, 35.0]);
    drag_along(&mut h, &[to_screen(&view0, grab[0], grab[1]), to_screen(&view1, drop[0], drop[1])], Modifiers::NONE);
    assert_landed(&h, before, paint, grab, drop);
    assert_eq!(h.state().ui.document_windows.floating.len(), 2);
}

/// The release arrives in the floating window's own viewport, not in the main window's (Linux, #16076).
#[test]
fn a_move_drag_from_docked_to_floating_viewport_transfers_layer() {
    let (mut h, paint) = harness();
    // Clear of the source document in the middle of the canvas.
    let window = Rect::from_min_size(egui::pos2(50.0, 80.0), vec2(500.0, 400.0));
    let group = float_dest(&mut h, window);
    let before = source_square(&h, paint);
    let (grab, drop) = ([6.0, 8.0], [25.0, 35.0]);
    let press = to_screen(&shown_view(&h, 0), grab[0], grab[1]);
    let release = to_screen(&shown_view(&h, 1), drop[0], drop[1]) - window.min.to_vec2();
    h.event(egui::Event::PointerMoved(press));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: press, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(2);
    let released = egui::Event::PointerButton { pos: release, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE };
    os_window(&h, group, ROOT, at(window), vec![egui::Event::PointerMoved(release), released]);
    h.run_steps(3);
    assert_landed(&h, before, paint, grab, drop);
    assert_eq!(h.state().ui.document_windows.floating.len(), 1);
}

#[test]
fn the_drop_target_among_floating_windows_is_the_visible_one_under_the_pointer() {
    let (mut h, _) = harness();
    let ctx = h.ctx.clone();
    float_all_with_dest_in_front(&mut h);
    h.run_steps(2);
    let target = |h: &Harness<'_, Box<PhotocraftApp>>, p: Pos2| super::target_at(h.state(), p).map(|(_, d, at)| (d, at));
    let document = |h: &Harness<'_, Box<PhotocraftApp>>, p: Pos2| target(h, p).map(|(d, _)| d);
    let ids: Vec<u64> = h.state().ui.document_windows.floating.iter().map(|(g, _)| g.id).collect();
    let [source, dest] = ids[..] else { panic!("two floating windows") };

    // Windows drawn inside the main window: the one focused last wins, whatever order they stand in.
    let overlap = Rect::from_min_size(egui::pos2(200.0, 120.0), vec2(400.0, 300.0));
    for (_, rect) in &mut h.state_mut().ui.document_windows.floating {
        *rect = overlap;
    }
    assert_eq!(document(&h, overlap.center()), Some(1), "none focused yet: the later one");
    for (front, d) in [(source, 0), (dest, 1)] {
        crate::canvas::document_windows::raise_in_stacking(&ctx, Some(front));
        assert_eq!(document(&h, overlap.center()), Some(d));
    }
    assert_eq!(h.state().ui.document_windows.floating.iter().map(|(g, _)| g.id).collect::<Vec<_>>(), ids, "focus doesn't reorder the windows");

    // They are hit in the main window's own coordinates, wherever that stands on the desktop.
    h.state_mut().ui.document_windows.floating[0].1 = Rect::from_min_size(egui::pos2(900.0, 500.0), vec2(200.0, 200.0));
    let moved = Rect::from_min_size(egui::pos2(500.0, 400.0), ROOT.size());
    let viewports = [(egui::ViewportId::ROOT, at(moved))].into_iter().collect();
    let _ = h.ctx.run_ui(egui::RawInput { viewports, ..Default::default() }, |_| {});
    assert_eq!(document(&h, overlap.center()), Some(1), "a window inside the main window");

    // An OS window is hit where it is on the desktop, not at the rectangle kept for it (a maximized one's is stale).
    let bounds = Rect::from_min_size(egui::pos2(1500.0, 500.0), vec2(200.0, 200.0));
    os_window(&h, dest, moved, at(bounds), Vec::new());
    assert_eq!(target(&h, bounds.min - moved.min.to_vec2() + vec2(100.0, 5.0)), Some((1, None)), "its frame");
    assert_ne!(document(&h, bounds.center()), Some(1), "desktop coordinates taken for the main window's");
    assert_ne!(document(&h, overlap.center()), Some(1), "outside the OS window");

    // A minimized window is no target.
    os_window(&h, dest, moved, egui::ViewportInfo { minimized: Some(true), ..at(bounds) }, Vec::new());
    assert_ne!(document(&h, bounds.center() - moved.min.to_vec2()), Some(1), "a minimized window");
    assert_ne!(document(&h, overlap.center()), Some(1), "the rectangle kept for a minimized window");
}

#[test]
fn drop_target_at_prefers_main_canvas_over_native_floating_window_behind_root() {
    let (mut h, _) = harness();
    let ctx = h.ctx.clone();
    let group = float_dest(&mut h, Rect::from_min_size(egui::pos2(600.0, 80.0), vec2(500.0, 400.0)));
    // The OS window covers the main canvas.
    let canvas = h.state().last_canvas_rect;
    os_window(&h, group, ROOT, at(canvas), Vec::new());
    for (front, d) in [(Some(group), 1), (None, 0)] {
        crate::canvas::document_windows::raise_in_stacking(&ctx, front);
        assert_eq!(super::target_at(h.state(), canvas.center()).map(|(_, d, _)| d), Some(d), "the window in front wins");
    }
}

/// A Layers panel drag of `paint` from "source-doc" under way.
fn arm(app: &PhotocraftApp, paint: LayerId) {
    let t = super::Transfer {
        source: app.session.documents()[0].doc.id,
        layers: vec![paint.0],
        grab: None,
        label: "paint".to_string(),
        selection_only: false,
        prepared_target: None,
        locked: None,
        background: false,
    };
    app.ctx().data_mut(|d| d.insert_temp(super::key(), t));
}

#[test]
fn stale_release_in_inactive_floating_viewport_does_not_fire_on_new_root_drag() {
    let (mut h, paint) = harness();
    let ctx = h.ctx.clone();
    // Clear of the source document in the middle of the canvas.
    let window = Rect::from_min_size(egui::pos2(50.0, 80.0), vec2(500.0, 400.0));
    let group = float_dest(&mut h, window);

    // An OS window for it that got a pointer release earlier.
    let inside_local = egui::pos2(100.0, 100.0);
    let released = egui::Event::PointerButton { pos: inside_local, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE };
    let vp = os_window(&h, group, ROOT, at(window), vec![egui::Event::PointerMoved(inside_local), released]);
    assert!(h.ctx.input_for(vp, |i| i.pointer.any_released()), "precondition: vp holds a release");

    // An idle `prepare` / `finish` pass must retire the stale release in `vp` while `vp` still holds it.
    super::prepare(h.state_mut(), &ctx);
    assert!(ctx.input_for(vp, |i| i.pointer.primary_released()), "vp still retains raw primary_released()");
    assert!(!super::pointer_status(h.state(), &ctx).released, "retired release in vp must not report as a new release");

    // Even if a transfer arms on ROOT in the same pass before `vp` advances, `finish` must not drop into `vp`.
    arm(h.state(), paint);
    super::finish(h.state_mut(), &ctx);
    assert_eq!(h.state().session.documents()[1].doc.layers.len(), 1, "stale release in vp must not drop a newly armed transfer");
    super::clear(&ctx);

    // Start a new Move drag in ROOT without advancing vp's input.
    let before = source_square(&h, paint);
    let view0 = shown_view(&h, 0);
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
fn a_drop_places_the_layer_by_target_shift_and_document_size_and_leaves_the_jobs_document() {
    use super::DropTarget::{Canvas, Frame, Tab};
    let ([kept, middle, middle_of_larger], job) = ([[4, 6], [15, 10], [25, 20]], photocraft_engine::jobs::JobId(42));
    for (size, target, shift, want) in [
        ([40, 30], Tab, false, kept),
        ([40, 30], Canvas([30.0, 20.0]), true, kept),
        ([40, 30], Canvas([30.0, 20.0]), false, [25, 15]),
        ([40, 30], Frame, false, middle),
        ([60, 50], Canvas([30.0, 20.0]), false, [25, 15]),
        ([60, 50], Tab, false, middle_of_larger),
        ([60, 50], Canvas([30.0, 20.0]), true, middle_of_larger),
    ] {
        let (s, paint) = documents(size);
        let mut app = PhotocraftApp::new(s, crate::Services::default());
        let ctx = app.ctx().clone();
        app.session.set_active(1);
        app.jobs.focus = Some(job);
        arm(&app, paint);
        super::drop(&mut app, &ctx, 1, target, shift);
        let copied = photocraft_engine::layer_multi_cmds::layer_bounds(&app.session.documents()[1].doc.layers[1]).unwrap();
        assert_eq!(([copied.x0, copied.y0], copied.width()), (want, 10), "{target:?}, Shift {shift}, onto {size:?}");
        assert_eq!(app.jobs.focus, None, "the destination was already active");

        // Back in its own document it copies nothing, and that document takes the place of the job's too.
        app.session.set_active(0);
        app.jobs.focus = Some(job);
        arm(&app, paint);
        super::drop(&mut app, &ctx, 0, Canvas([10.0, 10.0]), false);
        assert_eq!((app.jobs.focus, app.session.documents()[0].doc.layers.len()), (None, 2));
    }
}

/// A dock over the canvas (Full Screen Mode With Menu Bar, #32065) keeps a drop from a floating window hidden behind the
/// main window, as the canvas itself does.
#[test]
fn drop_target_at_stops_at_a_dock_over_the_canvas_in_front_of_a_native_floating_window() {
    let mut h = open(documents([60, 50]).0, true);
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

/// "dest-doc" (60×50) and "source-1", "source-2"... (40×30) in `modes`, each with only a Background.
fn flat_documents(modes: &[(&str, u32)]) -> Session {
    let mut s = Session::new();
    for (i, (mode, depth)) in [("rgb", 8)].iter().chain(modes).enumerate() {
        let (name, w, h) = if i == 0 { ("dest-doc".to_owned(), 60, 50) } else { (format!("source-{i}"), 40, 30) };
        s.execute("file.new", json!({"width": w, "height": h, "name": name, "mode": mode, "depth": depth, "background": "white"})).unwrap();
        assert!(s.active().unwrap().doc.background().is_some(), "{name} is flat");
    }
    s.set_active(1);
    s
}

/// Drags the Background of `source` along `path` from its point (9, 11). It arrives in "dest-doc" as an ordinary layer,
/// the source is as before with no alert open, and one Undo takes the copy back. Returns where the copy was.
fn assert_background_copied(h: &mut Harness<'_, Box<PhotocraftApp>>, source: usize, path: &[Pos2]) -> photocraft_geom::Rect {
    let st = &h.state().session.documents()[source];
    let (before, steps, case) = (st.doc.clone(), st.history.entries().len(), st.doc.name.clone());
    drag_along(h, path, Modifiers::NONE);
    let docs = h.state().session.documents();
    assert_eq!(docs[0].doc.layers.len(), 2, "{case}: the image arrives");
    let copied = &docs[0].doc.layers[1];
    assert!(!docs[0].doc.is_background(copied.id) && !copied.locks.position, "{case}: an ordinary layer");
    let bounds = photocraft_engine::layer_multi_cmds::layer_bounds(copied).unwrap();
    assert_eq!((bounds.width(), bounds.height()), (40, 30), "{case}: the whole image");
    assert_eq!(*docs[source].doc, *before, "{case}: the source document is unchanged");
    assert_eq!(docs[source].history.entries().len(), steps, "{case}: no step in the source");
    assert_eq!(docs[source].selected_layers(), [docs[source].doc.layers[0].id], "{case}: the source has its layer selected");
    assert!(!h.state().dialog_open(), "{case}: no conversion offer or lock alert");
    assert_eq!(h.state().session.active_index(), Some(0), "{case}: the destination is shown");
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(h.state().session.documents()[0].doc.layers.len(), 1, "{case}: one Undo removes the copy");
    bounds
}

/// #27054. The press starts the conversion offer (8-bit RGB), the locked drag (CMYK, Auto-Select off) or the layer marquee
/// (Auto-Select on a selected 16-bit Background, or on one that a click or an earlier marquee deselected).
#[test]
fn a_lone_background_dragged_onto_a_tab_is_copied_and_leaves_the_source() {
    let mut h = open(flat_documents(&[("rgb", 8), ("cmyk", 8), ("rgb", 16), ("grayscale", 8)]), false);
    let over_tab = tab(&h, "dest-doc");
    for (source, auto_select, deselected) in [(1, true, false), (2, false, false), (3, true, false), (1, true, true)] {
        h.state_mut().ui.tool_options.move_auto_select = auto_select;
        show(&mut h, source);
        if deselected {
            h.state_mut().run("select.deselectLayers", json!({})).unwrap();
            assert!(h.state().session.active().unwrap().selected_layers().is_empty());
        }
        let grab = to_screen(&active_view(h.state()), 9.0, 11.0);
        let drop = h.state().last_canvas_rect.center();
        assert_background_copied(&mut h, source, &[grab, over_tab, drop]);
    }

    // No document takes a Duotone layer: refused as locked, not as a failed copy.
    h.state_mut().ui.tool_options.move_auto_select = false;
    show(&mut h, 4);
    h.state_mut().run("image.mode.duotone", json!({"type": "monotone"})).unwrap();
    h.run_steps(1);
    assert!(h.state().session.active().unwrap().doc.background().is_some());
    let grab = to_screen(&active_view(h.state()), 9.0, 11.0);
    drag_along(&mut h, &[grab, over_tab], Modifiers::NONE);
    assert!(h.state().dialog_open(), "the lock alert opens");
    assert!(!h.state().ui.status_error, "no failed copy: {}", h.state().ui.status);
    assert_eq!(h.state().session.documents()[0].doc.layers.len(), 1);
}

/// #27054.
#[test]
fn a_lone_background_is_copied_to_another_tile_and_still_asks_when_released_in_its_own() {
    let mut h = open(flat_documents(&[("rgb", 8)]), false);
    let cells = tile(&mut h);
    show(&mut h, 1);
    let other = cells.iter().find(|(d, _)| *d == 0).unwrap().1.center();
    let view = shown_view(&h, 1);
    let grab = to_screen(&view, 9.0, 11.0);
    let drop = to_doc(&shown_view(&h, 0), other);
    let copied = assert_background_copied(&mut h, 1, &[grab, other]);
    let off = (f64::from(copied.x0) - (drop[0] - 9.0), f64::from(copied.y0) - (drop[1] - 11.0));
    assert!(off.0.abs() <= 1.0 && off.1.abs() <= 1.0, "the grabbed point lands under the pointer: {copied:?}, dropped at {drop:?}");
    show(&mut h, 1);
    let before = h.state().session.documents()[1].doc.clone();
    drag_along(&mut h, &[grab, other, to_screen(&view, 20.0, 15.0)], Modifiers::NONE);
    assert!(h.state().dialog_open(), "it asks");
    let docs = h.state().session.documents();
    assert_eq!(*docs[1].doc, *before);
    assert_eq!(docs[0].doc.layers.len(), 1, "nothing is copied");
}

/// #27054.
#[test]
fn a_lone_background_that_visits_another_tab_and_comes_back_still_asks() {
    let mut h = open(flat_documents(&[("rgb", 16), ("rgb", 16), ("rgb", 8)]), false);
    // (document, Auto-Select, a dialog opens): a 16-bit drag with Auto-Select on is the marquee, which opens nothing.
    for (source, auto_select, asks) in [(1, true, false), (2, false, true), (3, true, true)] {
        h.state_mut().ui.tool_options.move_auto_select = auto_select;
        show(&mut h, source);
        let before = h.state().session.documents()[source].doc.clone();
        let view = active_view(h.state());
        let (grab, back) = (to_screen(&view, 9.0, 11.0), to_screen(&view, 20.0, 15.0));
        let (over_dest, over_source) = (tab(&h, "dest-doc"), tab(&h, &before.name));
        drag_along(&mut h, &[grab, over_dest, over_source, back], Modifiers::NONE);
        let docs = h.state().session.documents();
        let case = format!("{}, Auto-Select {auto_select}", before.name);
        assert_eq!(h.state().dialog_open(), asks, "{case}");
        assert_eq!(h.state().session.active_index(), Some(source), "{case}: the source is shown");
        assert_eq!(*docs[source].doc, *before, "{case}: the source is unchanged");
        assert_eq!(docs[0].doc.layers.len(), 1, "{case}: nothing is copied");
        if asks {
            h.key_press(egui::Key::Escape);
            h.run_steps(2);
            assert!(!h.state().dialog_open(), "{case}: closed again");
        }
    }
}

/// An edit while the button is held, after the transfer began, ends what the drag may do with the Background.
#[test]
fn a_background_edited_during_its_transfer_is_neither_copied_nor_called_locked() {
    use crate::canvas::tools::move_tool::LockedRelease;
    for (edit, dest) in [("layer.new.layer", 0), ("layer.new.layerFromBackground", 0), ("layer.new.layerFromBackground", 1)] {
        let mut app = PhotocraftApp::new(flat_documents(&[("rgb", 16)]), crate::Services::default());
        let ctx = app.ctx().clone();
        let background = app.session.documents()[1].doc.layers[0].id;
        assert!(super::begin(&app, &ctx, vec![background], [9.0, 11.0], Some(LockedRelease::Alert), true, false));
        app.run(edit, json!({})).unwrap();
        super::drop(&mut app, &ctx, dest, super::DropTarget::Tab, false);
        assert_eq!(app.session.documents()[0].doc.layers.len(), 1, "{edit} to {dest}: nothing is copied");
        assert!(!app.dialog_open(), "{edit} to {dest}: no stale lock alert");
    }
}
