//! #16728: the Free Transform box's right-click menu lists the reference menu's entries in its order and groups, greys
//! the measured ones (Content-Aware Scale and Puppet Warp among them, which cannot be chosen while the box is open) and
//! checks none, in any mode.

use craft::behavior::geometry::TransformMode;
use egui::accesskit::{Role, Toggled};
use egui::{Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::to_screen;
use crate::canvas_tool_menu::tests::{harness, menu_row, right_click};

type H = Harness<'static, Box<PhotocraftApp>>;

/// The measured menu of a pixel layer's box, a group per slice.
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

/// Greyed in box mode, as measured.
const GREYED: [&str; 9] = [
    "Split Warp Horizontally",
    "Split Warp Vertically",
    "Split Warp Crosswise",
    "Remove Warp Split",
    "Convert Warp Anchor Point",
    "Toggle Guides",
    "Content-Aware Scale",
    "Puppet Warp",
    "Rotate Object",
];

/// A 64 × 48 document with a filled pixel layer (`typed`: a type layer) and its Free Transform box open, in a window
/// tall enough for the whole menu.
fn boxed(typed: bool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    if typed {
        app.run("type.create", json!({"x": 8, "y": 30, "text": "ABCD", "size": 20})).unwrap();
    } else {
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("edit.fill", json!({"color": "#c03020"})).unwrap();
    }
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.freeTransform", json!({})).unwrap();
    app.sync_views();
    let mut h = Harness::builder().with_size(vec2(1400.0, 1200.0)).with_context(app.ctx().clone()).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            let ctx = ui.ctx().clone();
            if !ctx.fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        Box::new(app),
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::default());
    h.run_steps(4);
    h
}

fn open_menu(h: &mut H) {
    let at = to_screen(h.state(), [32.0, 24.0]);
    right_click(h, at, Modifiers::NONE);
    h.run_steps(2);
}

fn pick(h: &mut H, label: &str) {
    menu_row(h, label).unwrap_or_else(|| panic!("{label} in the box menu")).click();
    h.run_steps(4);
}

/// One row of the open menu: its label, top edge, whether it is greyed and whether it is checked.
type Row = (String, f32, bool, bool);

/// Every row of the open menu, top to bottom.
fn rows(h: &H) -> Vec<Row> {
    let mut rows: Vec<Row> = h
        .query_all_by_role(Role::MenuItem)
        .chain(h.query_all_by_role(Role::MenuItemCheckBox))
        .chain(h.query_all_by_role(Role::MenuItemRadio))
        .map(|n| {
            let node = n.accesskit_node();
            (node.label().unwrap_or_default(), n.rect().top(), node.is_disabled(), node.toggled() == Some(Toggled::True))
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

fn expected() -> Vec<Vec<String>> {
    GROUPS.iter().map(|g| g.iter().map(|l| l.to_string()).collect()).collect()
}

fn greyed(rows: &[Row]) -> Vec<String> {
    rows.iter().filter(|r| r.2).map(|r| r.0.clone()).collect()
}

fn checked(rows: &[Row]) -> Vec<String> {
    rows.iter().filter(|r| r.3).map(|r| r.0.clone()).collect()
}

#[test]
fn free_transform_box_lists_puppet_warp_disabled() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#c03020"})).unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.freeTransform", json!({})).unwrap();

    let mut h = harness(app);
    let at = to_screen(h.state(), [32.0, 24.0]);
    right_click(&mut h, at, Modifiers::NONE);
    h.run_steps(2);

    assert!(menu_row(&h, "Puppet Warp").expect("Puppet Warp in the box menu").accesskit_node().is_disabled());
    assert!(!menu_row(&h, "Warp").expect("Warp in the box menu").accesskit_node().is_disabled());
    assert!(h.state().ui.transform.is_some(), "opening the menu leaves the transform box open");
}

#[test]
fn a_pixel_layers_box_menu_lists_the_measured_entries_greys_nine_and_checks_none() {
    let mut h = boxed(false);
    open_menu(&mut h);
    let rows = rows(&h);
    assert_eq!(groups(&rows), expected(), "entries, order and separators");
    assert_eq!(greyed(&rows), GREYED, "greyed in box mode");
    assert!(checked(&rows).is_empty(), "nothing is checked right after opening: {:?}", checked(&rows));
    assert!(h.state().ui.transform.is_some(), "opening the menu leaves the transform box open");
}

#[test]
fn rotate_90_clockwise_and_skew_keep_the_menu_and_check_nothing() {
    let mut h = boxed(false);
    open_menu(&mut h);
    pick(&mut h, "Rotate 90° Clockwise");
    let t = h.state().ui.transform.as_ref().expect("the box stays open after a rotate step");
    assert!(t.session.state().angle().abs() > 1.0, "Rotate 90° Clockwise turns the box");
    open_menu(&mut h);
    let turned = rows(&h);
    assert_eq!(groups(&turned), expected(), "after Rotate 90° Clockwise");
    assert_eq!(greyed(&turned), GREYED, "after Rotate 90° Clockwise");
    assert!(checked(&turned).is_empty(), "nothing is checked after Rotate 90° Clockwise");

    pick(&mut h, "Skew");
    let t = h.state().ui.transform.as_ref().expect("the box stays open after choosing Skew");
    assert_eq!(t.session.current_mode(), TransformMode::Skew, "Skew switches the box's mode");
    open_menu(&mut h);
    let skewing = rows(&h);
    assert_eq!(groups(&skewing), expected(), "after Skew");
    assert_eq!(greyed(&skewing), GREYED, "after Skew");
    assert!(checked(&skewing).is_empty(), "nothing is checked in Skew mode: {:?}", checked(&skewing));
}

#[test]
fn a_type_layers_box_menu_also_greys_distort_and_perspective() {
    let mut h = boxed(true);
    open_menu(&mut h);
    let greyed = greyed(&rows(&h));
    for label in GREYED.iter().chain(&["Distort", "Perspective"]) {
        assert!(greyed.iter().any(|g| g == label), "{label} is greyed on a type layer: {greyed:?}");
    }
    assert!(!greyed.iter().any(|g| g == "Skew"), "Skew stays enabled on a type layer");
}
