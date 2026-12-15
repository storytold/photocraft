//! #19590: a right-click on the corner where the rulers meet opens no menu, while a right-click on either ruler still
//! opens the units menu; the pointer over both rulers and the corner is the plain arrow. A double-click on the corner
//! still puts the zero point back at the document's origin.

use egui::{Modifiers, PointerButton, Pos2, pos2, vec2};
use egui_kittest::kittest::Queryable as _;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

type AppHarness = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

/// The real canvas on a 1000 × 800 document at 100 % with the Move tool, rulers on.
fn harness() -> AppHarness {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 800})).unwrap();
    app.sync_views();
    app.ui.extras.rulers = true;
    app.ui.tool = Tool::Move;
    let mut h = egui_kittest::Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1000.0, 700.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            egui::CentralPanel::default().show(ui, |ui| testing::document_area(app, ui));
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    let v = &mut h.state_mut().ui.views[0];
    (v.zoom, v.center) = (1.0, [500.0, 400.0]);
    v.clear_pending();
    h.run_steps(2);
    h
}

/// Where the pointer goes: the corner, a point on the top ruler or a point on the left ruler.
#[derive(Clone, Copy, Debug)]
enum Spot {
    Corner,
    Top,
    Left,
}

fn at(h: &AppHarness, spot: Spot) -> Pos2 {
    let rect = testing::view(h.state()).expect("the canvas showed").rect;
    match spot {
        Spot::Corner => pos2(rect.left() - 4.0, rect.top() - 4.0),
        Spot::Top => pos2(rect.center().x, rect.top() - 4.0),
        Spot::Left => pos2(rect.left() - 4.0, rect.center().y),
    }
}

fn hover(h: &mut AppHarness, spot: Spot) -> egui::CursorIcon {
    let p = at(h, spot);
    h.event(egui::Event::PointerMoved(p));
    h.run_steps(2);
    h.output().platform_output.cursor_icon
}

fn click(h: &mut AppHarness, spot: Spot, button: PointerButton) {
    let p = at(h, spot);
    h.hover_at(p);
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: p, button, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: p, button, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);
}

/// Whether the rulers' units menu shows (its first row).
fn units_menu_open(h: &AppHarness) -> bool {
    h.query_all_by_label("Pixels").next().is_some()
}

#[test]
fn a_right_click_on_the_corner_opens_no_menu() {
    let mut h = harness();
    click(&mut h, Spot::Corner, PointerButton::Secondary);
    assert!(!units_menu_open(&h), "the corner offers no units menu");
    assert!(h.query_all_by_label("Reset Zero Point").next().is_none(), "nor Reset Zero Point");
}

#[test]
fn a_right_click_on_either_ruler_still_opens_the_units_menu() {
    for spot in [Spot::Top, Spot::Left] {
        let mut h = harness();
        click(&mut h, spot, PointerButton::Secondary);
        assert!(units_menu_open(&h), "the {spot:?} ruler opens the units menu");
    }
}

#[test]
fn the_pointer_over_the_rulers_and_the_corner_is_the_arrow() {
    let mut h = harness();
    for spot in [Spot::Top, Spot::Left, Spot::Corner] {
        assert_eq!(hover(&mut h, spot), egui::CursorIcon::Default, "the arrow over the {spot:?}");
    }
}

#[test]
fn a_double_click_on_the_corner_still_resets_the_zero_point() {
    let mut h = harness();
    h.state_mut().run("view.setRulerOrigin", json!({"x": 120, "y": 80})).unwrap();
    h.run_steps(2);
    assert_eq!(h.state().session.active().unwrap().doc.ruler_origin, [120.0, 80.0]);
    let p = at(&h, Spot::Corner);
    h.hover_at(p);
    h.run_steps(1);
    for _ in 0..2 {
        h.event(egui::Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
        h.run_steps(1);
        h.event(egui::Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(2);
    assert_eq!(h.state().session.active().unwrap().doc.ruler_origin, [0.0, 0.0], "the double-click resets the zero point");
}
