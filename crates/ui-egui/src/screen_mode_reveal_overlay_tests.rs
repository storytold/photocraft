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
        crate::canvas::testing::not_a_mac(&cc.egui_ctx);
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
    let bottom = |rect: &Value| rect[3].as_f64().unwrap() as f32;
    let button = |h: &AppHarness| h.query_all_by_label_contains("Create a new layer").next().expect("the dock shows").rect();
    let standard = canvas_and_views(&mut h);
    assert!(edges(&standard.0).0 > 0.0 && edges(&standard.0).1 < button(&h).left(), "Standard keeps the canvas beside the panels");
    let dock = button(&h);

    run(&mut h, "ui.menu.invoke", json!({"id": "view.screenMode.fullScreenWithMenuBar"}));
    rest(&mut h, on_canvas(), 0.2);
    let (canvas, views) = canvas_and_views(&mut h);
    assert_eq!(edges(&canvas), (0.0, SIZE.x), "the canvas reaches both window edges");
    assert_eq!(bottom(&canvas), SIZE.y, "and the bottom");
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

    let hovered = |h: &AppHarness| (h.state().hover_doc, crate::canvas::document_display::doc_point_at(h.state(), at));
    assert_eq!(hovered(&h), (None, None), "the picture under the dock is not under the pointer");
    let ctx = h.ctx.clone();
    let picked = crate::menus::invoke(h.state_mut(), &ctx, "layer.selectUnderCursor", Value::Null).unwrap();
    assert!(picked["layer"].is_null(), "Select Layer Under Cursor picks nothing under the dock: {picked}");
    let model = &h.state().dock_model;
    let toolbar = model.over_canvas_rects().find(|rect| rect.left() <= 0.0).expect("the toolbar lies at the left edge");
    assert_eq!(model.covered_widths(toolbar), (toolbar.width(), 0.0), "the toolbar covers from the left, however narrow the canvas");

    wheel(&mut h, at);
    assert_eq!(canvas_and_views(&mut h).1, standard.1, "the wheel over the dock leaves the canvas under it alone");

    run(&mut h, "ui.menu.invoke", json!({"id": "view.screenMode.standard"}));
    rest(&mut h, on_canvas(), 0.2);
    assert_eq!(canvas_and_views(&mut h), standard, "Standard Screen Mode has its layout back");
    wheel(&mut h, on_canvas());
    assert_ne!(canvas_and_views(&mut h).1, standard.1, "the same wheel over the bare canvas moves the view");
}

/// A panel group beside the canvas outside the docks (the Timeline of the Motion workspace, below it) would lie over the
/// canvas too, with a rect the app does not measure: with it, the docks keep their own room, and a file dropped on the
/// Timeline opens instead of landing in the document (#32065).
#[test]
fn the_timeline_keeps_its_room_with_the_menu_bar() {
    let mut h = app_window();
    run(&mut h, "ui.menu.invoke", json!({"id": "window.workspace.motion"}));
    rest(&mut h, on_canvas(), 0.5);
    let timeline: Vec<Pos2> = h.query_all_by_label_contains("Timeline").map(|node| node.rect().center()).collect();
    assert!(!timeline.is_empty(), "the Motion workspace shows the Timeline");
    let standard = canvas_and_views(&mut h);
    run(&mut h, "ui.menu.invoke", json!({"id": "view.screenMode.fullScreenWithMenuBar"}));
    rest(&mut h, on_canvas(), 0.5);
    assert!(h.state().dock_model.over_canvas_rects().next().is_none(), "the docks take their own room beside the Timeline");
    let (canvas, views) = canvas_and_views(&mut h);
    let sides = |rect: &Value| (rect[0].as_f64().unwrap(), rect[2].as_f64().unwrap());
    assert_eq!(sides(&canvas), sides(&standard.0), "the canvas stays between the toolbar and the dock");
    assert_eq!(views, standard.1, "zoom and view centre stay");
    let ctx = h.ctx.clone();
    let canvas = h.state().drop_canvas_rect.expect("the canvas shows");
    let below: Vec<Pos2> = timeline.into_iter().filter(|at| at.y > canvas.bottom()).collect();
    assert!(!below.is_empty(), "the Timeline lies below the canvas: {canvas:?}");
    for at in below {
        assert!(!matches!(h.state().drop_to(&ctx, Some(at)), crate::file_open::DropTo::Canvas { .. }), "a drop on the Timeline at {at:?} opens");
    }
}

/// The real app window with one 6000 × 300 document, Overscroll as `overscroll` says.
fn wide_window(overscroll: bool) -> AppHarness {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 6000, "height": 300, "name": "wide.png"})).unwrap();
    let theme = AppTheme::pro();
    let mut h = Harness::builder().with_size(SIZE).with_step_dt(STEP).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, theme.clone());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default());
        app.session.prefs.edit(|prefs| prefs.tools.overscroll = overscroll);
        app
    });
    h.run_steps(6);
    h
}

/// The wide image's left and right edge on screen, the canvas's rect, and how much of it the docks cover at each edge.
fn wide_image(h: &AppHarness) -> ((f32, f32), egui::Rect, (f32, f32)) {
    let view = crate::canvas::active_view(h.state()).expect("the canvas shows");
    let edge = |x: f64| view.to_screen(craft::behavior::kurbo::Point::new(x, 0.0)).x;
    ((edge(0.0), edge(6000.0)), view.rect, h.state().dock_model.covered_widths(view.rect))
}

/// The image lies between the toolbar and the dock, and still fills most of the room between them.
fn assert_between_the_docks(h: &AppHarness, when: &str) {
    let ((first, last), canvas, (left, right)) = wide_image(h);
    assert!(left > 0.0 && right > 0.0, "{when}: the toolbar and the dock lie over the canvas: {left} {right}");
    assert!(first >= canvas.left() + left - 1.0, "{when}: the image's left edge is clear of the toolbar: {first}");
    assert!(last <= canvas.right() - right + 1.0, "{when}: the image's right edge is clear of the dock: {last}");
    assert!(last - first > canvas.width() - left - right - 2.0 * 64.0, "{when}: and it still fills the room between them");
}

/// Full Screen Mode With Menu Bar: Fit on Screen fits a wide image into the room the toolbar and the dock leave, so the
/// whole image shows between them instead of reaching under them (#32065).
#[test]
fn fit_on_screen_with_the_docks_over_the_canvas_keeps_the_image_between_them() {
    let mut h = wide_window(true);
    run(&mut h, "ui.menu.invoke", json!({"id": "view.screenMode.fullScreenWithMenuBar"}));
    rest(&mut h, on_canvas(), 0.2);
    run(&mut h, "ui.menu.invoke", json!({"id": "view.fitOnScreen"}));
    rest(&mut h, on_canvas(), 1.5);
    assert_between_the_docks(&h, "after the fit");
    let bare = {
        let (_, canvas, (left, right)) = wide_image(&h);
        (canvas.left() + left + canvas.right() - right) / 2.0
    };
    // The other fit commands centre what they fit in the same room.
    use craft::ui::canvas::ViewCommands;
    for command in [ViewCommands::FillScreen, ViewCommands::FitLayers] {
        h.state_mut().ui.views[0].place(ViewCommands::ActualPixels);
        rest(&mut h, on_canvas(), 0.5);
        h.state_mut().ui.views[0].place(command);
        rest(&mut h, on_canvas(), 1.5);
        let (first, last) = wide_image(&h).0;
        assert!(((first + last) / 2.0 - bare).abs() < 1.0, "{command:?} centres the image between the docks: {first} {last}, middle {bare}");
        if command != ViewCommands::FillScreen {
            assert_between_the_docks(&h, "after a fit to the layers");
        }
    }
}

/// The rotation compass of a turned view stands beside the dock, where it can be seen and pressed (#32065).
#[test]
fn the_rotation_compass_stands_clear_of_the_dock_over_the_canvas() {
    let mut h = wide_window(true);
    run(&mut h, "ui.menu.invoke", json!({"id": "view.screenMode.fullScreenWithMenuBar"}));
    h.state_mut().ui.views[0].rotation = 0.5;
    rest(&mut h, on_canvas(), 0.5);
    let compass = h.query_by_label("Rotate View").expect("a turned view shows the compass").rect();
    assert!(h.state().dock_model.over_canvas_rects().all(|dock| !dock.intersects(compass)), "no dock lies over the compass: {compass:?}");
}

/// Documents arranged side by side keep their room between the toolbar and the dock (#32065).
#[test]
fn documents_side_by_side_stay_beside_the_docks_with_the_menu_bar() {
    let mut h = wide_window(true);
    h.state_mut().run("file.new", json!({"width": 600, "height": 300, "name": "second.png"})).unwrap();
    h.run_steps(4);
    run(&mut h, "ui.menu.invoke", json!({"id": "view.screenMode.fullScreenWithMenuBar"}));
    rest(&mut h, on_canvas(), 0.2);
    assert!(h.state().dock_model.over_canvas_rects().next().is_some(), "one document shows: the docks lie over it");
    run(&mut h, "ui.menu.invoke", json!({"id": "window.arrange.twoUpVertical"}));
    rest(&mut h, on_canvas(), 0.5);
    let sides = |h: &AppHarness| {
        let panes = crate::canvas::arranged_cells(h.state(), h.state().last_canvas_rect).expect("two panes show");
        panes.iter().map(|(_, pane)| pane.x_range()).collect::<Vec<_>>()
    };
    let with_menu_bar = sides(&h);
    assert!(h.state().dock_model.over_canvas_rects().next().is_none(), "the docks take their own room");
    run(&mut h, "ui.menu.invoke", json!({"id": "view.screenMode.standard"}));
    rest(&mut h, on_canvas(), 0.5);
    assert_eq!(sides(&h), with_menu_bar, "the panes reach as far as in Standard Screen Mode");
}

/// With Overscroll off the canvas clamps the view in every pass, and a fit that stood in the pass it ran must not slide
/// back under the dock in the next ones.
#[test]
fn a_fit_between_the_docks_stands_with_overscroll_off() {
    let mut h = wide_window(false);
    run(&mut h, "ui.menu.invoke", json!({"id": "view.screenMode.fullScreenWithMenuBar"}));
    rest(&mut h, on_canvas(), 0.2);
    run(&mut h, "ui.menu.invoke", json!({"id": "view.fitOnScreen"}));
    rest(&mut h, on_canvas(), 1.5);
    assert_between_the_docks(&h, "after the fit");
    rest(&mut h, on_canvas(), 1.0);
    assert_between_the_docks(&h, "passes later");
}

/// Hiding the panels and showing them again changes the docks' widths without moving the view: with Overscroll off, the
/// clamp of the passes in between must not centre the fitted image on the whole canvas and leave it there.
#[test]
fn a_fit_stands_through_a_change_of_the_docks_with_overscroll_off() {
    let mut h = wide_window(false);
    run(&mut h, "ui.menu.invoke", json!({"id": "view.screenMode.fullScreenWithMenuBar"}));
    rest(&mut h, on_canvas(), 0.2);
    run(&mut h, "ui.menu.invoke", json!({"id": "view.fitOnScreen"}));
    rest(&mut h, on_canvas(), 1.5);
    assert_between_the_docks(&h, "after the fit");
    let fitted = wide_image(&h).0;
    for hidden in [true, false] {
        h.key_press(Key::Tab);
        rest(&mut h, on_canvas(), 1.0);
        let (edges, _, widths) = wide_image(&h);
        assert_eq!(widths == (0.0, 0.0), hidden, "Tab hides the docks, then shows them");
        assert!((edges.0 - fitted.0).abs() < 1.0 && (edges.1 - fitted.1).abs() < 1.0, "the image stays where the fit put it: {edges:?} {fitted:?}");
    }
    assert_between_the_docks(&h, "with the panels back");
}

/// A fit asked in the pass that shows the panels again fitted around the docks of the pass before: it is made again
/// between the docks that now show.
#[test]
fn a_fit_in_the_pass_that_changes_the_docks_is_made_again_between_them() {
    let mut h = wide_window(true);
    run(&mut h, "ui.menu.invoke", json!({"id": "view.screenMode.fullScreenWithMenuBar"}));
    rest(&mut h, on_canvas(), 0.2);
    h.key_press(Key::Tab);
    rest(&mut h, on_canvas(), 1.0);
    assert_eq!(wide_image(&h).2, (0.0, 0.0), "the docks are hidden");
    h.state_mut().ui.views[0].place(craft::ui::canvas::ViewCommands::FitOnScreen);
    h.key_press(Key::Tab);
    rest(&mut h, on_canvas(), 1.5);
    assert_between_the_docks(&h, "after the fit");
}

/// A view command queued after a fit that waits to be made again replaces it, in the pass that measures the docks as in
/// the one that asked for both.
#[test]
fn a_later_view_command_replaces_a_fit_that_waits_for_the_docks() {
    let mut h = wide_window(true);
    run(&mut h, "ui.menu.invoke", json!({"id": "view.screenMode.fullScreenWithMenuBar"}));
    rest(&mut h, on_canvas(), 0.5);
    let zoom = |h: &AppHarness| h.state().ui.views[0].zoom;
    h.state_mut().ui.views[0].place(craft::ui::canvas::ViewCommands::ActualPixels);
    rest(&mut h, on_canvas(), 0.5);
    let actual = zoom(&h);
    for fit_in_pass_before in [false, true] {
        h.state_mut().dock_model.clear_over_canvas();
        let view = &mut h.state_mut().ui.views[0];
        view.place(craft::ui::canvas::ViewCommands::FitOnScreen);
        if fit_in_pass_before {
            view.place(craft::ui::canvas::ViewCommands::ActualPixels);
        }
        h.run_steps(1);
        if !fit_in_pass_before {
            h.state_mut().ui.views[0].place(craft::ui::canvas::ViewCommands::ActualPixels);
        }
        rest(&mut h, on_canvas(), 1.0);
        assert_eq!(zoom(&h), actual, "the later command stays (queued with the fit: {fit_in_pass_before})");
    }
}

/// A fit asked in a pass that has not measured the docks yet (the first after the Home screen, which shows no dock area)
/// is drawn before the dock area measures them: it is made again once it has.
#[test]
fn a_fit_asked_before_the_docks_are_measured_is_made_again_between_them() {
    let mut h = wide_window(true);
    run(&mut h, "ui.menu.invoke", json!({"id": "view.screenMode.fullScreenWithMenuBar"}));
    rest(&mut h, on_canvas(), 0.5);
    // What the Home screen's pass does, then the fit of a document created from it.
    h.state_mut().dock_model.clear_over_canvas();
    h.state_mut().ui.views[0].place(craft::ui::canvas::ViewCommands::FitOnScreen);
    rest(&mut h, on_canvas(), 1.5);
    assert_between_the_docks(&h, "after the fit");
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
