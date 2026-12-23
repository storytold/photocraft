//! #12493: a right-click over the warp grid opens the transform menu in its Warp form, not the Move tool's layer
//! picker: the measured entries in their order and groups, greyed as measured with no warp point picked (plus Toggle
//! Guides, which has no command yet, and the rotations and flips, which the session takes only outside Warp), Remove
//! Warp Split enabled with a point on a split line picked, and a box mode picked there leaving Warp for the box with
//! the warp held: it moves with the box, comes back in Warp mode, survives Undo and Redo, and the commit applies both.

use craft::behavior::geometry::TransformMode;
use craft::behavior::kurbo::Vec2;
use craft::behavior::{EditEvent, Mixed};
use craft::draw::ui::transform::{TransformEdit, TransformPhase};
use egui::accesskit::Role;
use egui::{Modifiers, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_geom::warp::Warp;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::document_display::active_view;
use crate::canvas_tool_menu::tests::{menu_row, right_click};
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The reference's Warp-mode menu, a group per slice.
const GROUPS: &[&[&str]] = &[
    &["Free Transform"],
    &["Scale", "Rotate", "Skew", "Distort", "Perspective"],
    &["Warp", "Split Warp Horizontally", "Split Warp Vertically", "Split Warp Crosswise", "Remove Warp Split"],
    &["Convert Warp Anchor Point"],
    &["Toggle Guides"],
    &["Content-Aware Scale", "Puppet Warp"],
    &["Rotate Object"],
    &["Rotate 180°", "Rotate 90° Clockwise", "Rotate 90° Counter Clockwise"],
    &["Flip Horizontal", "Flip Vertical"],
];

/// Greyed with no warp point picked: the measured five, Toggle Guides (no command yet) and the rotations and flips.
const GREYED: [&str; 11] = [
    "Remove Warp Split",
    "Convert Warp Anchor Point",
    "Toggle Guides",
    "Content-Aware Scale",
    "Puppet Warp",
    "Rotate Object",
    "Rotate 180°",
    "Rotate 90° Clockwise",
    "Rotate 90° Counter Clockwise",
    "Flip Horizontal",
    "Flip Vertical",
];

/// A 200 × 150 document with a filled pixel layer (a blue block on red, so a warp shows), the Move tool, and Warp open
/// on the layer with a 3 × 3 grid, in a window tall enough for the whole menu.
fn warping() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 150})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#c03020"})).unwrap();
    app.run("select.rect", json!({"x": 50, "y": 30, "width": 40, "height": 40})).unwrap();
    app.run("edit.fill", json!({"color": "#2040c0"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.ui.tool = Tool::Move;
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.transform.warp", json!({})).unwrap();
    crate::menus::invoke(&mut app, &ctx, "edit.transform.warpGrid", json!({"size": 3})).unwrap();
    app.sync_views();
    let mut h = Harness::builder().with_size(vec2(1400.0, 1200.0)).with_context(app.ctx().clone()).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            let ctx = ui.ctx().clone();
            if !ctx.fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::default());
    h.run_steps(4);
    assert!(in_warp(&h), "Warp is open");
    h
}

fn in_warp(h: &H) -> bool {
    h.state().ui.transform.as_ref().is_some_and(|t| t.session.warp().is_some())
}

/// The screen point of the warp mesh's control point at `(column, row)` in point steps.
fn mesh_point(h: &H, column: usize, row: usize) -> Pos2 {
    let warp = h.state().ui.transform.as_ref().and_then(|t| t.session.warp()).expect("Warp is open");
    active_view(h.state()).expect("a view").to_screen(warp.mesh.point(column, row))
}

/// Right-clicks inside the first patch, away from every control point.
fn open_menu(h: &mut H) {
    let (a, b) = (mesh_point(h, 0, 0), mesh_point(h, 3, 3));
    right_click(h, a.lerp(b, 0.5), Modifiers::NONE);
    h.run_steps(2);
}

/// One row of the open menu: its label, top edge and whether it is greyed.
type Row = (String, f32, bool);

fn rows(h: &H) -> Vec<Row> {
    let mut rows: Vec<Row> = h
        .query_all_by_role(Role::MenuItem)
        .chain(h.query_all_by_role(Role::MenuItemCheckBox))
        .chain(h.query_all_by_role(Role::MenuItemRadio))
        .map(|n| {
            let node = n.accesskit_node();
            (node.label().unwrap_or_default(), n.rect().top(), node.is_disabled())
        })
        .collect();
    rows.sort_by(|a, b| a.1.total_cmp(&b.1));
    rows
}

/// The open menu's labels, split into groups where a separator widens the gap between two rows.
fn groups(rows: &[Row]) -> Vec<Vec<String>> {
    let gaps: Vec<f32> = rows.windows(2).map(|w| w[1].1 - w[0].1).collect();
    let pitch = gaps.iter().copied().fold(f32::INFINITY, f32::min);
    let mut out: Vec<Vec<String>> = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        if i == 0 || gaps[i - 1] > pitch + 2.0 {
            out.push(Vec::new());
        }
        if let Some(group) = out.last_mut() {
            group.push(row.0.clone());
        }
    }
    out
}

fn greyed(rows: &[Row]) -> Vec<String> {
    rows.iter().filter(|r| r.2).map(|r| r.0.clone()).collect()
}

#[test]
fn right_click_in_warp_opens_the_warp_menu_not_the_layer_picker() {
    let mut h = warping();
    open_menu(&mut h);
    let rows = rows(&h);
    let want: Vec<Vec<String>> = GROUPS.iter().map(|g| g.iter().map(|l| l.to_string()).collect()).collect();
    assert_eq!(groups(&rows), want, "entries, order and separators");
    assert_eq!(greyed(&rows), GREYED, "greyed with no warp point picked");
    assert!(h.state().ui.canvas_tool_menu.is_none(), "the Move tool's layer picker stays shut");
    assert!(in_warp(&h), "opening the menu leaves Warp open");
}

#[test]
fn remove_warp_split_is_enabled_with_a_split_line_point_picked() {
    let mut h = warping();
    let p = mesh_point(&h, 3, 3);
    h.hover_at(p);
    h.run_steps(1);
    h.drag_at(p);
    h.run_steps(1);
    h.drop_at(p);
    h.run_steps(2);
    open_menu(&mut h);
    let row = menu_row(&h, "Remove Warp Split").expect("Remove Warp Split in the Warp menu");
    assert!(!row.accesskit_node().is_disabled(), "a picked inner anchor enables Remove Warp Split");
}

/// The open session's warp, in Warp mode.
fn session_warp(h: &H) -> Option<Warp> {
    h.state().ui.transform.as_ref().and_then(|t| t.session.warp()).map(|w| w.warp.clone())
}

/// The warp held under the box's mode, as the box has moved it.
fn held(h: &H) -> Option<Warp> {
    let (t, pv) = (h.state().ui.transform.as_ref()?, h.state().transform_preview.as_ref()?);
    crate::transform_tool::held_warp(t, pv)
}

/// Pulls the grid's first inner anchor 15 px right and 10 px down on screen.
fn pull(h: &mut H) {
    let p = mesh_point(h, 3, 3);
    h.hover_at(p);
    h.run_steps(1);
    h.drag_at(p);
    h.run_steps(1);
    for k in 1..=5 {
        h.hover_at(p + vec2(3.0, 2.0) * k as f32);
        h.run_steps(1);
    }
    h.drop_at(p + vec2(15.0, 10.0));
    h.run_steps(2);
}

/// Scale from Warp's right-click menu.
fn pick_scale(h: &mut H) {
    open_menu(h);
    menu_row(h, "Scale").expect("Scale in the Warp menu").click();
    h.run_steps(4);
}

/// Moves the box `dx` document pixels right, as an arrow nudge does.
fn move_box(h: &mut H, dx: f64) {
    let session = &mut h.state_mut().ui.transform.as_mut().expect("the box is open").session;
    let before = *session.state();
    let mut moved = before;
    moved.quad = before.quad.map(|p| p + Vec2::new(dx, 0.0));
    moved.pivot = before.pivot + Vec2::new(dx, 0.0);
    session.apply(TransformEdit::Box(EditEvent::set(Mixed::Same(before), moved, "Move".into(), None)), 0.0);
    session.settle(0.0, false);
    h.run_steps(2);
}

fn points(warp: &Warp) -> Vec<[f64; 2]> {
    warp.to_mesh(1, 1).points
}

/// `warp`'s control points moved `dx` right.
fn shifted(warp: &Warp, dx: f64) -> Vec<[f64; 2]> {
    points(warp).iter().map(|p| [p[0] + dx, p[1]]).collect()
}

fn close(a: &[[f64; 2]], b: &[[f64; 2]]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(p, q)| (p[0] - q[0]).abs() < 1e-6 && (p[1] - q[1]).abs() < 1e-6)
}

fn step(h: &mut H, redo: bool) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, if redo { "edit.redo" } else { "edit.undo" }, json!({})).unwrap();
    h.run_steps(2);
}

/// The document's pixels, RGBA per pixel.
fn pixels(h: &H) -> Vec<[f32; 4]> {
    let doc = &h.state().session.active().expect("a document").doc;
    let image = photocraft_compose::render(doc, photocraft_geom::Rect::new(0, 0, 200, 150));
    (0..150).flat_map(|y| (0..200).map(move |x| (x, y))).map(|(x, y)| image.get(x, y)).collect()
}

#[test]
fn scale_picked_in_the_warp_menu_leaves_warp_for_the_box_and_keeps_the_warp() {
    let mut h = warping();
    pull(&mut h);
    let before = session_warp(&h).expect("Warp is open");
    pick_scale(&mut h);
    let t = h.state().ui.transform.as_ref().expect("the transform stays open");
    assert_eq!(t.session.current_mode(), TransformMode::Scale, "the session is in Scale mode");
    assert_eq!(t.session.phase(), TransformPhase::Box, "the box is back, not the warp grid");
    assert_eq!(held(&h), Some(before), "the warp is held, as the reference keeps it");
}

#[test]
fn a_held_warp_moves_with_the_box_and_the_commit_applies_both() {
    // The warp alone, applied in Warp mode.
    let mut warped = warping();
    pull(&mut warped);
    crate::transform_tool::commit(warped.state_mut());
    warped.run_steps(2);
    // The same warp held under Scale and moved 20 px right with the box.
    let mut h = warping();
    pull(&mut h);
    let before = session_warp(&h).expect("Warp is open");
    pick_scale(&mut h);
    move_box(&mut h, 20.0);
    assert!(close(&points(&held(&h).expect("the warp is held")), &shifted(&before, 20.0)), "the held warp moves with the box");
    crate::transform_tool::commit(h.state_mut());
    h.run_steps(2);
    assert!(h.state().ui.transform.is_none(), "the session closed: {}", h.state().ui.status);
    let (a, b) = (pixels(&warped), pixels(&h));
    let at = |x: usize, y: usize| y * 200 + x;
    for y in 0..150 {
        for x in 0..180 {
            let (p, q) = (a[at(x, y)], b[at(x + 20, y)]);
            assert!((0..4).all(|c| (p[c] - q[c]).abs() < 0.02), "({x}, {y}): the warp moved 20 px, {p:?} vs {q:?}");
        }
    }
    // And the warp is in the result: the blue block is bent, not only moved.
    let bent = (0..150)
        .flat_map(|y| (0..200).map(move |x| (x, y)))
        .filter(|&(x, y)| (b[at(x, y)][2] > 0.5) != ((70..110).contains(&x) && (30..70).contains(&y)))
        .count();
    assert!(bent > 20, "the commit applies the warp too ({bent} px differ from the block only moved)");
}

#[test]
fn warp_mode_goes_on_with_the_held_warp_and_undo_and_redo_keep_the_hold() {
    let mut h = warping();
    pull(&mut h);
    let before = session_warp(&h).expect("Warp is open");
    pick_scale(&mut h);
    move_box(&mut h, 20.0);
    let ctx = h.ctx.clone();
    crate::transform_tool::enter_warp(h.state_mut(), &ctx).unwrap();
    h.run_steps(2);
    let resumed = session_warp(&h).expect("Warp mode is back");
    assert!(close(&points(&resumed), &shifted(&before, 20.0)), "Warp mode goes on with the warp where the box took it");
    assert!(held(&h).is_none(), "nothing is held in Warp mode");
    // Undo Warp mode's return: the box with the warp held again; Redo: Warp mode again.
    step(&mut h, false);
    assert!(session_warp(&h).is_none() && held(&h).is_some(), "Undo of Warp mode's return holds the warp again");
    step(&mut h, true);
    assert_eq!(session_warp(&h).as_ref().map(points), Some(points(&resumed)), "Redo goes on in Warp mode");
    assert!(held(&h).is_none());
    // Back past Warp mode's return, the move and the hold: Warp mode with the warp as it was; Redo holds it again.
    step(&mut h, false);
    step(&mut h, false);
    step(&mut h, false);
    assert_eq!(session_warp(&h), Some(before.clone()), "Undo of the hold brings Warp mode back with its warp");
    assert!(held(&h).is_none());
    step(&mut h, true);
    assert!(session_warp(&h).is_none(), "Redo of the hold leaves Warp mode again");
    assert_eq!(held(&h), Some(before), "and holds the warp again");
}

#[test]
fn a_flat_warp_is_not_held() {
    let mut h = warping();
    pick_scale(&mut h);
    assert!(h.state().ui.transform.as_ref().is_some_and(|t| t.session.phase() == TransformPhase::Box), "the box is back");
    assert!(held(&h).is_none(), "an untouched grid is no warp");
}

#[test]
fn a_degenerate_box_refuses_the_held_warp_instead_of_dropping_the_distortion() {
    let mut h = warping();
    pull(&mut h);
    pick_scale(&mut h);
    let steps = h.state().session.active().expect("a document").history.past_len();
    // A Distort corner on the line through its two neighbours: the box has no map to carry the warp through.
    let session = &mut h.state_mut().ui.transform.as_mut().expect("the box is open").session;
    let before = *session.state();
    let mut flat = before;
    flat.quad[2] = before.quad[1].midpoint(before.quad[3]);
    session.apply(TransformEdit::Box(EditEvent::set(Mixed::Same(before), flat, "Distort".into(), None)), 0.0);
    session.settle(0.0, false);
    h.run_steps(2);
    assert!(held(&h).is_none(), "the box carries the warp nowhere");
    crate::transform_tool::commit(h.state_mut());
    h.run_steps(2);
    assert!(h.state().ui.transform.is_some(), "the box stays open");
    assert!(h.state().ui.status_error, "the commit is refused with a message");
    assert_eq!(h.state().session.active().expect("a document").history.past_len(), steps, "nothing was applied");
}
