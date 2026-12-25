//! #27208: with Warp open on an embedded smart object, the right-click menu is the placement menu of its box, opening
//! upward from the pointer: Place applies the warp as the options bar's check mark does, Cancel closes the session.
//! Other layers keep the Warp menu.

use egui::accesskit::Role;
use egui::{Modifiers, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::document_display::active_view;
use crate::canvas_tool_menu::tests::{menu_row, right_click};

type H = Harness<'static, Box<PhotocraftApp>>;

/// The placement menu's rows, top to bottom, as measured.
const ROWS: [&str; 20] = [
    "Place",
    "Cancel",
    "Scale",
    "Rotate",
    "Skew",
    "Perspective",
    "Distort",
    "Rotate Object",
    "Rotate 180°",
    "Rotate 90° Clockwise",
    "Rotate 90° Counter Clockwise",
    "Warp",
    "Split Warp Horizontally",
    "Split Warp Vertically",
    "Split Warp Crosswise",
    "Remove Warp Split",
    "Convert Warp Anchor Point",
    "Toggle Guides",
    "Flip Horizontal",
    "Flip Vertical",
];

/// A 400 × 300 document with a filled 100 × 80 block (`smart`: converted to an embedded smart object) and Warp open on
/// it, in a window tall enough for the whole menu above or below the pointer.
fn warping(smart: bool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 100, "height": 80})).unwrap();
    app.run("edit.fill", json!({"color": "#c03020"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    if smart {
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    }
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.transform.warp", json!({})).unwrap();
    app.sync_views();
    let mut h = Harness::builder().with_size(vec2(1400.0, 1400.0)).with_context(app.ctx().clone()).build_ui_state(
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
    assert!(h.state().ui.transform.as_ref().is_some_and(|t| t.session.warp().is_some()), "Warp is open");
    h
}

/// The screen point of the warp mesh's control point at `(column, row)`.
fn mesh_point(h: &H, column: usize, row: usize) -> Pos2 {
    let warp = h.state().ui.transform.as_ref().and_then(|t| t.session.warp()).expect("Warp is open");
    active_view(h.state()).expect("a view").to_screen(warp.mesh.point(column, row))
}

/// Pulls the grid's top left corner up and to the left.
fn pull(h: &mut H) {
    let p = mesh_point(h, 0, 0);
    h.hover_at(p);
    h.run_steps(1);
    h.drag_at(p);
    h.run_steps(1);
    for k in 1..=5 {
        h.hover_at(p - vec2(4.0, 3.0) * k as f32);
        h.run_steps(1);
    }
    h.drop_at(p - vec2(20.0, 15.0));
    h.run_steps(2);
    assert_ne!(mesh_point(h, 0, 0), p, "the drag bends the grid");
}

/// Right-clicks the middle of the grid, away from its points, and returns where.
fn open_menu(h: &mut H) -> Pos2 {
    let at = mesh_point(h, 0, 0).lerp(mesh_point(h, 3, 3), 0.5);
    right_click(h, at, Modifiers::NONE);
    h.run_steps(2);
    at
}

fn pick(h: &mut H, label: &str) {
    menu_row(h, label).unwrap_or_else(|| panic!("{label} in the Warp menu")).click();
    h.run_steps(4);
}

/// Runs until the session and its commit job are over.
fn settle(h: &mut H) {
    for _ in 0..20 {
        if h.state().ui.transform.is_none() && h.state().transform_preview.is_none() {
            return;
        }
        h.run_steps(2);
    }
    panic!("the session stays open: {}", h.state().ui.status);
}

fn menu_rect(h: &H) -> egui::Rect {
    h.query_all_by_role(Role::Menu).next().expect("a right click on the grid opens a menu").rect()
}

fn history(h: &H) -> (usize, Option<String>) {
    let history = &h.state().session.active().expect("a document").history;
    (history.past_len(), history.undo_label().map(str::to_owned))
}

fn pixels(h: &H) -> Vec<[f32; 4]> {
    let doc = &h.state().session.active().expect("a document").doc;
    let image = photocraft_compose::render(doc, photocraft_geom::Rect::new(0, 0, 400, 300));
    (0..300).flat_map(|y| (0..400).map(move |x| (x, y))).map(|(x, y)| image.get(x, y)).collect()
}

#[test]
fn a_smart_objects_warp_menu_lists_the_placement_rows_and_opens_upward() {
    let mut h = warping(true);
    let at = open_menu(&mut h);
    let mut rows: Vec<(String, f32, bool)> = h
        .query_all_by_role(Role::MenuItem)
        .chain(h.query_all_by_role(Role::MenuItemCheckBox))
        .chain(h.query_all_by_role(Role::MenuItemRadio))
        .map(|n| (n.accesskit_node().label().unwrap_or_default(), n.rect().top(), n.accesskit_node().is_disabled()))
        .collect();
    rows.sort_by(|a, b| a.1.total_cmp(&b.1));
    let labels: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(labels, ROWS, "the box's rows, without the app's two");
    let greyed = |label: &str| rows.iter().any(|r| r.0 == label && r.2);
    for label in ["Place", "Cancel", "Split Warp Horizontally", "Split Warp Vertically", "Split Warp Crosswise"] {
        assert!(!greyed(label), "{label} is enabled");
    }
    for label in ["Remove Warp Split", "Convert Warp Anchor Point", "Rotate Object"] {
        assert!(greyed(label), "{label} is greyed");
    }
    let menu = menu_rect(&h);
    assert!((menu.left() - at.x).abs() <= 2.0, "the menu's left edge is at the pointer: {menu:?} {at:?}");
    assert!((menu.bottom() - at.y).abs() <= 2.0, "the menu's bottom edge is at the pointer: {menu:?} {at:?}");
}

#[test]
fn place_applies_the_warp_as_the_check_mark_does() {
    let mut h = warping(true);
    let (before, flat) = (history(&h).0, pixels(&h));
    pull(&mut h);
    open_menu(&mut h);
    pick(&mut h, "Place");
    settle(&mut h);
    let mut checked = warping(true);
    pull(&mut checked);
    // What the options bar's check mark calls.
    crate::transform_tool::apply_box(checked.state_mut());
    settle(&mut checked);
    assert_eq!(history(&h).0, before + 1, "Place adds one step");
    assert_eq!(history(&h), history(&checked), "the same step as the check mark's");
    assert!(pixels(&h) != flat, "the warp is applied");
    assert!(pixels(&h) == pixels(&checked), "with the check mark's result");
}

#[test]
fn cancel_closes_the_session_without_a_step() {
    let mut h = warping(true);
    let (before, flat) = (history(&h), pixels(&h));
    pull(&mut h);
    open_menu(&mut h);
    pick(&mut h, "Cancel");
    settle(&mut h);
    assert_eq!(history(&h), before, "Cancel adds no step");
    assert!(pixels(&h) == flat, "and leaves the layer as it was");
}

#[test]
fn a_pixel_layers_warp_menu_still_opens_downward_without_place() {
    let mut h = warping(false);
    let at = open_menu(&mut h);
    assert!(menu_row(&h, "Free Transform").is_some(), "a pixel layer keeps the Warp menu's first row");
    assert!(menu_row(&h, "Place").is_none() && menu_row(&h, "Cancel").is_none(), "and has no Place or Cancel");
    let menu = menu_rect(&h);
    assert!((menu.top() - at.y).abs() <= 2.0, "the menu's top edge is at the pointer: {menu:?} {at:?}");
}
