//! #31629: the Pinch dialog shows a grid of 16 cells bent by the current Amount, through the filter's own mapping:
//! straight at 0, bent inward for positive amounts and outward for negative ones. A screen reader reads it as a picture,
//! it takes no focus, and the other filter dialogs don't show it.

use egui::accesskit::{Action, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Map, Value, json};

use crate::dialogs::filter_dialog::rows::distortion_grid::{GridLines, SIDE, pinch_source, polylines};
use crate::{PhotocraftApp, Services, filter_dialog};

const PINCH: &str = "filter.distort.pinch";
const NAME: &str = "Pinch preview";

/// The grid at `amount`: 17 lines down and 17 across, alternating, from the left and the top.
fn grid(amount: f32) -> Vec<Vec<(f32, f32)>> {
    polylines(GridLines::Cells(16), |u, v| pinch_source(u, v, amount))
}

/// Where the point `i` of 64 of the straight grid line `line` is before Pinch moves it.
fn straight(line: usize, i: usize) -> (f32, f32) {
    let at = -1.0 + 2.0 * (line / 2) as f32 / 16.0;
    let along = -1.0 + 2.0 * i as f32 / 64.0;
    if line.is_multiple_of(2) { (at, along) } else { (along, at) }
}

#[test]
fn the_grid_has_16_cells_and_is_straight_at_zero() {
    let lines = grid(0.0);
    assert_eq!(lines.len(), 34, "17 lines down and 17 across");
    for (n, line) in lines.iter().enumerate() {
        for (i, &(x, y)) in line.iter().enumerate() {
            let (sx, sy) = straight(n, i);
            assert!((x - sx).abs() < 1e-5 && (y - sy).abs() < 1e-5, "line {n} point {i}: {x},{y} for {sx},{sy}");
        }
    }
}

#[test]
fn positive_amounts_bend_the_lines_inward_and_negative_ones_outward() {
    // The line down at x = 0.5, halfway along it, at the height of the centre.
    let middle = |amount: f32| grid(amount)[24][32];
    assert_eq!(straight(24, 32), (0.5, 0.0));
    for amount in [25.0, 50.0, 100.0] {
        let (inward, outward) = (middle(amount), middle(-amount));
        assert!(inward.0 < 0.5 - 0.01, "{amount}: {inward:?} is pulled toward the centre");
        assert!(outward.0 > 0.5 + 0.01, "{amount}: {outward:?} is pushed toward the edge");
        assert!(inward.1.abs() < 1e-4 && outward.1.abs() < 1e-4, "the centre row stays level");
    }
    assert!(middle(100.0).0 < middle(50.0).0, "a larger amount bends further");
    // The corners lie outside the ellipse and stay.
    let corner = grid(100.0)[0][0];
    assert!((corner.0 + 1.0).abs() < 1e-5 && (corner.1 + 1.0).abs() < 1e-5, "{corner:?}");
}

#[test]
fn the_grid_is_where_the_filter_reads_the_straight_grid_from() {
    for amount in [-100.0, -40.0, 60.0, 100.0] {
        for (n, line) in grid(amount).iter().enumerate() {
            for (i, &(x, y)) in line.iter().enumerate() {
                let (rx, ry) = photocraft_algo::pinch_source(x, y, amount).unwrap_or((x, y));
                let (sx, sy) = straight(n, i);
                assert!((rx - sx).abs() < 1e-3 && (ry - sy).abs() < 1e-3, "{amount}: line {n} point {i} reads {rx},{ry}, not {sx},{sy}");
            }
        }
    }
}

#[test]
fn an_absurd_mapping_leaves_the_points_in_place() {
    let lines = polylines(GridLines::Cells(2), |_, _| (f32::NAN, f32::INFINITY));
    assert_eq!(lines[0][0], (-1.0, -1.0));
    let flat = polylines(GridLines::Cells(2), |_, _| (0.0, 0.0));
    assert!(flat.iter().flatten().all(|(x, y)| x.is_finite() && y.is_finite()));
    assert_eq!(polylines(GridLines::Cells(0), |u, v| (u, v)).len(), 4, "at least one cell");
}

fn harness(command: &str, smart: bool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    if smart {
        filter_dialog::open_smart_edit(&mut app, command, &Map::new(), Value::Null).unwrap();
    } else {
        filter_dialog::open(&mut app, command).unwrap();
    }
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

#[test]
fn the_pinch_dialog_shows_the_grid_as_a_picture_without_focus() {
    for smart in [false, true] {
        let h = harness(PINCH, smart);
        let grid = h.get_by_role_and_label(Role::Image, NAME);
        let rect = grid.rect();
        assert!((rect.width() - SIDE).abs() < 1.0 && (rect.height() - SIDE).abs() < 1.0, "smart {smart}: {rect:?}");
        assert!(!grid.accesskit_node().data().supports_action(Action::Focus), "smart {smart}: the grid takes no focus");
    }
}

#[test]
fn other_distortion_dialogs_show_no_grid() {
    for command in ["filter.distort.twirl", "filter.distort.spherize", "filter.distort.zigZag"] {
        let h = harness(command, false);
        assert!(h.query_by_role_and_label(Role::Image, NAME).is_none(), "{command}");
    }
}
