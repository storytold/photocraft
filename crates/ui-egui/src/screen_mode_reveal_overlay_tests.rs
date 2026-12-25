//! A panel revealed at a window edge covers the canvas instead of pushing it aside (#19876): the real app window, the
//! real screen-mode commands, Tab and Shift+Tab keys and the real pointer. With the toolbar or the dock revealed, the
//! canvas rect and the view (zoom and centre, so the image's place on screen) stay as they were before the reveal, in
//! Standard Screen Mode after Tab and after Shift+Tab and in Full Screen Mode. Panels shown by Tab still take their
//! room. Full Screen Mode With Menu Bar lays them all over the canvas (#32065).
//! Every check is relative: rects before and after, no literal positions.

use egui::{Event, Key, Modifiers, Pos2, pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply, handle};
use crate::theme::AppTheme;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const SIZE: egui::Vec2 = egui::vec2(1440.0, 900.0);
/// One harness step, in seconds.
const STEP: f32 = 1.0 / 20.0;
/// Long enough for an edge reveal, with or without its show delay.
const REVEAL: f32 = 1.5;

/// The real app window with one document, every panel on.
fn app_window() -> AppHarness {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 400, "height": 300, "name": "reveal check.png"})).unwrap();
    let theme = AppTheme::pro();
    let mut h = Harness::builder().with_size(SIZE).with_step_dt(STEP).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, theme.clone());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default());
        app.save_theme(&theme).unwrap();
        app
    });
    h.run_steps(6);
    h
}

/// Runs a request through the control protocol, as an agent does.
fn run(h: &mut AppHarness, method: &str, params: Value) -> Value {
    let ctx = h.ctx.clone();
    let (request, _reply) = ControlRequest::new(method, params);
    let Reply::Done(reply) = handle(h.state_mut(), &ctx, &request) else { panic!("{method}: expected an immediate reply") };
    assert_eq!(reply["ok"], true, "{method}: {reply}");
    reply["result"].clone()
}

/// The primary canvas's rect and the views (zoom and centre) as `ui.inspect` reports them.
fn canvas_and_views(h: &mut AppHarness) -> (Value, Value) {
    let inspect = run(h, "ui.inspect", json!({}));
    let rect = inspect["rects"]["canvas.0"].clone();
    assert!(rect.is_array(), "the primary canvas reports its rect");
    (rect, inspect["views"].clone())
}

/// The dock shows: its footer button is in the tree.
fn dock_shown(h: &AppHarness) -> bool {
    h.query_all_by_label_contains("Create a new layer").next().is_some()
}

/// The tool strip shows.
fn tools_shown(h: &AppHarness) -> bool {
    h.query_all_by_label_contains("Move Tool").next().is_some()
}

/// Moves the pointer to `at` and lets `seconds` pass with it resting there.
fn rest(h: &mut AppHarness, at: Pos2, seconds: f32) {
    h.event(Event::PointerMoved(at));
    h.run_steps((seconds / STEP).ceil() as usize + 1);
}

/// Turns the wheel down at `at`, a gesture of its own, and lets the view come to rest.
fn wheel(h: &mut AppHarness, at: Pos2) {
    rest(h, at, 1.0);
    h.event(Event::MouseWheel {
        source: egui::MouseWheelSource::Wheel,
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0.0, -3.0),
        modifiers: Modifiers::NONE,
        phase: egui::TouchPhase::Move,
    });
    h.run_steps((1.0 / STEP).ceil() as usize);
}

fn right_edge() -> Pos2 {
    pos2(SIZE.x - 2.0, SIZE.y / 2.0)
}

fn left_edge() -> Pos2 {
    pos2(1.0, SIZE.y / 2.0)
}

fn on_canvas() -> Pos2 {
    pos2(SIZE.x / 2.0, SIZE.y / 2.0)
}

/// The window in `mode` with the panels hidden by `key` (Shift held for Shift+Tab); Full Screen Mode may hide them by
/// itself, so `key` is pressed only while the dock still shows.
fn hidden(mode: &str, shift: bool) -> AppHarness {
    let mut h = app_window();
    let reply = run(&mut h, "ui.menu.invoke", json!({"id": mode}));
    if let Some(dialog) = reply.get("dialog") {
        run(&mut h, "ui.dialog.confirm", json!({"dialog": dialog}));
    }
    h.run_steps(3);
    rest(&mut h, on_canvas(), 0.2);
    if dock_shown(&h) {
        let modifiers = if shift { Modifiers::SHIFT } else { Modifiers::NONE };
        h.key_press_modifiers(modifiers, Key::Tab);
        h.run_steps(4);
    }
    rest(&mut h, on_canvas(), REVEAL);
    assert!(!dock_shown(&h), "{mode}: the dock is hidden");
    h
}

/// The pointer resting at `edge` reveals what `shown` reads, and the canvas and the image stay where they were; back
/// on the canvas the panel hides and nothing moved either.
fn reveal_keeps_the_canvas(h: &mut AppHarness, what: &str, edge: Pos2, shown: fn(&AppHarness) -> bool) {
    assert!(!shown(h), "{what} is hidden before the reveal");
    let before = canvas_and_views(h);
    rest(h, edge, REVEAL);
    assert!(shown(h), "{what} is revealed at the edge");
    assert_eq!(canvas_and_views(h), before, "{what}: the revealed panel covers the canvas; the canvas and the image stay");
    rest(h, on_canvas(), REVEAL);
    assert!(!shown(h), "{what} hides again");
    assert_eq!(canvas_and_views(h), before, "{what}: nothing jumps back when it hides");
}

#[test]
fn standard_after_tab_reveals_the_dock_and_the_toolbar_over_the_canvas() {
    let mut h = hidden("view.screenMode.standard", false);
    assert!(!tools_shown(&h), "Tab hides the tool strip too");
    reveal_keeps_the_canvas(&mut h, "the dock", right_edge(), dock_shown);
    reveal_keeps_the_canvas(&mut h, "the tool strip", left_edge(), tools_shown);
}

#[test]
fn standard_after_shift_tab_reveals_the_dock_over_the_canvas() {
    let mut h = hidden("view.screenMode.standard", true);
    assert!(tools_shown(&h), "Shift+Tab keeps the tool strip");
    reveal_keeps_the_canvas(&mut h, "the dock", right_edge(), dock_shown);
}

#[test]
fn full_screen_reveals_the_dock_and_the_toolbar_over_the_canvas() {
    let mut h = hidden("view.screenMode.fullScreen", false);
    reveal_keeps_the_canvas(&mut h, "the dock", right_edge(), dock_shown);
    reveal_keeps_the_canvas(&mut h, "the tool strip", left_edge(), tools_shown);
}

/// Full Screen Mode With Menu Bar: the canvas fills the window's width under the toolbar and the dock, which stay where
/// they were and take the pointer; the view stays, and Standard Screen Mode brings its layout back (#32065).
#[test]
fn full_screen_with_menu_bar_lays_the_toolbar_and_the_dock_over_the_canvas() {
    let mut h = app_window();
    let edges = |rect: &Value| (rect[0].as_f64().unwrap() as f32, rect[2].as_f64().unwrap() as f32);
    let button = |h: &AppHarness| h.query_all_by_label_contains("Create a new layer").next().expect("the dock shows").rect();
    let standard = canvas_and_views(&mut h);
    assert!(edges(&standard.0).0 > 0.0 && edges(&standard.0).1 < button(&h).left(), "Standard keeps the canvas beside the panels");
    let dock = button(&h);

    run(&mut h, "ui.menu.invoke", json!({"id": "view.screenMode.fullScreenWithMenuBar"}));
    rest(&mut h, on_canvas(), 0.2);
    let (canvas, views) = canvas_and_views(&mut h);
    assert_eq!(edges(&canvas), (0.0, SIZE.x), "the canvas reaches both window edges");
    assert_eq!(views, standard.1, "zoom and view centre stay");
    assert_eq!(button(&h).x_range(), dock.x_range(), "the dock keeps its place");
    assert!(tools_shown(&h));

    let layers = |h: &AppHarness| h.state().session.active().unwrap().doc.layers.len();
    let before = layers(&h);
    let at = button(&h).center();
    h.event(Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
    assert_eq!(layers(&h), before + 1, "the dock takes a click over the canvas");

    wheel(&mut h, at);
    assert_eq!(canvas_and_views(&mut h).1, standard.1, "the wheel over the dock leaves the canvas under it alone");

    run(&mut h, "ui.menu.invoke", json!({"id": "view.screenMode.standard"}));
    rest(&mut h, on_canvas(), 0.2);
    assert_eq!(canvas_and_views(&mut h), standard, "Standard Screen Mode has its layout back");
    wheel(&mut h, on_canvas());
    assert_ne!(canvas_and_views(&mut h).1, standard.1, "the same wheel over the bare canvas moves the view");
}

/// Full Screen Mode With Menu Bar: Fit on Screen fits a wide image into the room the toolbar and the dock leave, so the
/// whole image shows between them instead of reaching under them (#32065).
#[test]
fn fit_on_screen_with_the_docks_over_the_canvas_keeps_the_image_between_them() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 6000, "height": 300, "name": "wide.png"})).unwrap();
    let theme = AppTheme::pro();
    let mut h = Harness::builder().with_size(SIZE).with_step_dt(STEP).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, theme.clone());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default())
    });
    h.run_steps(6);
    run(&mut h, "ui.menu.invoke", json!({"id": "view.screenMode.fullScreenWithMenuBar"}));
    rest(&mut h, on_canvas(), 0.2);
    run(&mut h, "ui.menu.invoke", json!({"id": "view.fitOnScreen"}));
    rest(&mut h, on_canvas(), 1.5);

    let view = crate::canvas::active_view(h.state()).expect("the canvas shows");
    let (left, right) = h.state().dock_model.covered_widths(view.rect);
    assert!(left > 0.0 && right > 0.0, "the toolbar and the dock lie over the canvas: {left} {right}");
    let image = |x: f64| view.to_screen(craft::behavior::kurbo::Point::new(x, 0.0)).x;
    let (first, last) = (image(0.0), image(6000.0));
    assert!(first >= view.rect.left() + left - 1.0, "the image's left edge is clear of the toolbar: {first}");
    assert!(last <= view.rect.right() - right + 1.0, "the image's right edge is clear of the dock: {last}");
    assert!(last - first > view.rect.width() - left - right - 2.0 * 64.0, "and it still fills the room between them");
}

/// The revealed dock lies over the canvas as it is while revealed, below the menu bar.
#[test]
fn the_revealed_dock_is_drawn_over_the_canvas_below_the_menu_bar() {
    let mut h = hidden("view.screenMode.standard", false);
    let menu_bottom = h.query_by_label("File").expect("the menu bar stays").rect().bottom();
    rest(&mut h, right_edge(), REVEAL);
    let (canvas, _) = canvas_and_views(&mut h);
    let canvas = canvas.as_array().unwrap().iter().map(|v| v.as_f64().unwrap() as f32).collect::<Vec<_>>();
    let canvas = egui::Rect::from_min_max(pos2(canvas[0], canvas[1]), pos2(canvas[2], canvas[3]));
    let button = h.query_all_by_label_contains("Create a new layer").next().expect("the dock is revealed").rect();
    assert!(canvas.intersects(button), "the revealed dock lies over the canvas, not beside it");
    assert!(button.top() >= menu_bottom, "the revealed dock starts below the menu bar");
}

/// Panels that Tab shows again keep their room: the canvas is narrower with them than with them hidden.
#[test]
fn panels_shown_by_tab_still_take_their_room() {
    let mut h = app_window();
    run(&mut h, "ui.menu.invoke", json!({"id": "view.screenMode.standard"}));
    h.run_steps(3);
    rest(&mut h, on_canvas(), 0.2);
    let width = |rect: &Value| rect[2].as_f64().unwrap() - rect[0].as_f64().unwrap();
    let shown = canvas_and_views(&mut h).0;
    h.key_press(Key::Tab);
    rest(&mut h, on_canvas(), REVEAL);
    let hidden = canvas_and_views(&mut h).0;
    assert!(width(&shown) < width(&hidden), "the shown dock and tool strip take room beside the canvas");
    h.key_press(Key::Tab);
    rest(&mut h, on_canvas(), REVEAL);
    assert!(dock_shown(&h) && tools_shown(&h), "Tab shows the panels again");
    assert_eq!(canvas_and_views(&mut h).0, shown, "and they take the same room as before");
}
