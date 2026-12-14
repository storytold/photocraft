//! #12493: a right-click over the warp grid opens the transform menu in its Warp form, not the Move tool's layer
//! picker: the measured entries in their order and groups, greyed as measured with no warp point picked (plus Toggle
//! Guides, which has no command yet, and the rotations and flips, which the session takes only outside Warp), Remove
//! Warp Split enabled with a point on a split line picked, and a box mode picked there running as Edit › Transform's.

use craft::behavior::geometry::TransformMode;
use egui::accesskit::Role;
use egui::{Modifiers, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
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

/// A 200 × 150 document with a filled pixel layer, the Move tool, and Warp open on the layer with a 3 × 3 grid, in a
/// window tall enough for the whole menu.
fn warping() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 150})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#c03020"})).unwrap();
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

#[test]
fn scale_picked_in_the_warp_menu_runs_edit_transform_scale() {
    let mut h = warping();
    let before = h.state().ui.transform.as_ref().and_then(|t| t.session.warp()).map(|w| w.warp.clone());
    open_menu(&mut h);
    menu_row(&h, "Scale").expect("Scale in the Warp menu").click();
    h.run_steps(4);
    let t = h.state().ui.transform.as_ref().expect("the transform stays open");
    assert_eq!(t.session.current_mode(), TransformMode::Scale, "the session is in Scale mode");
    assert_eq!(t.session.warp().map(|w| w.warp.clone()), before, "the warp is kept, as Edit › Transform › Scale keeps it");
}
