//! The Preview checkbox controls the canvas. The pane can still compare the filter with its input (#27237).

use craft::ui::dialog::DialogId;
use egui::{Event, PointerButton, TextureId, accesskit::Role};
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::new_doc_remember_tests::{AppHarness, app, harness};

fn open(command: &str) -> (AppHarness, DialogId) {
    let mut app = app();
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    if command == "filter.blur.boxBlur" {
        app.run("filter.render.clouds", json!({"seed": 7})).unwrap();
    }
    let id = if command == "image.rotation.arbitrary" {
        crate::filter_dialog::open_previewing(&mut app, command)
    } else {
        crate::filter_dialog::open(&mut app, command)
    }
    .unwrap();
    (harness(app), id)
}

fn toggle(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::CheckBox, "Preview").click();
    h.run_steps(2);
}

fn canvas(h: &mut AppHarness) -> bool {
    let ctx = h.ctx.clone();
    let shown = crate::canvas::ensure_filter_preview(h.state_mut(), 0, &ctx).is_some();
    h.run_steps(2);
    shown
}

/// Find the picture actually painted, even when both textures are cached.
fn picture(h: &AppHarness) -> (TextureId, egui::Pos2) {
    let painted = h.ctx.tessellate(h.output().shapes.clone(), h.output().pixels_per_point);
    for item in painted {
        if let egui::epaint::Primitive::Mesh(mesh) = item.primitive
            && h.ctx.tex_manager().read().meta(mesh.texture_id).is_some_and(|meta| meta.name.starts_with("filter-preview-"))
        {
            return (mesh.texture_id, mesh.calc_bounds().intersect(item.clip_rect).center());
        }
    }
    panic!("no picture in the pane")
}

#[test]
fn box_blur_keeps_updating_the_pane_with_the_canvas_off() {
    let (mut h, id) = open("filter.blur.boxBlur");
    let pixels = |h: &AppHarness| photocraft_compose::flatten(h.state().filter_preview.as_ref().unwrap().result.as_ref().unwrap()).into_px();
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "radius", json!(1)).unwrap();
    assert!(canvas(&mut h));
    let first = picture(&h).0;
    let blurred = pixels(&h);
    let original = photocraft_compose::flatten(&h.state().session.active().unwrap().doc).into_px();
    assert!(blurred != original);
    toggle(&mut h);
    assert!(!canvas(&mut h));
    assert_eq!(picture(&h).0, first, "the pane keeps the blurred picture");
    let before = crate::canvas::filter_preview::canvas_key(h.state());
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "radius", json!(4)).unwrap();
    assert_ne!(crate::canvas::filter_preview::canvas_key(h.state()), before, "the canvas pass must wake up to recompute the pane");
    assert!(!canvas(&mut h));
    let next = picture(&h).0;
    assert_ne!(next, first, "changing Radius updates the pane");
    let changed = pixels(&h);
    assert!(changed != blurred && changed != original);
    toggle(&mut h);
    assert!(canvas(&mut h));
    assert_eq!(picture(&h).0, next);
    assert!(pixels(&h) == changed);
}

/// OK with Preview off runs the filter as a job while the canvas keeps the original: the pane's picture never stands in
/// for the job. With Preview on it does.
#[test]
fn ok_with_the_canvas_off_keeps_the_original_while_the_job_runs() {
    for preview in [true, false] {
        let (mut h, id) = open("filter.blur.boxBlur");
        let ctx = h.ctx.clone();
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, "radius", json!(3)).unwrap();
        if !preview {
            toggle(&mut h);
        }
        assert_eq!(canvas(&mut h), preview);
        assert!(h.state().filter_preview.as_ref().is_some_and(|p| p.result.is_some()), "the pane has its picture");
        let app = h.state_mut();
        app.background_jobs = true;
        crate::dialogs::testing::confirm(app, id).unwrap();
        assert!(app.session.active_job().is_some(), "OK runs a background job");
        let shown = crate::canvas::ensure_filter_preview(app, 0, &ctx);
        assert_eq!(shown.is_some(), preview, "the canvas shows the preview for the job only when it showed it before OK");
        assert_eq!(app.filter_preview.is_some(), preview);
    }
}

#[test]
fn holding_the_picture_compares_with_the_original_in_both_modes() {
    let (mut h, _) = open("filter.blur.boxBlur");
    assert!(canvas(&mut h));
    let (filtered, pos) = picture(&h);
    for _ in 0..2 {
        let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        h.event(Event::PointerMoved(pos));
        h.run_steps(1);
        h.event(button(true));
        h.run_steps(2);
        assert_ne!(picture(&h).0, filtered);
        h.event(button(false));
        h.run_steps(2);
        assert_eq!(picture(&h).0, filtered);
        toggle(&mut h);
    }
}

#[test]
fn a_drag_past_the_click_distance_stays_a_pan_until_release_even_when_it_returns() {
    let (mut h, _) = open("filter.blur.boxBlur");
    assert!(canvas(&mut h));
    let (filtered, pos) = picture(&h);
    let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    h.event(Event::PointerMoved(pos));
    h.run_steps(1);
    h.event(button(true));
    h.run_steps(2);
    assert_ne!(picture(&h).0, filtered, "a press compares with the original");
    h.event(Event::PointerMoved(pos + egui::vec2(40.0, 0.0)));
    h.run_steps(2);
    assert_eq!(picture(&h).0, filtered, "a drag pans the filtered picture");
    h.event(Event::PointerMoved(pos));
    h.run_steps(2);
    assert_eq!(picture(&h).0, filtered, "coming back to the press point does not compare again");
    h.event(button(false));
    h.run_steps(2);
    assert_eq!(picture(&h).0, filtered);
}

#[test]
fn a_drag_out_and_back_within_one_frame_is_still_a_pan() {
    let (mut h, _) = open("filter.blur.boxBlur");
    assert!(canvas(&mut h));
    let (filtered, pos) = picture(&h);
    let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    h.event(Event::PointerMoved(pos));
    h.run_steps(1);
    h.event(button(true));
    h.run_steps(2);
    assert_ne!(picture(&h).0, filtered, "a press compares with the original");
    h.event(Event::PointerMoved(pos + egui::vec2(40.0, 0.0)));
    h.event(Event::PointerMoved(pos));
    h.run_steps(1);
    assert_eq!(picture(&h).0, filtered, "the move out and back in one frame pans the filtered picture");
    h.run_steps(2);
    assert_eq!(picture(&h).0, filtered, "and it stays a pan until release");
    h.event(button(false));
    h.run_steps(2);
    assert_eq!(picture(&h).0, filtered);
}

#[test]
fn no_work_without_a_pane_or_with_an_unpredictable_result() {
    for command in ["image.rotation.arbitrary", "filter.render.clouds"] {
        let (mut h, _) = open(command);
        if command == "image.rotation.arbitrary" {
            toggle(&mut h);
        }
        assert!(!canvas(&mut h));
        assert!(h.state().filter_preview.is_none(), "{command}");
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_worker_keeps_the_pane_alive_until_the_dialog_closes() {
    use crate::dialogs::filter_preview_worker::discard_closed;
    let (mut h, id) = open("filter.blur.boxBlur");
    toggle(&mut h);
    let ctx = h.ctx.clone();
    let app = h.state_mut();
    app.background_jobs = true;
    for close in [false, true] {
        let (send, wait) = std::sync::mpsc::channel();
        app.filter_preview_worker.wait_before_next_job = Some(wait);
        assert!(crate::canvas::ensure_filter_preview(app, 0, &ctx).is_none());
        assert!(app.filter_preview_worker.busy());
        if close {
            crate::dialogs::cancel(app, &ctx, id).unwrap();
        }
        discard_closed(app);
        send.send(()).unwrap();
        app.filter_preview_worker.wait_for_result();
        assert_eq!(app.filter_preview_worker.poll().is_none(), close);
    }
}
