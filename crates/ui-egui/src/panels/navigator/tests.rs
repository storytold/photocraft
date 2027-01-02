//! The Navigator panel on the whole app: its zoom row shows the canvas's eased camera, and its buttons
//! follow General › Animated Zoom.

use craft::ui::canvas::easing_view;
use egui::accesskit::Role;
use egui::{pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::document_display::{CanvasHost, active_view, shown_camera};

/// The app with a 200 × 100 document at 100 % and the Navigator shown, in 60 fps steps.
fn whole_app(animated_zoom: bool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(vec2(1280.0, 800.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut session = photocraft_engine::Session::new();
        session.edit_prefs(|p| p.general.auto_show_home_screen = false);
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, crate::Services::default());
        app.use_en_us_number_region();
        app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
        app.run("prefs.set", json!({"values": {"general.animatedZoom": animated_zoom}})).unwrap();
        crate::panel_docking::show_panel(&mut app, "navigator", Some(true)).unwrap();
        app.sync_views();
        app
    });
    // The harness sets egui's animation time to zero, which turns the framework's motion off; the ease needs it on.
    h.ctx.all_styles_mut(|style| style.animation_time = egui::Style::default().animation_time);
    h.run_steps(6);
    let view = &mut h.state_mut().ui.views[0];
    view.clear_pending();
    view.zoom = 1.0;
    view.center = [100.0, 50.0];
    h.run_steps(4);
    h
}

/// The percentages the fields named Zoom show.
// PLAN: assumes the Navigator's zoom field and the status bar's carry the accessible name "Zoom" and show the
// percentage as their value (the framework's `NavigatorZoomRow` words are not in this tree).
fn percents(h: &Harness<'static, Box<PhotocraftApp>>) -> Vec<f32> {
    h.get_all_by_label("Zoom")
        .filter_map(|node| node.accesskit_node().value())
        .filter_map(|value| value.trim().trim_end_matches('%').trim().parse::<f32>().ok())
        .collect()
}

/// One held press must continue after the canvas redraws and feeds the zoom back to the Navigator.
#[test]
fn navigator_zoom_slider_follows_a_held_drag_with_animated_zoom_on_or_off() {
    for animated_zoom in [true, false] {
        let mut h = whole_app(animated_zoom);
        let track = h.get_by_role_and_label(Role::Slider, "Zoom").rect();
        let on_track = |fraction: f32| pos2(track.left() + fraction * track.width(), track.center().y);
        let start = on_track(0.18);
        h.hover_at(start);
        h.run_steps(1);
        h.drag_at(start);
        h.run_steps(1);

        let mut last = None;
        for fraction in [0.39, 0.55, 0.71] {
            h.hover_at(on_track(fraction));
            h.run_steps(2);

            let app = h.state();
            let view = &app.ui.views[0];
            let (shown, _) = shown_camera(app.ctx(), CanvasHost::primary(app, 0), view, app.canvas_ppp());
            assert!(
                (shown - view.zoom).abs() <= view.zoom * 1e-5,
                "displayed zoom {shown} must follow the slider target {} during the drag (Animated Zoom: {animated_zoom})",
                view.zoom,
            );
            assert!(
                easing_view(app.ctx(), CanvasHost::primary(app, 0).canvas_id()).is_none(),
                "no zoom ease may run during the drag, or the slider reads an eased zoom (Animated Zoom: {animated_zoom})",
            );
            if let Some(last) = last {
                assert!(view.zoom > last, "one held drag must keep changing zoom: {last} -> {} (Animated Zoom: {animated_zoom})", view.zoom);
            }
            last = Some(view.zoom);
        }
        h.drop_at(on_track(0.71));
        h.run_steps(3);
        assert_eq!(Some(h.state().ui.views[0].zoom), last, "release keeps the last zoom");
    }
}

#[test]
fn navigator_preview_press_freezes_an_easing_camera_before_dragging() {
    let mut h = whole_app(true);
    let camera = |h: &Harness<'static, Box<PhotocraftApp>>| {
        let app = h.state();
        shown_camera(&h.ctx, CanvasHost::primary(app, 0), &app.ui.views[0], app.canvas_ppp())
    };
    let view = &mut h.state_mut().ui.views[0];
    view.request_zoom_jump();
    view.zoom = 8.0;
    h.run_steps(3);

    let preview = h
        .get_all_by_label("Navigator")
        .map(|node| node.rect())
        .filter(|rect| rect.width() >= 40.0 && rect.height() >= 40.0)
        .min_by(|a, b| a.area().total_cmp(&b.area()))
        .expect("the Navigator preview is shown");
    // The camera starts at the document centre, so this presses the proxy without recentering.
    let start = preview.center();
    h.hover_at(start);
    h.run_steps(2);
    let view = &mut h.state_mut().ui.views[0];
    view.request_zoom_animation(true);
    view.zoom = 16.0;
    assert!(
        (0..30).any(|_| {
            h.run_steps(1);
            let app = h.state();
            let displayed = active_view(app).unwrap();
            let ppp = app.canvas_ppp();
            let stored = (displayed.zoom * f64::from(ppp)) as f32;
            (8.05..15.95).contains(&camera(&h).0) && displayed.zoom != craft::behavior::CanvasView::points_per_unit(f64::from(stored), ppp)
        }),
        "press the proxy at an intermediate zoom that changes when stored in View"
    );

    let (before_zoom, before_center) = camera(&h);
    h.drag_at(start);
    h.run_steps(2);
    let frozen = h.state().ui.views[0].zoom;
    assert!(frozen >= before_zoom - before_zoom * 1e-5 && frozen < 16.0, "the proxy press should keep an intermediate displayed zoom: {frozen}");
    let (press_zoom, press_center) = camera(&h);
    assert!((press_zoom - frozen).abs() <= frozen * 1e-5, "the press stops the displayed zoom");
    assert!(press_center.iter().zip(before_center).all(|(actual, before)| (*actual - before).abs() < 0.25), "pressing the proxy should not recenter");
    h.run_steps(4);
    let (held_zoom, held_center) = camera(&h);
    assert!((held_zoom - press_zoom).abs() <= frozen * 1e-5);
    assert_eq!(held_center, press_center);

    let moved = start + vec2(20.0, 0.0);
    assert!(preview.contains(moved), "the drag stays inside the Navigator preview");
    h.hover_at(moved);
    h.run_steps(2);
    let (dragged_zoom, dragged_center) = camera(&h);
    assert!((dragged_zoom - frozen).abs() <= frozen * 1e-5, "dragging must not return to the old zoom");
    assert!(dragged_center[0] > held_center[0], "dragging must still pan the camera");
    h.drop_at(moved);
    h.run_steps(3);
    assert!((camera(&h).0 - frozen).abs() <= frozen * 1e-5);
}

/// The Navigator's zoom row follows the view the canvas shows: during the canvas's zoom ease that is the
/// eased camera, not the target zoom.
#[test]
fn navigator_viewport_follows_the_canvas_zoom_ease() {
    let mut h = whole_app(true);
    assert!(percents(&h).iter().any(|p| (p - 100.0).abs() < 0.5), "{:?}", percents(&h));
    let view = &mut h.state_mut().ui.views[0];
    view.request_zoom_animation(true);
    view.zoom = 2.0;
    // The ease's length belongs to the framework's motion settings: look at every frame for one between the start
    // and the target.
    let mut seen = Vec::new();
    let midway = (0..30).any(|_| {
        h.run_steps(1);
        let row = percents(&h);
        let between = row.iter().any(|p| *p > 100.5 && *p < 199.5);
        seen.push(row);
        between
    });
    assert!(midway, "the row shows the eased zoom while the canvas eases: {seen:?}");
    let arrived = (0..90).any(|_| {
        h.run_steps(1);
        percents(&h).iter().any(|p| (p - 200.0).abs() < 0.5)
    });
    assert!(arrived, "the ease reaches the target: {:?}", percents(&h));
    h.run_steps(5);
    assert!(percents(&h).iter().any(|p| (p - 200.0).abs() < 0.5), "and stays there: {:?}", percents(&h));
}

/// #22064: with Animated Zoom on, a percentage typed into the Navigator's zoom field zooms the canvas to it, and the
/// Navigator shows it.
#[test]
fn a_typed_zoom_takes_with_animated_zoom() {
    use egui::accesskit::Role;
    let mut h = whole_app(true);
    // The Navigator's field is the upper of exactly two zoom fields (the status bar's is at the bottom): with only
    // one there, typing into it would not test the Navigator.
    let fields = |h: &Harness<'static, Box<PhotocraftApp>>| {
        let mut fields: Vec<(egui::Rect, Option<String>)> = h
            .get_all_by_label("Zoom")
            .filter(|n| n.accesskit_node().role() == Role::SpinButton)
            .map(|n| (n.rect(), n.accesskit_node().value().map(|v| v.to_string())))
            .collect();
        assert_eq!(fields.len(), 2, "the Navigator's and the status bar's zoom fields: {fields:?}");
        fields.sort_by(|a, b| a.0.top().total_cmp(&b.0.top()));
        fields
    };
    let field = fields(&h)[0].0;
    h.hover_at(field.center());
    h.run_steps(1);
    h.drag_at(field.center());
    h.run_steps(1);
    h.drop_at(field.center());
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text("300".into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(60);
    let shown = {
        let app = h.state();
        shown_camera(&h.ctx, CanvasHost::primary(app, 0), &app.ui.views[0], app.canvas_ppp()).0
    };
    assert!((h.state().ui.views[0].zoom - 3.0).abs() < 1e-3, "the canvas zooms to the typed 300 %: {}", h.state().ui.views[0].zoom);
    assert!((shown - 3.0).abs() < 1e-3, "the displayed canvas reaches the typed 300 %: {shown}");
    let navigator = fields(&h)[0].1.clone();
    let navigator = navigator.as_deref().and_then(|v| v.trim().trim_end_matches('%').trim().parse::<f32>().ok());
    assert!(navigator.is_some_and(|p| (p - 300.0).abs() < 0.5), "the Navigator's own zoom field shows the typed 300 %: {navigator:?}");
}
