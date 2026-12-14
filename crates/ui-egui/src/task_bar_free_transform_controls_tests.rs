//! The Free Transform bar's members and place as the reference application has them (#16756): the flips are icon
//! buttons after the two rotate icons, there is no More menu, and the bar hangs from the box's start edge.

use egui::accesskit::Role;
use egui::{Rect, pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// A 400 x 300 document with a red 100 x 60 block on its own layer, its box open in Free Transform at 100 %.
fn open_box(center: [f64; 2]) -> AppHarness {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for (command, params) in [
        ("file.new", json!({"width": 400, "height": 300})),
        ("layer.new.layer", json!({})),
        ("select.rect", json!({"x": 100, "y": 100, "width": 100, "height": 60})),
        ("edit.fill", json!({"color": "#ff0000"})),
        ("select.deselect", json!({})),
    ] {
        app.run(command, params).unwrap();
    }
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.tool = Tool::Move;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1000.0, 700.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    let view = &mut h.state_mut().ui.views[0];
    view.zoom = 1.0;
    view.center = center;
    view.clear_pending();
    h.run_steps(2);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(6);
    h
}

fn bar_rect(h: &AppHarness) -> Rect {
    let [x0, y0, x1, y1] = crate::transform_task_bar::shown_rect(h.state(), &h.ctx).expect("the Free Transform bar shows");
    Rect::from_min_max(pos2(x0, y0), pos2(x1, y1))
}

/// The open box's bounds on screen.
fn box_rect(h: &AppHarness) -> Rect {
    let view = crate::canvas::testing::view(h.state()).expect("the canvas has shown its view");
    Rect::from_points(&h.state().ui.transform.as_ref().unwrap().session.quad().map(|p| view.to_screen(p)))
}

/// The bar's button named `label`.
fn button(h: &AppHarness, label: &str) -> Rect {
    let bar = bar_rect(h);
    h.query_all_by_role_and_label(Role::Button, label)
        .map(|node| node.rect())
        .find(|rect| bar.contains(rect.center()))
        .unwrap_or_else(|| panic!("{label} in the bar"))
}

#[test]
fn the_free_transform_bar_shows_icon_flips_and_no_more_menu() {
    let h = open_box([200.0, 150.0]);
    let bar = bar_rect(&h);
    let order = ["Rotate 90° Counter Clockwise", "Rotate 90° Clockwise", "Flip Horizontal", "Flip Vertical", "Cancel", "Done"];
    let rects = order.map(|label| button(&h, label));
    for (pair, labels) in rects.windows(2).zip(order.windows(2)) {
        assert!(pair[0].center().x < pair[1].center().x, "{} comes before {}", labels[0], labels[1]);
    }
    let rotate = rects[1];
    for (flip, label) in rects[2..4].iter().zip(&order[2..4]) {
        assert!((flip.width() - rotate.width()).abs() <= 1.0, "{label} is an icon button like the rotate ones: {flip:?} vs {rotate:?}");
    }
    assert!(!h.query_all_by_label("More options").any(|node| bar.contains(node.rect().center())), "the Free Transform bar has no More menu");
    assert!(h.query_by_label("Move bar").is_some(), "the bar can still be moved by its grip");
}

#[test]
fn the_free_transform_bar_hangs_from_the_box_start_edge_inside_the_canvas() {
    let mut h = open_box([200.0, 150.0]);
    for rotated in [false, true] {
        if rotated {
            h.get_by_label("Rotate 90° Clockwise").click();
            h.run_steps(6);
        }
        let (bar, anchor) = (bar_rect(&h), box_rect(&h));
        assert!(bar.top() > anchor.bottom(), "the bar hangs below the box: {bar:?} {anchor:?}");
        assert!(bar.left() < anchor.left(), "the bar starts a little before the box: {bar:?} {anchor:?}");
        assert!(anchor.left() - bar.left() < bar.right() - anchor.right(), "the bar lines up with the box's start edge, not its centre: {bar:?} {anchor:?}");
    }

    // A box at the canvas's left edge: the bar stays inside the canvas instead of hanging past it.
    let mut h = open_box([200.0, 150.0]);
    let width = f64::from(crate::canvas::testing::view(h.state()).unwrap().rect.width());
    let view = &mut h.state_mut().ui.views[0];
    view.center = [100.0 + width / 2.0, 150.0];
    view.clear_pending();
    h.run_steps(6);
    let view = crate::canvas::testing::view(h.state()).unwrap();
    let (bar, anchor) = (bar_rect(&h), box_rect(&h));
    assert!(anchor.left() - view.rect.left() < 4.0, "the fixture's box sits at the canvas's left edge: {anchor:?} {:?}", view.rect);
    assert!(bar.left() >= view.rect.left(), "{bar:?} inside {:?}", view.rect);
}
