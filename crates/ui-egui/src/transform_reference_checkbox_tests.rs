//! Free Transform's Show Reference Point check box sits unlabelled right before the 3×3 reference-point grid, which is
//! greyed while the box is off (#20017).

use egui::Modifiers;
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const CHECK: &str = "Show Reference Point";
const GRID: &str = "Reference point";
/// The reference measurement's window width, in points: one layer's warp switch used to push the check box out of it.
const WIDTH: f32 = 1440.0;

/// A document with `layers` filled pixel layers, all selected, and Free Transform open on them.
fn free_transform(layers: usize) -> AppHarness {
    let mut h = Harness::builder().with_size(egui::vec2(WIDTH, 900.0)).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        let mut ids = Vec::new();
        for i in 0..layers {
            let id = app.run("layer.new.layer", json!({"name": format!("Layer {}", i + 1)})).unwrap()["layer"].as_u64().unwrap();
            let x = 40 + 120 * i;
            app.run("select.rect", json!({"x": x, "y": 60, "width": 80, "height": 60})).unwrap();
            app.run("edit.fill", json!({"color": "#3070c0"})).unwrap();
            app.run("select.deselect", json!({})).unwrap();
            ids.push(id);
        }
        for (i, id) in ids.iter().enumerate() {
            let params = if i == 0 { json!({"layer": id}) } else { json!({"layer": id, "mode": "add"}) };
            app.run("layer.select", params).unwrap();
        }
        app
    });
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.transform.is_some(), "Free Transform is open on {layers} layer(s)");
    h
}

fn check_rect(h: &AppHarness) -> egui::Rect {
    h.get_by_role_and_label(Role::CheckBox, CHECK).rect()
}

fn grid_rect(h: &AppHarness) -> egui::Rect {
    h.get_by_role_and_label(Role::RadioGroup, GRID).rect()
}

fn grid_disabled(h: &AppHarness) -> bool {
    h.get_by_role_and_label(Role::RadioGroup, GRID).accesskit_node().is_disabled()
}

/// The rects of the nodes labelled `label` in the options bar's row, the row of the check box `check`.
fn in_bar(h: &AppHarness, check: egui::Rect, label: &str) -> Vec<egui::Rect> {
    let band = check.expand2(egui::vec2(0.0, 12.0)).y_range();
    h.query_all_by_label(label).map(|node| node.rect()).filter(|rect| band.contains(rect.center().y)).collect()
}

fn checked(h: &AppHarness) -> bool {
    h.get_by_role_and_label(Role::CheckBox, CHECK).accesskit_node().toggled() == Some(Toggled::True)
}

fn click_check(h: &mut AppHarness) {
    let at = check_rect(h).center();
    // The framework's sweepable checkbox sees the press and release on separate frames.
    crate::layers_panel_nodes::click(h, at, Modifiers::NONE);
    h.run_steps(4);
}

#[test]
fn the_check_box_stands_unlabelled_right_before_the_grid_and_stays_in_view() {
    for layers in [1, 2] {
        let h = free_transform(layers);
        let check = check_rect(&h);
        let grid = grid_rect(&h);
        let x = in_bar(&h, check, "X position").into_iter().next().expect("the bar shows X");
        assert!(check.right() <= grid.left(), "{layers} layer(s): the check box {check:?} comes before the grid {grid:?}");
        assert!(grid.right() <= x.left(), "{layers} layer(s): the grid {grid:?} comes before X {x:?}");
        // No label text between the box and the grid: the gap is narrower than the box itself.
        assert!(grid.left() - check.right() < check.width(), "{layers} layer(s): no label between the check box {check:?} and the grid {grid:?}");
        for other in ["Width", "Angle", "Interpolation"] {
            let rects = in_bar(&h, check, other);
            assert!(!rects.is_empty(), "{layers} layer(s): the bar shows {other}");
            for rect in rects {
                assert!(rect.left() >= grid.right(), "{layers} layer(s): {other} {rect:?} follows the grid {grid:?}");
            }
        }
        assert!(check.left() >= 0.0 && check.right() <= WIDTH, "{layers} layer(s): the check box {check:?} is in view in a {WIDTH} pt window");
        assert!(!checked(&h), "{layers} layer(s): off by default");
    }
}

#[test]
fn the_grid_is_greyed_while_the_check_box_is_off() {
    let mut h = free_transform(1);
    assert!(!checked(&h) && grid_disabled(&h), "off by default, the grid greyed");
    click_check(&mut h);
    assert!(checked(&h), "the click turns the check box on");
    assert!(!grid_disabled(&h), "the grid is enabled while the check box is on");
    assert!(h.state().session.prefs().tools.show_reference_point, "the Tools preference follows the check box");
    assert!(h.state().ui.transform.as_ref().unwrap().session.reference_point(), "the box shows its reference point");
    click_check(&mut h);
    assert!(!checked(&h) && grid_disabled(&h), "turned off, the grid is greyed again");
    assert!(!h.state().session.prefs().tools.show_reference_point, "the Tools preference follows the check box off");
}
