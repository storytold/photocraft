//! #19590: a right-click on the corner where the rulers meet opens no menu, while a right-click on either ruler still
//! opens the units menu; the pointer over both rulers and the corner is the plain arrow. A double-click on the corner
//! still puts the zero point back at the document's origin.

use craft::behavior::{Cursor, CursorIcon};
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

/// Presses at `spot` and drags to the middle of the canvas, with `modifiers` held, and holds there for a few passes.
fn drag_out(h: &mut AppHarness, spot: Spot, modifiers: Modifiers) {
    let start = at(h, spot);
    let end = testing::view(h.state()).expect("the canvas showed").rect.center();
    h.hover_at(start);
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: start, button: PointerButton::Primary, pressed: true, modifiers });
    h.run_steps(1);
    for step in 1..=4 {
        h.event(egui::Event::PointerMoved(start + (end - start) * (step as f32 / 4.0)));
        h.run_steps(1);
    }
    h.run_steps(3);
}

fn release(h: &mut AppHarness, modifiers: Modifiers) {
    let end = testing::view(h.state()).expect("the canvas showed").rect.center();
    h.event(egui::Event::PointerButton { pos: end, button: PointerButton::Primary, pressed: false, modifiers });
    h.run_steps(3);
}

fn pointer(h: &AppHarness) -> egui::CursorIcon {
    h.output().platform_output.cursor_icon
}

#[test]
fn a_guide_dragged_out_of_a_ruler_shows_the_double_arrow_across_it_under_every_tool() {
    for tool in [Tool::Move, Tool::Brush, Tool::RectMarquee, Tool::Type, Tool::Hand] {
        for (spot, across) in [(Spot::Top, egui::CursorIcon::ResizeVertical), (Spot::Left, egui::CursorIcon::ResizeHorizontal)] {
            let mut h = harness();
            h.state_mut().ui.tool = tool;
            h.run_steps(2);
            drag_out(&mut h, spot, Modifiers::NONE);
            assert_eq!(pointer(&h), across, "{tool:?}: a guide dragged from the {spot:?} ruler");
            release(&mut h, Modifiers::NONE);
        }
    }
}

#[test]
fn alt_turns_the_pointer_of_a_guide_dragged_out_of_a_ruler() {
    let mut h = harness();
    drag_out(&mut h, Spot::Top, Modifiers::ALT);
    assert_eq!(pointer(&h), egui::CursorIcon::ResizeHorizontal, "Alt turns the horizontal guide, and its pointer");
}

#[test]
fn the_zero_point_dragged_out_of_the_corner_shows_the_crosshair_until_it_is_dropped() {
    let crosshair = Some(Cursor::System(CursorIcon::Crosshair));
    let mut h = harness();
    h.state_mut().ui.tool = Tool::Hand;
    h.run_steps(2);
    let centre = testing::view(h.state()).expect("the canvas showed").rect.center();
    h.event(egui::Event::PointerMoved(centre));
    h.run_steps(2);
    let over_canvas = craft::ui::runtime::cursor::current(&h.ctx);
    assert_ne!(over_canvas, crosshair, "the Hand tool has its own pointer over the canvas");
    drag_out(&mut h, Spot::Corner, Modifiers::NONE);
    assert_eq!(craft::ui::runtime::cursor::current(&h.ctx), crosshair, "the zero point drag");
    release(&mut h, Modifiers::NONE);
    h.run_steps(2);
    assert_eq!(craft::ui::runtime::cursor::current(&h.ctx), over_canvas, "dropped, the pointer is the canvas's again");
}

#[test]
fn a_corner_drag_commits_the_zero_point_after_multiple_passes() {
    let mut h = harness();
    let view = testing::view(h.state()).expect("the canvas showed");
    let expected = view.to_doc(view.rect.center());
    let states = h.state().session.active().unwrap().history.entries().len();
    drag_out(&mut h, Spot::Corner, Modifiers::NONE);
    assert_eq!(h.state().session.active().unwrap().doc.ruler_origin, [0.0, 0.0], "the drag is only a preview before release");
    release(&mut h, Modifiers::NONE);
    let state = h.state().session.active().unwrap();
    let [x, y] = state.doc.ruler_origin;
    assert!((x - expected.x).abs() < 0.01 && (y - expected.y).abs() < 0.01, "the zero point lands at the release: {x}, {y}");
    assert_eq!(state.history.entries().len(), states, "the zero point is a view change without a history step");
}
