//! #32473: the ZigZag dialog shows a small line drawing of the ripples, through the filter's own mapping: 16 cells for
//! Pond Ripples and Out From Center, two crossing lines Around Center, straight at Amount 0 or Ridges 0. A screen
//! reader reads it as a picture and it takes no focus.

use egui::accesskit::{Action, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_algo::ZigZagStyle;
use photocraft_geom::Rect;
use serde_json::{Map, Value, json};

use crate::dialogs::filter_dialog::rows::distortion_grid::{
    GridLines, SIDE, inside_square, polylines_moved, zigzag_bounds, zigzag_lines, zigzag_moved, zigzag_style, zigzag_values,
};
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
    assert_eq!(lines(bounds, 0.0, 5.0, ZigZagStyle::PondRipples)[0][0], (-1.0, -1.0), "the first line starts at the top left corner");
}

#[test]
fn the_lines_are_straight_at_amount_0_or_ridges_0_and_bend_otherwise() {
    let bounds = Rect::new(0, 0, 600, 400);
    for style in STYLES {
        assert_eq!(most_moved(bounds, 100.0, 0.0, style), 0.0, "{style:?} at Ridges 0");
        assert_eq!(most_moved(bounds, 0.0, 5.0, style), 0.0, "{style:?} at Amount 0");
        // Against the straight lines themselves, not another drawing at Amount 0.
        assert_eq!(lines(bounds, 0.0, 5.0, style), polylines_moved(zigzag_lines(style), |u, v| (u, v)), "{style:?} at Amount 0 is the straight grid");
        for amount in [10.0, -10.0, 100.0] {
            assert!(most_moved(bounds, amount, 5.0, style) > 0.005, "{style:?} at Amount {amount}");
        }
        assert!(most_moved(bounds, 100.0, 20.0, style) > most_moved(bounds, 10.0, 5.0, style), "{style:?}: more bends more");
    }
}

#[test]
fn the_lines_are_where_the_filter_shows_them_while_the_ripples_are_gentle() {
    // Around Center turns each point back by its own angle, which is exact at any amount; the other two styles are
    // exact to within the ripple's change over its own push, small at a low amount. The filter works on pixel
    // positions, half a sample off the sample centres it is given, so the check goes through them as the drawing does.
    for bounds in [Rect::new(10, 20, 1010, 1020), Rect::new(10, 20, 1210, 1020)] {
        let (rx, ry) = (bounds.width() as f32 / 2.0, bounds.height() as f32 / 2.0);
        let (cx, cy) = (bounds.x0 as f32 + rx, bounds.y0 as f32 + ry);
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
                    let (rx_, ry_) = source(cx + x * rx + 0.5, cy + y * ry + 0.5);
                    let (u, v) = ((rx_ - 0.5 - cx) / rx, (ry_ - 0.5 - cy) / ry);
                    assert!((u - sx).abs() < tolerance && (v - sy).abs() < tolerance, "{bounds:?} {style:?} {amount}: {x},{y} reads {u},{v}, not {sx},{sy}");
                }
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
    // Around Center turns by an angle, the same on any size: point by point, and its centre stays put.
    let turn = |side| lines(Rect::new(0, 0, side, side), 20.0, 5.0, ZigZagStyle::AroundCenter);
    for side in [16, 300] {
        for (a, b) in turn(side).iter().flatten().zip(turn(3000).iter().flatten()) {
            assert!((a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3, "{side} and 3000: {a:?} {b:?}");
        }
        assert!(turn(side)[0].contains(&(0.0, 0.0)), "{side}: the centre stays at the centre");
    }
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

/// A stretch of a line beyond the square's edge is left out, not drawn along the edge; what lies inside is unchanged.
#[test]
fn lines_are_cut_at_the_edge_of_the_square() {
    let close = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4;
    let cut = inside_square(vec![vec![(0.5, 0.0), (1.2, 0.1), (1.2, 0.3), (0.5, 0.4)], vec![(-0.5, 0.5), (0.5, -0.5)], vec![(2.0, 2.0), (3.0, 3.0)]]);
    assert_eq!(cut.len(), 3, "{cut:?}");
    assert!(cut[0].len() == 2 && close(cut[0][0], (0.5, 0.0)) && close(cut[0][1], (1.0, 0.1 * 0.5 / 0.7)), "out at the edge: {cut:?}");
    assert!(cut[1].len() == 2 && close(cut[1][0], (1.0, 0.3 + 0.1 * 0.2 / 0.7)) && close(cut[1][1], (0.5, 0.4)), "back in: {cut:?}");
    assert_eq!(cut[2], vec![(-0.5, 0.5), (0.5, -0.5)], "a line inside stays as it is");
    // The outer grid lines lie on the edge and stay.
    assert_eq!(inside_square(vec![vec![(1.0, -1.0), (1.0, 1.0)]]), vec![vec![(1.0, -1.0), (1.0, 1.0)]]);
}

/// On a Smart Object ZigZag ripples the canvas, as the engine renders it, not the object's own bounds.
#[test]
fn on_a_smart_object_the_drawing_uses_the_canvas() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "background": "transparent"})).unwrap();
    app.run("select.rect", json!({"x": 8, "y": 8, "width": 16, "height": 16})).unwrap();
    app.run("edit.fill", json!({"color": "#336699"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    assert_eq!(zigzag_bounds(&mut app), Rect::new(0, 0, 64, 48));
    // A selection does not change it: the engine ignores the selection for a smart filter.
    app.run("select.rect", json!({"x": 4, "y": 6, "width": 20, "height": 10})).unwrap();
    assert_eq!(zigzag_bounds(&mut app), Rect::new(0, 0, 64, 48));
}

/// With an alpha channel targeted on a Smart Object the filter edits the channel over the selection's bounds, else the
/// canvas, as on any other layer.
#[test]
fn on_a_smart_object_with_a_channel_targeted_the_drawing_uses_the_selection() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "background": "transparent"})).unwrap();
    app.run("select.rect", json!({"x": 8, "y": 8, "width": 16, "height": 16})).unwrap();
    app.run("edit.fill", json!({"color": "#336699"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run("channel.new", json!({"name": "Depth Map", "fill": "black"})).unwrap();
    assert_eq!(zigzag_bounds(&mut app), Rect::new(0, 0, 64, 48));
    app.run("select.rect", json!({"x": 4, "y": 6, "width": 20, "height": 10})).unwrap();
    assert_eq!(zigzag_bounds(&mut app), Rect::new(4, 6, 24, 16));
}

/// The dialog of a saved ZigZag smart filter draws over the canvas, whatever the selection or the targeted channel: its
/// one drawing row stays where the new-filter dialog puts it, and the dialog shows it once.
#[test]
fn a_saved_smart_filter_dialog_keeps_its_one_drawing_row_over_the_canvas() {
    use crate::dialogs::filter_dialog::rows::distortion_grid::{ZIGZAG_GRID, over_canvas};
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "background": "transparent"})).unwrap();
    app.run("select.rect", json!({"x": 8, "y": 8, "width": 16, "height": 16})).unwrap();
    app.run("edit.fill", json!({"color": "#336699"})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run("channel.new", json!({"name": "Depth Map", "fill": "black"})).unwrap();
    // The selection is smaller than the canvas, and the new filter's drawing follows it.
    assert_eq!(zigzag_bounds(&mut app), Rect::new(8, 8, 24, 24));
    let spec = photocraft_engine::commands::find(ZIGZAG).unwrap();
    let mut rows = filter_dialog::params(&mut app, ZIGZAG, spec.params);
    let keys = |rows: &[craft::ui::patterns::form_dialogs::Param]| rows.iter().map(|p| p.key.clone()).collect::<Vec<_>>();
    let before = keys(&rows);
    over_canvas(&app, &mut rows);
    assert_eq!(keys(&rows), before, "the row is replaced in place");
    assert_eq!(before.iter().filter(|k| k.as_str() == ZIGZAG_GRID).count(), 1);
    filter_dialog::open_smart_edit(&mut app, ZIGZAG, &Map::new(), Value::Null).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h.get_by_role_and_label(Role::Image, NAME);
}

/// The drawing reads Amount and Ridges as the command does: a fraction is the whole number the fields show.
#[test]
fn the_values_are_read_as_the_command_reads_them() {
    assert_eq!(zigzag_values(None, None), (10.0, 5.0));
    assert_eq!(zigzag_values(Some(f64::NAN), Some(f64::INFINITY)), (10.0, 5.0));
    assert_eq!(zigzag_values(Some(12.4), Some(0.4)), (12.0, 0.0));
    assert_eq!(zigzag_values(Some(-12.6), Some(2.5)), (-13.0, 2.0));
    // Ridges 0 (here from 0.4) draws straight lines, as the filter leaves the picture unchanged.
    let bounds = Rect::new(0, 0, 600, 400);
    let (amount, ridges) = zigzag_values(Some(30.0), Some(0.4));
    assert_eq!(most_moved(bounds, amount, ridges, ZigZagStyle::PondRipples), 0.0);
}
