//! The Navigator panel on the whole app: its zoom row shows the canvas's eased camera, and its buttons
//! follow General › Animated Zoom.

use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

/// The app with a 200 × 100 document at 100 % and the Navigator shown, in 60 fps steps.
fn whole_app(animated_zoom: bool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(vec2(1280.0, 800.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut session = photocraft_engine::Session::new();
        session.edit_prefs(|p| p.general.auto_show_home_screen = false);
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, crate::Services::default());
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
    h.run_steps(90);
    assert!(percents(&h).iter().any(|p| (p - 200.0).abs() < 0.5), "the ease ends on the target: {:?}", percents(&h));
}

/// #22013: with Animated Zoom on (the default), a drag on the Navigator's zoom slider zooms with the pointer.
/// Before, each drag step started a zoom ease, the panel read the canvas's barely moved camera back on the
/// next pass, and the drag fell back to where it started after its first step.
#[test]
fn a_zoom_slider_drag_follows_the_pointer_with_animated_zoom() {
    use egui::accesskit::Role;
    let mut h = whole_app(true);
    let slider = h.get_by_role_and_label(Role::Slider, "Zoom").rect();
    let from = slider.center();
    h.hover_at(from);
    h.run_steps(1);
    h.drag_at(from);
    h.run_steps(1);
    let mut zooms = vec![h.state().ui.views[0].zoom];
    for i in 1..=6 {
        h.hover_at(from + vec2(4.0 * i as f32, 0.0));
        h.run_steps(1);
        zooms.push(h.state().ui.views[0].zoom);
    }
    h.drop_at(from + vec2(24.0, 0.0));
    h.run_steps(30);
    assert!(zooms.windows(2).all(|w| w[1] > w[0]), "each step to the right zooms further in: {zooms:?}");
    assert!(h.state().ui.views[0].zoom >= zooms[zooms.len() - 1], "the drag's zoom stays after the release: {zooms:?}");
}

/// #22064: with Animated Zoom on, a percentage typed into the Navigator's zoom field zooms the canvas to it.
#[test]
fn a_typed_zoom_takes_with_animated_zoom() {
    use egui::accesskit::Role;
    let mut h = whole_app(true);
    // The Navigator's field: the upper of the two zoom fields (the status bar's is at the bottom).
    let field = h
        .get_all_by_label("Zoom")
        .filter(|n| n.accesskit_node().role() == Role::SpinButton)
        .map(|n| n.rect())
        .min_by(|a, b| a.top().total_cmp(&b.top()))
        .expect("the Navigator's zoom field");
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
    assert!((h.state().ui.views[0].zoom - 3.0).abs() < 1e-3, "the canvas zooms to the typed 300 %: {}", h.state().ui.views[0].zoom);
}
