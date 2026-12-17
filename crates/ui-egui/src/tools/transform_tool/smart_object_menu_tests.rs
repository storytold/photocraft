//! #16732: Free Transform on an embedded smart object shows the placement menu: Place and Cancel on top, the measured
//! groups and greyed rows, opening upward from the pointer. Place applies as one "Free Transform" step, Cancel cancels;
//! other layer kinds keep their menu.

use egui::accesskit::Role;
use egui::{Modifiers, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::to_screen;
use crate::canvas_tool_menu::tests::{menu_row, right_click};

type H = Harness<'static, Box<PhotocraftApp>>;

/// The measured placement menu, a group per slice.
const GROUPS: &[&[&str]] = &[
    &["Place", "Cancel"],
    &["Scale", "Rotate", "Skew", "Perspective", "Distort"],
    &["Rotate Object"],
    &["Rotate 180°", "Rotate 90° Clockwise", "Rotate 90° Counter Clockwise"],
    &["Warp", "Split Warp Horizontally", "Split Warp Vertically", "Split Warp Crosswise", "Remove Warp Split"],
    &["Convert Warp Anchor Point"],
    &["Toggle Guides"],
    &["Flip Horizontal", "Flip Vertical"],
];

/// Greyed in box mode, as measured, top to bottom.
const GREYED: [&str; 7] = [
    "Rotate Object",
    "Split Warp Horizontally",
    "Split Warp Vertically",
    "Split Warp Crosswise",
    "Remove Warp Split",
    "Convert Warp Anchor Point",
    "Toggle Guides",
];

/// The rectangle's middle, in document pixels.
const MIDDLE: [f64; 2] = [150.0, 140.0];

/// A 400 × 300 document with a rectangle (`smart`: converted to an embedded smart object) and its Free Transform box
/// open, in a window tall enough for the whole menu above the pointer.
fn boxed(smart: bool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("shape.create", json!({"kind": "rect", "rect": [100, 100, 100, 80], "fill": "#ff0000"})).unwrap();
    if smart {
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    }
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.freeTransform", json!({})).unwrap();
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
    assert!(h.state().ui.transform.is_some(), "Free Transform opens a box");
    h
}

/// Right-clicks the rectangle's middle and returns where.
fn open_menu(h: &mut H) -> Pos2 {
    let at = to_screen(h.state(), MIDDLE);
    right_click(h, at, Modifiers::NONE);
    h.run_steps(2);
    at
}

fn pick(h: &mut H, label: &str) {
    menu_row(h, label).unwrap_or_else(|| panic!("{label} in the box menu")).click();
    h.run_steps(4);
}

/// Every row of the open menu as (label, top edge, greyed), top to bottom.
fn rows(h: &H) -> Vec<(String, f32, bool)> {
    let mut rows: Vec<_> = h
        .query_all_by_role(Role::MenuItem)
        .chain(h.query_all_by_role(Role::MenuItemCheckBox))
        .chain(h.query_all_by_role(Role::MenuItemRadio))
        .map(|n| (n.accesskit_node().label().unwrap_or_default(), n.rect().top(), n.accesskit_node().is_disabled()))
        .collect();
    rows.sort_by(|a, b| a.1.total_cmp(&b.1));
    rows
}

/// The labels, split into groups where a separator widens the gap between two rows.
fn groups(rows: &[(String, f32, bool)]) -> Vec<Vec<String>> {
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

fn menu_rect(h: &H) -> egui::Rect {
    h.query_all_by_role(Role::Menu).next().expect("a right click on the box opens a menu").rect()
}

fn past_len(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

#[test]
fn a_smart_objects_box_menu_lists_the_placement_rows_and_opens_upward() {
    let mut h = boxed(true);
    let at = open_menu(&mut h);
    let rows = rows(&h);
    let expected: Vec<Vec<String>> = GROUPS.iter().map(|g| g.iter().map(|l| l.to_string()).collect()).collect();
    assert_eq!(groups(&rows), expected, "entries, order and separators");
    let greyed: Vec<String> = rows.iter().filter(|r| r.2).map(|r| r.0.clone()).collect();
    assert_eq!(greyed, GREYED, "greyed in box mode");
    let menu = menu_rect(&h);
    assert!((menu.left() - at.x).abs() <= 2.0, "the menu's left edge is at the pointer: {menu:?} {at:?}");
    assert!((menu.bottom() - at.y).abs() <= 2.0, "the menu's bottom edge is at the pointer: {menu:?} {at:?}");
}

#[test]
fn place_applies_as_one_free_transform_step() {
    let mut h = boxed(true);
    let before = past_len(&h);
    open_menu(&mut h);
    pick(&mut h, "Rotate 180°");
    assert!(h.state().ui.transform.is_some(), "Rotate 180° keeps the box open");
    open_menu(&mut h);
    pick(&mut h, "Place");
    for _ in 0..20 {
        if h.state().ui.transform.is_none() && h.state().transform_preview.is_none() {
            break;
        }
        h.run_steps(2);
    }
    assert!(h.state().ui.transform.is_none(), "Place closes the box");
    assert_eq!(past_len(&h), before + 1, "Place adds one step");
    assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("Free Transform"));
}

#[test]
fn cancel_cancels_the_session() {
    let mut h = boxed(true);
    let before = past_len(&h);
    open_menu(&mut h);
    pick(&mut h, "Rotate 180°");
    open_menu(&mut h);
    pick(&mut h, "Cancel");
    assert!(h.state().ui.transform.is_none(), "Cancel closes the box");
    assert_eq!(past_len(&h), before, "Cancel adds no step");
}

#[test]
fn another_layer_kind_keeps_the_mode_menu_opening_downward() {
    let mut h = boxed(false);
    let at = open_menu(&mut h);
    // A shape layer's box names its first row Free Transform Path.
    assert!(menu_row(&h, "Free Transform Path").is_some(), "a shape layer keeps the mode menu's first row");
    assert!(menu_row(&h, "Place").is_none() && menu_row(&h, "Cancel").is_none(), "and has no Place or Cancel");
    let menu = menu_rect(&h);
    assert!((menu.top() - at.y).abs() <= 2.0, "the menu's top edge is at the pointer: {menu:?} {at:?}");
}
