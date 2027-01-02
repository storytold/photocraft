//! #32983: the glide of a Hand flick moves the document that was flicked, and no other one.

use craft::ui::canvas::ToolHost;
use egui::{Event, Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use serde_json::json;

use super::CanvasHost;
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

type Window = Harness<'static, Box<PhotocraftApp>>;

/// Two 3000 × 2000 documents at 100 % with the Hand selected, the second one active: as tabs, or side by side.
fn window(tiled: bool) -> Window {
    let mut window = Harness::builder().with_size(vec2(1400.0, 900.0)).with_pixels_per_point(1.0).with_step_dt(1.0 / 60.0).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.background_jobs = false;
        for name in ["first", "second"] {
            app.run("file.new", json!({"width": 3000, "height": 2000, "name": name})).unwrap();
        }
        app.ui.tool = Tool::Hand;
        app
    });
    window.run_steps(6);
    if tiled {
        let ctx = window.ctx.clone();
        crate::menus::invoke(window.state_mut(), &ctx, "window.arrange.twoUpVertical", json!({})).unwrap();
        window.run_steps(6);
    }
    for view in &mut window.state_mut().ui.views {
        view.zoom = 1.0;
        view.center = [1500.0, 1000.0];
        view.clear_pending();
    }
    window.run_steps(4);
    window
}

fn centers(window: &Window) -> [[f32; 2]; 2] {
    let views = &window.state().ui.views;
    [views[0].center, views[1].center]
}

/// Drags document `idx` 200 points left in four passes and lets go while the pointer still moves.
fn flick(window: &mut Window, idx: usize) {
    let start = ToolHost::shown_space(&window.ctx, CanvasHost::main(idx).canvas_id()).expect("the document is shown").view.rect.center();
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    window.hover_at(start);
    window.run_steps(1);
    window.event(button(start, true));
    window.run_steps(1);
    let mut at = start;
    for _ in 0..4 {
        at.x -= 50.0;
        window.hover_at(at);
        window.run_steps(1);
    }
    window.event(button(at, false));
    window.run_steps(2);
}

#[test]
fn a_flick_glide_leaves_the_document_beside_it_alone() {
    // The second document leads the arrangement, so its canvas runs before the flicked one's.
    let mut window = window(true);
    let ctx = window.ctx.clone();
    crate::menus::invoke(window.state_mut(), &ctx, "window.nextDocument", json!({})).unwrap();
    window.run_steps(4);
    let before = centers(&window);
    flick(&mut window, 0);
    let flicked = centers(&window)[0];
    window.run_steps(30);
    let after = centers(&window);
    assert_eq!(after[1], before[1], "the one beside it stays");
    assert!(after[0][0] > flicked[0] + 50.0, "the flicked document glides on: {flicked:?} -> {after:?}");
}

#[test]
fn a_flick_glide_ends_while_an_opening_file_card_hides_its_canvas() {
    let mut window = window(false);
    flick(&mut window, 1);
    let job = photocraft_engine::jobs::JobId(42);
    let tab = crate::jobs_ui::OpenTab {
        job,
        name: "opening.psd".into(),
        path: None,
        error_source: None,
        slot: None,
        order: None,
        may_be_raw: crate::jobs_ui::RawGuess::not_raw(),
    };
    window.state_mut().jobs.opens.push(tab);
    window.state_mut().jobs.focus = Some(job);
    window.run_steps(4);
    assert_eq!(window.state().jobs.focus, Some(job), "the card is up");
    window.state_mut().jobs.focus = None;
    window.run_steps(2);
    let back = centers(&window)[1];
    window.run_steps(30);
    assert_eq!(centers(&window)[1], back, "the glide does not go on once the document is shown again");
}

#[test]
fn a_flick_glide_does_not_move_the_document_of_the_next_tab() {
    let mut window = window(false);
    let before = centers(&window);
    flick(&mut window, 1);
    let flicked = centers(&window)[1];
    assert!(flicked[0] > before[1][0] + 200.0, "the glide has begun: {flicked:?}");
    let ctx = window.ctx.clone();
    crate::menus::invoke(window.state_mut(), &ctx, "window.nextDocument", json!({})).unwrap();
    window.run_steps(30);
    assert_eq!(window.state().session.active_index(), Some(0));
    assert_eq!(centers(&window)[0], before[0], "the document switched to stays");
    crate::menus::invoke(window.state_mut(), &ctx, "window.nextDocument", json!({})).unwrap();
    let back = centers(&window)[1];
    window.run_steps(30);
    assert_eq!(centers(&window)[1], back, "and the glide does not go on once its tab is shown again");
}
