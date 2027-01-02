//! #30970: a Move-tool drag that shows another document through its tab and is released on that
//! document's canvas centres the layer on the drop point, as Photoshop does. A drag straight onto
//! another visible canvas keeps the grabbed point under the pointer, ⇧ at the release keeps its
//! result, and the cases the issue did not measure (selected pixels, several layers, a group) keep
//! the grabbed point under the pointer as before.

use craft::behavior::kurbo::Point;
use craft::ui::canvas::ToolHost;
use egui::{Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::{Document, LayerId};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::CanvasHost;
use crate::state::Tool;

/// "source-doc" (40×30) with a red 10×10 square at (4, 6) on "paint" and a blue 6×6 square at
/// (24, 14) on "paint2" ("paint" is active), and "dest-doc" (60×50). The source is shown, the Move
/// tool is active with Auto-Select off.
fn harness() -> (Harness<'static, Box<PhotocraftApp>>, LayerId, LayerId) {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 40, "height": 30, "name": "source-doc"})).unwrap();
    let mut square = |name: &str, rect: [u32; 4], color: &str| {
        let id = LayerId(s.execute("layer.new.layer", json!({"name": name})).unwrap()["layer"].as_u64().unwrap());
        s.execute("select.rect", json!({"x": rect[0], "y": rect[1], "width": rect[2], "height": rect[3]})).unwrap();
        s.execute("edit.fill", json!({"color": color})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        id
    };
    let paint2 = square("paint2", [24, 14, 6, 6], "#0000ff");
    let paint = square("paint", [4, 6, 10, 10], "#ff0000");
    s.execute("file.new", json!({"width": 60, "height": 50, "name": "dest-doc"})).unwrap();
    s.set_active(0);
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default())
    });
    h.state_mut().ui.tool = Tool::Move;
    h.state_mut().ui.tool_options.move_auto_select = false;
    h.run_steps(8);
    (h, paint, paint2)
}

/// The active document's view of the canvas area.
fn active_view(app: &PhotocraftApp) -> craft::behavior::CanvasView {
    let d = app.session.active_index().unwrap();
    let view = &app.ui.views[d];
    view.canvas_view(app.last_canvas_rect, app.canvas_ppp(), view.flip_horizontal, app.ui.view.display_aspect())
}

fn to_screen(view: &craft::behavior::CanvasView, x: f64, y: f64) -> Pos2 {
    view.to_screen(Point::new(x, y))
}

fn to_doc(view: &craft::behavior::CanvasView, p: Pos2) -> [f64; 2] {
    let at = view.to_doc(p);
    [at.x, at.y]
}

/// A document tab of the strip, by its accessible name.
fn tab(h: &Harness<'_, Box<PhotocraftApp>>, name: &str) -> Pos2 {
    let name = name.to_owned();
    h.get_by(move |n| n.role() == egui::accesskit::Role::Tab && n.label().is_some_and(|l| l.starts_with(&name))).rect().center()
}

/// Press at `path[0]`, move through the rest (a few frames at each) and release at the last point
/// with `release` held.
fn drag_along(h: &mut Harness<'_, Box<PhotocraftApp>>, path: &[Pos2], release: Modifiers) {
    let first = path[0];
    h.event(egui::Event::PointerMoved(first));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: first, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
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

/// The bounds of everything copied into "dest-doc" (all layers above its Background).
fn copied(doc: &Document) -> Rect {
    let r = doc.layers[1..].iter().filter_map(photocraft_engine::layer_multi_cmds::layer_bounds).fold(photocraft_geom::Rect::EMPTY, |a, b| a.union(&b));
    Rect::from_min_max(egui::pos2(r.x0 as f32, r.y0 as f32), egui::pos2(r.x1 as f32, r.y1 as f32))
}

/// Grabs source point `grab` with the Move tool, drags over the tab of "dest-doc" and releases on its
/// canvas centre with `release` held: the drop point in "dest-doc" and the copy's bounds. The source
/// document and its history are unchanged.
fn drag_via_tab(h: &mut Harness<'static, Box<PhotocraftApp>>, grab: [f64; 2], release: Modifiers) -> ([f64; 2], Rect) {
    let drop = h.state().last_canvas_rect.center();
    drag_via_tab_to(h, grab, release, drop)
}

/// As [`drag_via_tab`], released at screen point `drop` of the canvas.
fn drag_via_tab_to(h: &mut Harness<'static, Box<PhotocraftApp>>, grab: [f64; 2], release: Modifiers, drop: Pos2) -> ([f64; 2], Rect) {
    let before = h.state().session.documents()[0].doc.clone();
    let steps = h.state().session.documents()[0].history.entries().len();
    let grab = to_screen(&active_view(h.state()), grab[0], grab[1]);
    let over_tab = tab(h, "dest-doc");
    drag_along(h, &[grab, over_tab, drop], release);
    let st = h.state().session.active().unwrap();
    assert_eq!(st.doc.name, "dest-doc", "the destination is shown");
    assert!(st.doc.layers.len() > 1, "something was copied");
    let docs = h.state().session.documents();
    assert_eq!(*docs[0].doc, *before, "the source document does not change");
    assert_eq!(docs[0].history.entries().len(), steps, "no step in the source");
    (to_doc(&active_view(h.state()), drop), copied(&st.doc))
}

/// `r` is `source` moved by the drag from `grab` to `at`: the grabbed point is under the pointer.
fn assert_grab_kept(r: Rect, source: [f32; 2], grab: [f64; 2], at: [f64; 2]) {
    let want = egui::pos2(source[0] + (at[0] - grab[0]).round() as f32, source[1] + (at[1] - grab[1]).round() as f32);
    assert!((r.min - want).length() <= 1.0, "the grabbed point stays under the pointer: {r:?}, want min {want:?}");
}

#[test]
fn a_layer_dragged_over_a_tab_is_centred_on_the_drop_point() {
    let (mut h, _, _) = harness();
    // Grabbed 4 px right and down of the square's corner, 1 px in: off its centre (9, 11).
    let (at, r) = drag_via_tab(&mut h, [5.0, 7.0], Modifiers::NONE);
    assert_eq!(r.size(), vec2(10.0, 10.0));
    let off = r.center() - egui::pos2(at[0] as f32, at[1] as f32);
    assert!(off.length() <= 1.0, "centred on the drop point {at:?}: {r:?}");
}

#[test]
fn a_layer_dragged_straight_onto_another_visible_canvas_keeps_the_grabbed_point() {
    let (mut h, _, _) = harness();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.twoUpVertical", json!({})).unwrap();
    h.run_steps(3);
    h.state_mut().session.set_active(0);
    h.run_steps(4);
    let view = |d| ToolHost::shown_space(&h.ctx, CanvasHost::primary(h.state(), d).canvas_id()).unwrap().view;
    let (grab, drop) = (to_screen(&view(0), 5.0, 7.0), to_screen(&view(1), 25.0, 35.0));
    let at = to_doc(&view(1), drop);
    let before = h.state().session.documents()[0].doc.clone();
    drag_along(&mut h, &[grab, drop], Modifiers::NONE);
    let docs = h.state().session.documents();
    assert_eq!(docs[1].doc.layers.len(), 2, "the layer is copied");
    assert_eq!(*docs[0].doc, *before, "the source document does not change");
    assert_grab_kept(copied(&docs[1].doc), [4.0, 6.0], [5.0, 7.0], at);
}

#[test]
fn shift_at_the_release_after_a_tab_still_centres_the_copy_in_the_document() {
    let (mut h, _, _) = harness();
    // Released an eighth of the canvas off its centre, so that centring in the document and centring on the drop point differ.
    let canvas = h.state().last_canvas_rect;
    let (at, r) = drag_via_tab_to(&mut h, [5.0, 7.0], Modifiers::SHIFT, canvas.center() + canvas.size() / 8.0);
    assert!(at[0] - 30.0 >= 3.0 && at[1] - 25.0 >= 3.0, "the drop point {at:?} is off the document's centre (30, 25)");
    // "dest-doc" is 60×50: the 10×10 copy is centred in it, as before the fix, not on the drop point.
    assert_eq!(r, Rect::from_min_max(egui::pos2(25.0, 20.0), egui::pos2(35.0, 30.0)));
}

/// Not measured in the issue: selected pixels dragged over a tab keep the grabbed point under the pointer.
#[test]
fn selected_pixels_dragged_over_a_tab_keep_the_grabbed_point() {
    let (mut h, _, _) = harness();
    h.state_mut().run("select.rect", json!({"x": 4, "y": 6, "width": 10, "height": 10})).unwrap();
    h.run_steps(2);
    let (at, r) = drag_via_tab(&mut h, [5.0, 7.0], Modifiers::NONE);
    assert_eq!(r.size(), vec2(10.0, 10.0));
    assert_grab_kept(r, [4.0, 6.0], [5.0, 7.0], at);
}

/// Not measured in the issue: several layers dragged over a tab keep the grabbed point under the pointer.
#[test]
fn several_layers_dragged_over_a_tab_keep_the_grabbed_point() {
    let (mut h, paint, paint2) = harness();
    h.state_mut().run("layer.select", json!({"layer": paint2.0})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": paint.0, "mode": "add"})).unwrap();
    h.run_steps(2);
    let (at, r) = drag_via_tab(&mut h, [5.0, 7.0], Modifiers::NONE);
    assert_eq!(h.state().session.active().unwrap().doc.layers.len(), 3, "both layers are copied");
    // Their union runs from (4, 6) to (30, 20) in the source.
    assert_eq!(r.size(), vec2(26.0, 14.0));
    assert_grab_kept(r, [4.0, 6.0], [5.0, 7.0], at);
}

/// Not measured in the issue: a group dragged over a tab keeps the grabbed point under the pointer.
#[test]
fn a_group_dragged_over_a_tab_keeps_the_grabbed_point() {
    let (mut h, paint, _) = harness();
    h.state_mut().run("layer.select", json!({"layer": paint.0})).unwrap();
    h.state_mut().run("layer.new.groupFromLayers", json!({})).unwrap();
    h.run_steps(2);
    let st = h.state().session.active().unwrap();
    let group = st.active_layer.and_then(|id| st.doc.layer(id)).unwrap();
    assert!(group.is_group(), "the group is the active layer");
    let (at, r) = drag_via_tab(&mut h, [5.0, 7.0], Modifiers::NONE);
    let dest = &h.state().session.active().unwrap().doc;
    assert!(dest.layers[1].is_group(), "the group is copied");
    assert_eq!(r.size(), vec2(10.0, 10.0));
    assert_grab_kept(r, [4.0, 6.0], [5.0, 7.0], at);
}

/// A drag that passes another document's tab but is released on the canvas of a third, tiled
/// document keeps the grabbed point under the pointer: only the document whose tab was passed
/// centres the layer.
#[test]
fn a_layer_that_passes_a_tab_and_is_released_on_another_tiled_document_keeps_the_grabbed_point() {
    let (mut h, _, _) = harness();
    h.state_mut().run("file.new", json!({"width": 60, "height": 50, "name": "third-doc"})).unwrap();
    h.state_mut().session.set_active(0);
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.threeUpVertical", json!({})).unwrap();
    h.run_steps(4);
    h.state_mut().session.set_active(0);
    h.run_steps(4);
    let index = |h: &Harness<'_, Box<PhotocraftApp>>, name: &str| h.state().session.documents().iter().position(|d| d.doc.name == name).unwrap();
    let (source, third) = (index(&h, "source-doc"), index(&h, "third-doc"));
    let view = |d| ToolHost::shown_space(&h.ctx, CanvasHost::primary(h.state(), d).canvas_id()).unwrap().view;
    let (grab, drop) = (to_screen(&view(source), 5.0, 7.0), to_screen(&view(third), 25.0, 35.0));
    let at = to_doc(&view(third), drop);
    let over_tab = tab(&h, "dest-doc");
    let before = h.state().session.documents()[source].doc.clone();
    drag_along(&mut h, &[grab, over_tab, drop], Modifiers::NONE);
    let docs = h.state().session.documents();
    assert_eq!(docs[index(&h, "dest-doc")].doc.layers.len(), 1, "nothing is copied into the document whose tab was passed");
    assert_eq!(docs[third].doc.layers.len(), 2, "the layer is copied into the document released on");
    assert_eq!(*docs[source].doc, *before, "the source document does not change");
    assert_grab_kept(copied(&docs[third].doc), [4.0, 6.0], [5.0, 7.0], at);
}

/// Only the last tab passed counts, the source's own included. Side by side panes, "dest-doc" hidden
/// behind "third-doc" in the right pane: the drag passes the dest tab (which brings it into view and is
/// remembered), then the source's tab in the left pane, and is released on the dest canvas. The grabbed
/// point stays under the pointer.
#[test]
fn a_layer_that_passes_a_tab_and_then_its_own_tab_keeps_the_grabbed_point() {
    let (mut h, _, _) = harness();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.twoUpVertical", json!({})).unwrap();
    h.run_steps(3);
    // A new document joins the pane of the active one (#28419): the right pane, in front of "dest-doc".
    h.state_mut().session.set_active(1);
    h.run_steps(2);
    h.state_mut().run("file.new", json!({"width": 60, "height": 50, "name": "third-doc"})).unwrap();
    h.run_steps(3);
    let id = |h: &Harness<'_, Box<PhotocraftApp>>, d: usize| crate::state::ViewKey::first(h.state().session.documents()[d].doc.id);
    let (source, dest, third) = (id(&h, 0), id(&h, 1), id(&h, 2));
    crate::canvas::document_windows::activate_view(h.state_mut(), source);
    h.run_steps(4);
    let docked = &h.state().ui.document_windows.docked;
    assert!(docked.len() == 2 && docked[0].documents == [source] && docked[1].documents.contains(&dest), "two panes: {docked:?}");
    assert!(crate::canvas::document_windows::host_of(h.state(), dest).is_none(), "dest-doc is hidden");
    assert!(crate::canvas::document_windows::host_of(h.state(), source).is_some(), "the source is shown");
    let view = |d| ToolHost::shown_space(&h.ctx, CanvasHost::primary(h.state(), d).canvas_id()).unwrap().view;
    assert!(crate::canvas::document_windows::host_of(h.state(), third).is_some(), "third-doc is shown in front of dest-doc");
    // "third-doc" is as large as "dest-doc", so its canvas centre is the dest canvas centre once that is shown.
    let (grab, drop) = (to_screen(&view(0), 5.0, 7.0), to_screen(&view(2), 30.0, 25.0));
    let (over_dest, over_source) = (tab(&h, "dest-doc"), tab(&h, "source-doc"));
    let before = h.state().session.documents()[0].doc.clone();
    drag_along(&mut h, &[grab, over_dest, over_source, drop], Modifiers::NONE);
    assert!(crate::canvas::document_windows::host_of(h.state(), dest).is_some(), "the dest tab brought dest-doc into view");
    let at = to_doc(&ToolHost::shown_space(&h.ctx, CanvasHost::primary(h.state(), 1).canvas_id()).unwrap().view, drop);
    let docs = h.state().session.documents();
    assert_eq!(docs[1].doc.layers.len(), 2, "the layer is copied into dest-doc");
    assert_eq!(docs[2].doc.layers.len(), 1, "nothing is copied into third-doc");
    assert_eq!(*docs[0].doc, *before, "the source document does not change");
    assert_grab_kept(copied(&docs[1].doc), [4.0, 6.0], [5.0, 7.0], at);
}

/// Stacked panes: a drag from the upper pane's canvas to the lower pane's canvas crosses the lower
/// pane's tab on the way. That canvas was on screen already, so the tab did not bring the document
/// into view, and the drop keeps the grabbed point under the pointer.
#[test]
fn a_layer_dragged_across_a_visible_pane_s_tab_keeps_the_grabbed_point() {
    let (mut h, _, _) = harness();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.twoUpHorizontal", json!({})).unwrap();
    h.run_steps(3);
    h.state_mut().session.set_active(0);
    h.run_steps(4);
    let view = |d| ToolHost::shown_space(&h.ctx, CanvasHost::primary(h.state(), d).canvas_id()).unwrap().view;
    let (grab, drop) = (to_screen(&view(0), 5.0, 7.0), to_screen(&view(1), 25.0, 35.0));
    let over_dest = tab(&h, "dest-doc");
    assert!(over_dest.y > grab.y && over_dest.y < drop.y, "the panes are stacked and the lower pane's tab lies between them");
    let at = to_doc(&view(1), drop);
    let before = h.state().session.documents()[0].doc.clone();
    drag_along(&mut h, &[grab, over_dest, drop], Modifiers::NONE);
    let docs = h.state().session.documents();
    assert_eq!(docs[1].doc.layers.len(), 2, "the layer is copied");
    assert_eq!(*docs[0].doc, *before, "the source document does not change");
    assert_grab_kept(copied(&docs[1].doc), [4.0, 6.0], [5.0, 7.0], at);
}

/// Stacked panes, a second view of "dest-doc" behind the source in the upper pane and its first view in the lower
/// pane: a drag that passes the hidden view's tab and then the shown view's tab, and is released on the shown view's
/// canvas, keeps the grabbed point under the pointer. The tab that brought a view into view counts only for that view
/// (review on #33837).
#[test]
fn a_layer_that_passes_one_view_s_tab_and_is_released_on_another_shown_view_keeps_the_grabbed_point() {
    let (mut h, _, _) = harness();
    let ctx = h.ctx.clone();
    h.state_mut().session.set_active(1);
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.newWindowForDocument", json!({})).unwrap();
    h.run_steps(2);
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.twoUpHorizontal", json!({})).unwrap();
    h.run_steps(3);
    let (source, dest) = (h.state().session.documents()[0].doc.id, h.state().session.documents()[1].doc.id);
    let (first, second) = (crate::state::ViewKey::first(dest), crate::state::ViewKey { doc: dest, view: 1 });
    crate::canvas::document_windows::activate_view(h.state_mut(), crate::state::ViewKey::first(source));
    h.run_steps(4);
    let docked = &h.state().ui.document_windows.docked;
    assert_eq!(docked.len(), 2, "two panes");
    assert!(docked[0].documents.contains(&second) && docked[1].documents == [first], "the second view shares the upper pane: {docked:?}");
    assert!(crate::canvas::document_windows::host_of(h.state(), second).is_none(), "the second view is hidden");
    assert!(crate::canvas::document_windows::host_of(h.state(), first).is_some(), "the first view is shown");
    let view = |d, v| ToolHost::shown_space(&h.ctx, CanvasHost { view: v, ..CanvasHost::main(d) }.canvas_id()).unwrap().view;
    let (grab, drop) = (to_screen(&view(0, 0), 5.0, 7.0), to_screen(&view(1, 0), 25.0, 35.0));
    let at = to_doc(&view(1, 0), drop);
    let mut tabs: Vec<Pos2> =
        h.get_all_by(|n| n.role() == egui::accesskit::Role::Tab && n.label().is_some_and(|l| l.starts_with("dest-doc"))).map(|n| n.rect().center()).collect();
    tabs.sort_by(|a, b| a.y.total_cmp(&b.y));
    let [over_second, over_first] = tabs[..] else { panic!("two tabs of dest-doc: {tabs:?}") };
    assert!(over_second.y < grab.y && over_first.y > grab.y && over_first.y < drop.y, "the upper strip, then the lower pane's strip");
    let before = h.state().session.documents()[0].doc.clone();
    drag_along(&mut h, &[grab, over_second, over_first, drop], Modifiers::NONE);
    let docs = h.state().session.documents();
    assert_eq!(docs[1].doc.layers.len(), 2, "the layer is copied");
    assert_eq!(*docs[0].doc, *before, "the source document does not change");
    assert_grab_kept(copied(&docs[1].doc), [4.0, 6.0], [5.0, 7.0], at);
}
