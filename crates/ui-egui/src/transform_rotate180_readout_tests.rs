//! #19623: after two Rotate 90° clicks the same way in Free Transform, the options bar reads W -100 %, H -100 % at
//! angle 0 (not 180 at 100 %), as the reference application does; the box itself is the same half turn. One click
//! reads 90 or -90 and a third -90 or 90 at 100 %, and Flip Vertical reads H -100 % at 0, as before.

use egui::accesskit::Role;
use egui::{Rect, pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// A 500 x 400 document with a red 300 x 200 block at 100,100 on its own layer, the options bar above the canvas
/// at 100 %, Free Transform open on the block.
fn open_box() -> AppHarness {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for (command, params) in [
        ("file.new", json!({"width": 500, "height": 400, "background": "white"})),
        ("layer.new.layer", json!({})),
        ("select.rect", json!({"x": 100, "y": 100, "width": 300, "height": 200})),
        ("edit.fill", json!({"contents": "color", "color": "#ff0000"})),
        ("select.deselect", json!({})),
    ] {
        app.run(command, params).unwrap();
    }
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.tool = Tool::Move;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(2400.0, 900.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.horizontal(|ui| crate::panels::options_bar(app, ui));
                crate::canvas::testing::document_area(app, ui);
            });
        },
        app,
    );
    h.run_steps(4);
    let view = &mut h.state_mut().ui.views[0];
    view.zoom = 1.0;
    view.center = [250.0, 200.0];
    view.clear_pending();
    h.run_steps(2);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(6);
    h
}

/// Clicks the task bar's button named `label`.
fn click(h: &mut AppHarness, label: &str) {
    let [x0, y0, x1, y1] = crate::transform_task_bar::shown_rect(h.state(), &h.ctx).expect("the Free Transform bar shows");
    let bar = Rect::from_min_max(pos2(x0, y0), pos2(x1, y1));
    h.query_all_by_label(label).find(|node| bar.contains(node.rect().center())).unwrap_or_else(|| panic!("{label} in the task bar")).click();
    h.run_steps(6);
}

/// The number the options bar's field `label` shows.
fn shown(h: &AppHarness, label: &str) -> f64 {
    let node =
        h.query_all_by_label(label).find(|n| !matches!(n.accesskit_node().role(), Role::Label | Role::Button)).unwrap_or_else(|| panic!("the {label} field"));
    let node = node.accesskit_node();
    if let Some(value) = node.numeric_value() {
        return value;
    }
    let text = node.value().unwrap_or_else(|| panic!("the {label} field shows a value"));
    let number: String = text.chars().filter(|c| c.is_ascii_digit() || matches!(c, '-' | '−' | '.' | ',')).collect();
    number.replace('−', "-").replace(',', ".").parse().unwrap_or_else(|_| panic!("{label} reads a number: {text}"))
}

/// W, H and the angle as the options bar shows them.
fn readout(h: &AppHarness) -> [f64; 3] {
    [shown(h, "Width"), shown(h, "Height"), shown(h, "Angle")]
}

fn reads(h: &AppHarness, want: [f64; 3], what: &str) {
    let got = readout(h);
    assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 0.05), "{what}: the bar reads {got:?}, not {want:?}");
}

/// The open box's corners, rounded to hundredths of a pixel.
fn quad(h: &AppHarness) -> [[i64; 2]; 4] {
    let t = h.state().ui.transform.as_ref().expect("the box stays open");
    t.session.quad().map(|p| [(p.x * 100.0).round() as i64, (p.y * 100.0).round() as i64])
}

#[test]
fn two_quarter_turns_either_way_read_both_sides_mirrored_at_zero() {
    for (label, sign) in [("Rotate 90° Clockwise", 1.0), ("Rotate 90° Counter Clockwise", -1.0)] {
        let mut h = open_box();
        let start = quad(&h);
        click(&mut h, label);
        reads(&h, [100.0, 100.0, sign * 90.0], "one click");
        click(&mut h, label);
        reads(&h, [-100.0, -100.0, 0.0], "two clicks");
        // The box is the half turn about the centre: the layer's top-left corner is at the bottom right.
        let [_, _, opposite, _] = start;
        assert_eq!(quad(&h)[0], opposite, "{label} twice: the box is still a half turn");
        click(&mut h, label);
        reads(&h, [100.0, 100.0, -sign * 90.0], "three clicks");
    }
}

#[test]
fn flip_vertical_keeps_its_mirrored_height_at_zero() {
    let mut h = open_box();
    click(&mut h, "Flip Vertical");
    reads(&h, [100.0, -100.0, 0.0], "Flip Vertical");
}
