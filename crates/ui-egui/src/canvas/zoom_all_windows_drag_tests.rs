//! #28537: with Zoom All Windows on, zoom drags, the Hand's Ctrl and Alt zoom and documents in hidden tabs zoom along.
//! Real pointer and key input through the application window; the zooms are the ones measured in the reference application.

use craft::behavior::CanvasView;
use craft::ui::canvas::ToolHost;
use egui::{Event, Key, Modifiers, PointerButton, Vec2, vec2};
use egui_kittest::Harness;
use serde_json::json;

use crate::canvas::document_display::CanvasHost;
use crate::canvas::document_windows::{activate_view, close_view, host_of};
use crate::state::{Tool, ToolOptions, ViewKey};
use crate::{PhotocraftApp, Services};

pub(super) type Window = Harness<'static, Box<PhotocraftApp>>;

const CENTERS: [[f32; 2]; 2] = [[1500.0, 1000.0], [1000.0, 750.0]];

/// A 3000 × 2000 document, the active one, and a 2000 × 1500 one, both at 100 %: tiled side by side, or the second in
/// a hidden tab. The Hand is selected and Zoom All Windows on, before `set` changes the tool options.
pub(super) fn window(tool: Tool, tiled: bool, set: impl FnOnce(&mut ToolOptions)) -> Window {
    let mut window = Harness::builder().with_size(vec2(1400.0, 900.0)).with_pixels_per_point(1.0).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.background_jobs = false;
        app.ui.panels.context_task_bar = false;
        for (name, width, height) in [("active", 3000, 2000), ("other", 2000, 1500)] {
            app.run("file.new", json!({"width": width, "height": height, "name": name})).unwrap();
        }
        app.session.edit_prefs(|prefs| {
            prefs.general.animated_zoom = false;
            prefs.general.automatically_check_updates = false;
        });
        app
    });
    window.run_steps(6);
    if tiled {
        let ctx = window.ctx.clone();
        crate::menus::invoke(window.state_mut(), &ctx, "window.arrange.twoUpVertical", json!({})).unwrap();
        window.run_steps(6);
    }
    window.state_mut().session.set_active(0);
    window.run_steps(4);
    let app = window.state_mut();
    app.ui.tool = tool;
    app.ui.tool_options.zoom_all_windows = true;
    set(&mut app.ui.tool_options);
    for (view, center) in app.ui.views.iter_mut().zip(CENTERS) {
        view.zoom = 1.0;
        view.center = center;
        view.clear_pending();
    }
    window.run_steps(4);
    assert_eq!(window.state().session.active_index(), Some(0));
    let other = ViewKey::first(window.state().session.documents()[1].doc.id);
    assert_eq!(host_of(window.state(), other).is_some(), tiled, "the second document has a canvas only when tiled");
    window
}

pub(super) fn shown(window: &Window, doc: usize) -> CanvasView {
    ToolHost::shown_space(&window.ctx, CanvasHost::main(doc).canvas_id()).expect("the canvas is shown").view
}

fn camera(window: &Window, doc: usize) -> (f32, [f32; 2]) {
    let view = &window.state().ui.views[doc];
    (view.zoom, view.center)
}

pub(super) fn command() -> Modifiers {
    let macos = cfg!(target_os = "macos");
    Modifiers { command: true, mac_cmd: macos, ctrl: !macos, ..Modifiers::NONE }
}

/// Presses off the centre of the active view with `mods` held and drags by `by` in 20 moves; `each` looks at the window
/// after every move. The button is still down.
pub(super) fn hold(window: &mut Window, mods: Modifiers, by: Vec2, mut each: impl FnMut(&Window)) {
    let from = shown(window, 0).rect.center() + vec2(-77.0, -53.0);
    window.event(Event::PointerMoved(from));
    window.step();
    window.event(Event::ModifiersChanged(mods));
    window.step();
    window.event_modifiers(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: mods }, mods);
    window.step();
    if by != Vec2::ZERO {
        for step in 1..=20 {
            window.event_modifiers(Event::PointerMoved(from + by * (step as f32 / 20.0)), mods);
            window.step();
            each(window);
        }
    }
}

/// [`hold`], and lets go.
pub(super) fn drag(window: &mut Window, mods: Modifiers, by: Vec2) {
    hold(window, mods, by, |_| {});
    let pos = shown(window, 0).rect.center() + vec2(-77.0, -53.0) + by;
    window.event_modifiers(Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers: mods }, mods);
    window.step();
    window.event(Event::ModifiersChanged(Modifiers::NONE));
    window.run_steps(3);
}

fn near(zoom: f32, percent: f32) -> bool {
    (zoom * 100.0 / percent - 1.0).abs() < 1e-3
}

/// The measured gestures: the modifiers, the drag and the zoom both documents end at, in percent.
fn gestures() -> [(Modifiers, Vec2, f32); 4] {
    [(command(), Vec2::ZERO, 200.0), (Modifiers::ALT, Vec2::ZERO, 66.667), (command(), vec2(100.0, 0.0), 324.901), (Modifiers::ALT, vec2(-100.0, 0.0), 30.779)]
}

#[test]
fn the_hands_ctrl_and_alt_zoom_the_other_tile_and_a_hidden_tab_along() {
    for tiled in [true, false] {
        for (mods, by, percent) in gestures() {
            for scroll_all in [false, true] {
                let case = format!("tiled {tiled}, {mods:?}, {by}, Scroll All Windows {scroll_all}");
                let mut window = window(Tool::Hand, tiled, |options| options.hand_scroll_all = scroll_all);
                drag(&mut window, mods, by);
                let (active, other) = (camera(&window, 0), camera(&window, 1));
                assert!(near(active.0, percent), "{case}: the pressed view is at {}", active.0);
                assert!(near(other.0, percent), "{case}: the other view is at {}", other.0);
                assert_eq!(other.1, CENTERS[1], "{case}: the other view keeps its centre");
            }
        }
    }
}

#[test]
fn a_scrub_moves_the_other_view_live_from_its_own_zoom() {
    for (tool, mods) in [(Tool::Zoom, Modifiers::NONE), (Tool::Hand, command())] {
        let mut window = window(tool, true, |_| {});
        window.state_mut().ui.views[1].zoom = 0.4;
        window.run_steps(2);
        let mut followed = 0;
        hold(&mut window, mods, vec2(100.0, 0.0), |window| {
            let (active, other) = (camera(window, 0), camera(window, 1));
            assert!((other.0 / active.0 - 0.4).abs() < 1e-3, "{tool:?}: {} beside {}", other.0, active.0);
            assert_eq!(other.1, CENTERS[1], "{tool:?}");
            followed += i32::from(other.0 > 0.41);
        });
        assert!(followed > 5, "{tool:?}: the other view zooms during the drag, in {followed} moves");
    }
}

#[test]
fn a_scrub_back_from_a_limit_or_cancelled_gives_the_other_view_its_zoom_back() {
    // 1.7 doublings take the other view past its greatest zoom, and back.
    let mut window = window(Tool::Zoom, true, |_| {});
    let most = craft::behavior::canvas::ZoomScheme::PHOTOSHOP.max_device() as f32;
    window.state_mut().ui.views[1].zoom = most / 2.0;
    window.run_steps(2);
    hold(&mut window, Modifiers::NONE, vec2(100.0, 0.0), |_| {});
    assert_eq!(camera(&window, 1).0, most, "the other view stops at its limit");
    let start = shown(&window, 0).rect.center() + vec2(-77.0, -53.0);
    // The scrub counts from its first move of at least 12 points.
    window.event(Event::PointerMoved(start + vec2(15.0, 0.0)));
    window.run_steps(2);
    assert!((camera(&window, 0).0 - 1.0).abs() < 1e-3, "the scrub is back at its start: {:?}", camera(&window, 0));
    assert!((camera(&window, 1).0 / (most / 2.0) - 1.0).abs() < 1e-3, "and so is the other view: {:?}", camera(&window, 1));
    window.event(Event::PointerMoved(start + vec2(100.0, 0.0)));
    window.step();
    assert_eq!(camera(&window, 1).0, most);
    window.key_press(Key::Escape);
    window.run_steps(3);
    assert_eq!((camera(&window, 0).0, camera(&window, 1).0), (1.0, most / 2.0), "Escape puts both views back");
}

#[test]
fn with_zoom_all_windows_off_only_the_pressed_view_zooms() {
    for tiled in [true, false] {
        for (mods, by, percent) in gestures() {
            for scrubby in [true, false] {
                let case = format!("tiled {tiled}, {mods:?}, {by}, Scrubby Zoom {scrubby}");
                let mut window = window(Tool::Hand, tiled, |options| {
                    (options.zoom_all_windows, options.hand_scroll_all, options.zoom_scrubby) = (false, true, scrubby);
                });
                drag(&mut window, mods, by);
                assert_eq!(camera(&window, 1), (1.0, CENTERS[1]), "{case}");
                assert!(!scrubby || near(camera(&window, 0).0, percent), "{case}: {}", camera(&window, 0).0);
            }
        }
    }
}

#[test]
fn a_drag_with_a_zoom_held_by_its_own_keys_zooms_only_its_view() {
    let mut window = window(Tool::Hand, true, |_| {});
    let mods = command();
    let space = |pressed| Event::Key { key: Key::Space, physical_key: Some(Key::Space), pressed, repeat: false, modifiers: mods };
    let at = shown(&window, 0).rect.center();
    window.event(Event::PointerMoved(at));
    window.event(Event::ModifiersChanged(mods));
    window.step();
    window.event_modifiers(space(true), mods);
    window.step();
    drag(&mut window, mods, vec2(100.0, 0.0));
    assert!(camera(&window, 0).0 > 1.0, "Ctrl+Space zooms the pressed view");
    assert_eq!(camera(&window, 1), (1.0, CENTERS[1]));
}

#[test]
fn a_hand_drag_with_scroll_all_windows_leaves_a_hidden_tab_alone() {
    let mut window = window(Tool::Hand, false, |options| options.hand_scroll_all = true);
    drag(&mut window, Modifiers::NONE, vec2(-100.0, 0.0));
    assert_ne!(camera(&window, 0).1, CENTERS[0], "the pressed view pans");
    assert_eq!(camera(&window, 1), (1.0, CENTERS[1]));
}

#[test]
fn closing_the_view_with_the_scrub_puts_the_other_view_back() {
    let mut window = window(Tool::Zoom, false, |_| {});
    let ctx = window.ctx.clone();
    crate::menus::invoke(window.state_mut(), &ctx, "window.arrange.newWindowForDocument", json!({})).unwrap();
    window.run_steps(4);
    let pressed = ViewKey::first(window.state().session.documents()[0].doc.id);
    activate_view(window.state_mut(), pressed);
    window.run_steps(4);
    hold(&mut window, Modifiers::NONE, vec2(100.0, 0.0), |_| {});
    assert!(camera(&window, 1).0 > 1.5, "the other view follows the scrub: {:?}", camera(&window, 1));
    assert!(close_view(window.state_mut(), pressed), "the document has another view");
    window.run_steps(3);
    assert_eq!(camera(&window, 1), (1.0, CENTERS[1]));
}
