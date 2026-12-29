//! #32473: the ZigZag dialog shows a small line drawing of the ripples, through the filter's own mapping: 16 cells for
//! Pond Ripples and Out From Center, two crossing lines Around Center, straight at Amount 0 or Ridges 0. A screen
//! reader reads it as a picture and it takes no focus.

use egui::accesskit::{Action, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_algo::ZigZagStyle;
use photocraft_geom::Rect;
use serde_json::{Map, Value, json};

use crate::dialogs::filter_dialog::rows::distortion_grid::{GridLines, SIDE, polylines_moved, zigzag_lines, zigzag_moved, zigzag_style};
use crate::{PhotocraftApp, Services, filter_dialog};

const ZIGZAG: &str = "filter.distort.zigZag";
const NAME: &str = "ZigZag preview";
const STYLES: [ZigZagStyle; 3] = [ZigZagStyle::PondRipples, ZigZagStyle::OutFromCenter, ZigZagStyle::AroundCenter];

/// The lines over `bounds` at the given values.
fn lines(bounds: Rect, amount: f32, ridges: f32, style: ZigZagStyle) -> Vec<Vec<(f32, f32)>> {
    polylines_moved(zigzag_lines(style), zigzag_moved(bounds, amount, ridges, style))
}

/// How far any point of the lines lies from where it was before the filter moved it.
fn most_moved(bounds: Rect, amount: f32, ridges: f32, style: ZigZagStyle) -> f32 {
    let straight = lines(bounds, 0.0, ridges, style);
    let bent = lines(bounds, amount, ridges, style);
    straight.iter().flatten().zip(bent.iter().flatten()).map(|(a, b)| (a.0 - b.0).abs().max((a.1 - b.1).abs())).fold(0.0, f32::max)
}

#[test]
fn around_center_shows_two_crossing_lines_and_the_others_16_cells() {
    assert_eq!(zigzag_lines(ZigZagStyle::AroundCenter), GridLines::Cross);
    for style in [ZigZagStyle::PondRipples, ZigZagStyle::OutFromCenter] {
        assert_eq!(zigzag_lines(style), GridLines::Cells(16));
    }
    let bounds = Rect::new(0, 0, 600, 400);
    let cross = lines(bounds, 0.0, 5.0, ZigZagStyle::AroundCenter);
    assert_eq!(cross.len(), 2);
    assert!(cross[0].iter().all(|&(x, _)| x == 0.0) && cross[1].iter().all(|&(_, y)| y == 0.0), "through the centre");
    assert_eq!(lines(bounds, 0.0, 5.0, ZigZagStyle::PondRipples).len(), 34, "17 lines down and 17 across");
}

#[test]
fn the_lines_are_straight_at_amount_0_or_ridges_0_and_bend_otherwise() {
    let bounds = Rect::new(0, 0, 600, 400);
    for style in STYLES {
        assert_eq!(most_moved(bounds, 100.0, 0.0, style), 0.0, "{style:?} at Ridges 0");
        assert_eq!(most_moved(bounds, 0.0, 5.0, style), 0.0, "{style:?} at Amount 0");
        for amount in [10.0, -10.0, 100.0] {
            assert!(most_moved(bounds, amount, 5.0, style) > 0.005, "{style:?} at Amount {amount}");
        }
        assert!(most_moved(bounds, 100.0, 20.0, style) > most_moved(bounds, 10.0, 5.0, style), "{style:?}: more bends more");
    }
}

#[test]
fn the_lines_are_where_the_filter_shows_them_while_the_ripples_are_gentle() {
    // Around Center turns each point back by its own angle, which is exact at any amount; the other two styles are
    // exact to within the ripple's change over its own push, small at a low amount.
    let bounds = Rect::new(10, 20, 1010, 1020);
    let (rx, ry, cx, cy) = (500.0, 500.0, 510.0, 520.0);
    for (style, amount, tolerance) in [
        (ZigZagStyle::AroundCenter, 100.0, 1e-4),
        (ZigZagStyle::AroundCenter, -40.0, 1e-4),
        (ZigZagStyle::PondRipples, 2.0, 2e-3),
        (ZigZagStyle::OutFromCenter, 2.0, 2e-3),
    ] {
        let source = photocraft_algo::zigzag_source(bounds, amount, 5.0, style).unwrap();
        let straight = lines(bounds, 0.0, 5.0, style);
        for (line, bent) in straight.iter().zip(lines(bounds, amount, 5.0, style)) {
            for (&(sx, sy), &(x, y)) in line.iter().zip(&bent) {
                let (rx_, ry_) = source(cx + x * rx, cy + y * ry);
                let (u, v) = ((rx_ - cx) / rx, (ry_ - cy) / ry);
                assert!((u - sx).abs() < tolerance && (v - sy).abs() < tolerance, "{style:?} {amount}: {x},{y} reads {u},{v}, not {sx},{sy}");
            }
        }
    }
}

#[test]
fn pond_ripples_and_out_from_center_push_by_pixels_so_a_small_area_bends_more() {
    for style in [ZigZagStyle::PondRipples, ZigZagStyle::OutFromCenter] {
        let small = most_moved(Rect::new(0, 0, 300, 300), 20.0, 5.0, style);
        let large = most_moved(Rect::new(0, 0, 3000, 3000), 20.0, 5.0, style);
        assert!(small > large, "{style:?}: {small} {large}");
    }
    // Around Center turns by an angle, the same on any size.
    let turn = |side| most_moved(Rect::new(0, 0, side, side), 20.0, 5.0, ZigZagStyle::AroundCenter);
    assert!((turn(300) - turn(3000)).abs() < 1e-3, "{} {}", turn(300), turn(3000));
}

#[test]
fn the_style_is_read_as_the_command_reads_it() {
    assert_eq!(zigzag_style(Some("aroundCenter")), ZigZagStyle::AroundCenter);
    assert_eq!(zigzag_style(Some("outFromCenter")), ZigZagStyle::OutFromCenter);
    for other in [Some("pondRipples"), Some("bogus"), None] {
        assert_eq!(zigzag_style(other), ZigZagStyle::PondRipples);
    }
}

fn harness(smart: bool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    if smart {
        filter_dialog::open_smart_edit(&mut app, ZIGZAG, &Map::new(), Value::Null).unwrap();
    } else {
        filter_dialog::open(&mut app, ZIGZAG).unwrap();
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
fn the_zigzag_dialog_shows_the_drawing_as_a_picture_without_focus() {
    for smart in [false, true] {
        let h = harness(smart);
        let grid = h.get_by_role_and_label(Role::Image, NAME);
        let rect = grid.rect();
        assert!((rect.width() - SIDE).abs() < 1.0 && (rect.height() - SIDE).abs() < 1.0, "smart {smart}: {rect:?}");
        assert!(!grid.accesskit_node().data().supports_action(Action::Focus), "smart {smart}: the drawing takes no focus");
    }
}
