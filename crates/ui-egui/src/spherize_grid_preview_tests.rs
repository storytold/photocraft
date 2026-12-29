//! #32044: the Spherize dialog shows a grid of 16 cells bent by the current Amount and Mode, through the filter's own
//! mapping: straight at 0, Horizontal Only bends only the lines down, Vertical Only only the lines across. A screen
//! reader reads it as a picture and it takes no focus.

use egui::accesskit::{Action, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_algo::SpherizeMode;
use serde_json::{Map, Value, json};

use crate::dialogs::filter_dialog::rows::distortion_grid::{GridLines, SIDE, polylines, spherize_mode, spherize_source};
use crate::{PhotocraftApp, Services, filter_dialog};

const SPHERIZE: &str = "filter.distort.spherize";
const NAME: &str = "Spherize preview";
const MODES: [SpherizeMode; 3] = [SpherizeMode::Normal, SpherizeMode::HorizontalOnly, SpherizeMode::VerticalOnly];

/// The grid at `amount` in `mode`: 17 lines down and 17 across, alternating, from the left and the top.
fn grid(amount: f32, mode: SpherizeMode) -> Vec<Vec<(f32, f32)>> {
    polylines(GridLines::Cells(16), |u, v| spherize_source(u, v, amount, mode))
}

/// Where the point `i` of 64 of the straight grid line `line` is before Spherize moves it.
fn straight(line: usize, i: usize) -> (f32, f32) {
    let at = -1.0 + 2.0 * (line / 2) as f32 / 16.0;
    let along = -1.0 + 2.0 * i as f32 / 64.0;
    if line.is_multiple_of(2) { (at, along) } else { (along, at) }
}

/// How far the grid at `amount` in `mode` moves the lines down (even) and across (odd) at most.
fn moved(amount: f32, mode: SpherizeMode) -> (f32, f32) {
    let mut most = (0.0f32, 0.0f32);
    for (n, line) in grid(amount, mode).iter().enumerate() {
        for (i, &(x, y)) in line.iter().enumerate() {
            let (sx, sy) = straight(n, i);
            let off = (x - sx).abs().max((y - sy).abs());
            if n.is_multiple_of(2) { most.0 = most.0.max(off) } else { most.1 = most.1.max(off) }
        }
    }
    most
}

#[test]
fn the_grid_is_straight_at_zero_and_each_mode_bends_its_own_lines() {
    for mode in MODES {
        assert_eq!(grid(0.0, mode).len(), 34, "17 lines down and 17 across");
        let (down, across) = moved(0.0, mode);
        assert!(down < 1e-5 && across < 1e-5, "{mode:?} at 0: {down} {across}");
    }
    for amount in [100.0, -100.0, 40.0] {
        let (down, across) = moved(amount, SpherizeMode::Normal);
        assert!(down > 0.05 && across > 0.05, "Normal {amount} bends both: {down} {across}");
        let (down, across) = moved(amount, SpherizeMode::HorizontalOnly);
        assert!(down > 0.05 && across < 1e-5, "Horizontal Only {amount} bends only the lines down: {down} {across}");
        let (down, across) = moved(amount, SpherizeMode::VerticalOnly);
        assert!(down < 1e-5 && across > 0.05, "Vertical Only {amount} bends only the lines across: {down} {across}");
    }
}

#[test]
fn positive_amounts_push_the_lines_out_and_negative_ones_pull_them_in() {
    // The line down at x = 0.5, at the height of the centre.
    let middle = |amount: f32, mode| grid(amount, mode)[24][32];
    for mode in [SpherizeMode::Normal, SpherizeMode::HorizontalOnly] {
        assert!(middle(100.0, mode).0 > 0.5 + 0.01, "{mode:?}: {:?}", middle(100.0, mode));
        assert!(middle(-100.0, mode).0 < 0.5 - 0.01, "{mode:?}: {:?}", middle(-100.0, mode));
    }
    // At 100 Horizontal Only squeezes the columns toward the left and right edge: the outer cells get narrow.
    let line = |n: usize| grid(100.0, SpherizeMode::HorizontalOnly)[n][32].0;
    assert!(line(32) - line(30) < 0.5 * (line(18) - line(16)), "{} {} {} {}", line(30), line(32), line(16), line(18));
}

#[test]
fn the_grid_is_where_the_filter_reads_the_straight_grid_from() {
    for mode in MODES {
        for amount in [-100.0, -40.0, 60.0, 100.0] {
            for (n, line) in grid(amount, mode).iter().enumerate() {
                for (i, &(x, y)) in line.iter().enumerate() {
                    let (rx, ry) = photocraft_algo::spherize_source(x, y, amount, mode).unwrap_or((x, y));
                    let (sx, sy) = straight(n, i);
                    let off = (rx - sx).abs().max((ry - sy).abs());
                    assert!(off < 2e-3, "{mode:?} {amount}: line {n} point {i} reads {rx},{ry}, not {sx},{sy}");
                }
            }
        }
    }
}

#[test]
fn the_mode_is_read_as_the_command_reads_it() {
    assert_eq!(spherize_mode(Some("horizontalOnly")), SpherizeMode::HorizontalOnly);
    assert_eq!(spherize_mode(Some("verticalOnly")), SpherizeMode::VerticalOnly);
    for other in [Some("normal"), Some("bogus"), None] {
        assert_eq!(spherize_mode(other), SpherizeMode::Normal);
    }
}

fn harness(smart: bool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    if smart {
        filter_dialog::open_smart_edit(&mut app, SPHERIZE, &Map::new(), Value::Null).unwrap();
    } else {
        filter_dialog::open(&mut app, SPHERIZE).unwrap();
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
fn the_spherize_dialog_shows_the_grid_as_a_picture_without_focus() {
    for smart in [false, true] {
        let h = harness(smart);
        let grid = h.get_by_role_and_label(Role::Image, NAME);
        let rect = grid.rect();
        assert!((rect.width() - SIDE).abs() < 1.0 && (rect.height() - SIDE).abs() < 1.0, "smart {smart}: {rect:?}");
        assert!(!grid.accesskit_node().data().supports_action(Action::Focus), "smart {smart}: the grid takes no focus");
    }
}
