//! #18195: Fit Screen and Fill Screen in a floating document window size the window to the result, with Resize
//! Windows to Fit on and off: Fit Screen to the image fitted to the free area, Fill Screen to the free area.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use egui::{Context, Pos2, Rect, ViewportCommand, ViewportId, ViewportIdMap, ViewportInfo, vec2};
use serde_json::json;

use crate::PhotocraftApp;
use craft::behavior::{Monitor, MonitorKey};
use craft::window::system::FakeSystem;

type Windows = Rc<RefCell<ViewportIdMap<Rect>>>;

const SCREEN: [u32; 2] = [1920, 1080];
const APP_ORIGIN: Pos2 = Pos2::new(160.0, 90.0);
const APP_SIZE: egui::Vec2 = vec2(1440.0, 900.0);

thread_local! {
    /// Events the floating windows' next pass gets, as the OS hands keys to the window that has the keyboard.
    static FLOATING_EVENTS: RefCell<Vec<egui::Event>> = const { RefCell::new(Vec::new()) };
    /// Whether a floating window, rather than the main window, has the keyboard.
    static FLOATING_FOCUSED: Cell<bool> = const { Cell::new(false) };
}

/// Hands `events` to the floating windows' next pass and gives them the keyboard; the main window's passes get none.
pub(super) fn send_to_floating(events: Vec<egui::Event>) {
    FLOATING_FOCUSED.set(true);
    FLOATING_EVENTS.with_borrow_mut(|queued| queued.extend(events));
}

fn apply(rects: &mut ViewportIdMap<Rect>, id: ViewportId, commands: &[ViewportCommand]) {
    for command in commands {
        if let Some(rect) = rects.get_mut(&id) {
            match command {
                ViewportCommand::InnerSize(size) => *rect = Rect::from_min_size(rect.min, *size),
                ViewportCommand::OuterPosition(at) => *rect = Rect::from_min_size(*at, rect.size()),
                _ => {}
            }
        }
    }
}

/// Child viewports that report the rect they stand at and obey the size and position commands sent to them.
fn native_windows() -> Windows {
    let windows: Windows = Rc::default();
    let shared = Rc::clone(&windows);
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
        let id = viewport.ids.this;
        let root = ctx.input(|input| input.viewport().clone());
        let (size, viewports) = {
            let mut rects = shared.borrow_mut();
            rects.entry(id).or_insert_with(|| {
                Rect::from_min_size(viewport.builder.position.unwrap_or(Pos2::new(100.0, 100.0)), viewport.builder.inner_size.unwrap_or(vec2(500.0, 400.0)))
            });
            let mut viewports = ViewportIdMap::default();
            for (&window, &rect) in rects.iter() {
                viewports.insert(
                    window,
                    ViewportInfo {
                        inner_rect: Some(rect),
                        outer_rect: Some(rect),
                        focused: Some(FLOATING_FOCUSED.get()),
                        native_pixels_per_point: Some(1.0),
                        minimized: Some(false),
                        ..Default::default()
                    },
                );
            }
            viewports.insert(ViewportId::ROOT, root);
            (rects[&id].size(), viewports)
        };
        let events = FLOATING_EVENTS.with_borrow_mut(std::mem::take);
        let input = egui::RawInput {
            viewport_id: id,
            viewports,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            focused: FLOATING_FOCUSED.get(),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui));
        output.textures_delta.clear();
        if let Some(out) = output.viewport_output.get(&id) {
            apply(&mut shared.borrow_mut(), id, &out.commands);
        }
    });
    windows
}

pub(super) fn pass(app: &mut PhotocraftApp, ctx: &Context, windows: &Windows) {
    pass_with(app, ctx, windows, Vec::new());
}

/// A pass of the main window with `events` in its own input; keys sent to it give it the keyboard.
pub(super) fn pass_with(app: &mut PhotocraftApp, ctx: &Context, windows: &Windows, events: Vec<egui::Event>) {
    use eframe::App as _;
    if !events.is_empty() {
        FLOATING_FOCUSED.set(false);
    }
    // The window system has moved the windows by now; the app keeps their places as `follow_os_window` does.
    for (_, rect) in &mut app.ui.document_windows.floating {
        if let Some(moved) = windows.borrow().values().next() {
            *rect = *moved;
        }
    }
    let scale = ctx.zoom_factor();
    let local = Rect::from_min_size(Pos2::ZERO, APP_SIZE / scale);
    let root = local.translate(APP_ORIGIN.to_vec2() / scale);
    let mut viewports = ViewportIdMap::default();
    viewports.insert(
        ViewportId::ROOT,
        ViewportInfo {
            inner_rect: Some(root),
            outer_rect: Some(root),
            focused: Some(!FLOATING_FOCUSED.get()),
            native_pixels_per_point: Some(1.0),
            minimized: Some(false),
            ..Default::default()
        },
    );
    for (&window, &rect) in windows.borrow().iter() {
        viewports.insert(
            window,
            ViewportInfo {
                inner_rect: Some(rect),
                outer_rect: Some(rect),
                focused: Some(FLOATING_FOCUSED.get()),
                native_pixels_per_point: Some(1.0),
                minimized: Some(false),
                ..Default::default()
            },
        );
    }
    let mut input =
        egui::RawInput { viewport_id: ViewportId::ROOT, screen_rect: Some(local), viewports, focused: !FLOATING_FOCUSED.get(), events, ..Default::default() };
    app.raw_input_hook(ctx, &mut input);
    let mut frame = eframe::Frame::_new_kittest();
    let mut output = ctx.run_ui(input, |ui| {
        app.logic(ui.ctx(), &mut frame);
        app.ui(ui, &mut frame);
    });
    output.textures_delta.clear();
    for (id, out) in &output.viewport_output {
        apply(&mut windows.borrow_mut(), *id, &out.commands);
    }
}

/// An 800 x 1200 document in a small floating window on a 1920 x 1080 screen, Resize Windows to Fit `resizes`.
pub(super) fn floating(resizes: bool) -> (Box<PhotocraftApp>, Context, Windows) {
    floating_at_scale(resizes, 1.0)
}

/// [`floating`] with the Interface UI Scale's zoom factor `zoom` on the context: egui points are then `zoom` times
/// smaller than the desktop's own points the window and the screen are measured in.
fn floating_at_scale(resizes: bool, zoom: f32) -> (Box<PhotocraftApp>, Context, Windows) {
    // A fresh window system: the main window has the keyboard and no keys are queued, whatever an earlier setup on
    // this thread sent to its floating window.
    FLOATING_FOCUSED.set(false);
    FLOATING_EVENTS.with_borrow_mut(Vec::clear);
    let ctx = Context::default();
    let system = FakeSystem::new();
    system.set_monitors(vec![
        Monitor::new(MonitorKey::new("screen", SCREEN), [0, 0], SCREEN, 1.0),
        Monitor::new(MonitorKey::new("second screen", SCREEN), [1920, 0], SCREEN, 1.0),
    ]);
    let spec = craft::ui::runtime::InstallSpec::new(craft::host::target::ShellInfo::default(), Arc::new(system));
    craft::ui::runtime::install(&ctx, spec).expect("a fresh context takes the runtime");
    PhotocraftApp::setup_context(&ctx, Default::default());
    ctx.set_embed_viewports(false);
    let mut session = photocraft_engine::Session::new();
    session.execute("prefs.set", json!({"path": "general.animatedZoom", "value": false})).unwrap();
    session.execute("prefs.set", json!({"path": "general.zoomResizesWindows", "value": resizes})).unwrap();
    // The runtime sets the context's zoom factor from this before each frame.
    session.execute("prefs.set", json!({"path": "interface.uiScale", "value": format!("{}", (zoom * 100.0).round() as u32)})).unwrap();
    session.execute("file.new", json!({"name": "tall", "width": 800, "height": 1200})).unwrap();
    let mut app = PhotocraftApp::with_context(ctx.clone(), session, Default::default());
    let windows = native_windows();
    for _ in 0..3 {
        pass(&mut app, &ctx, &windows);
    }
    crate::menus::invoke(&mut app, &ctx, "window.arrange.floatAllInWindows", json!({})).unwrap();
    for _ in 0..6 {
        pass(&mut app, &ctx, &windows);
    }
    (app, ctx, windows)
}

pub(super) fn window_rect(app: &PhotocraftApp, windows: &Windows) -> Rect {
    assert_eq!(app.ui.document_windows.floating.len(), 1, "the document floats");
    *windows.borrow().values().next().expect("the document's window opened")
}

fn run(app: &mut PhotocraftApp, ctx: &Context, windows: &Windows, command: &str) {
    crate::menus::invoke(app, ctx, command, json!({})).unwrap();
    for _ in 0..8 {
        pass(app, ctx, windows);
    }
}

#[test]
fn fit_and_fill_size_the_floating_window_to_the_result_with_the_preference_on_and_off() {
    for resizes in [true, false] {
        let (mut app, ctx, windows) = floating(resizes);
        // Float All opens the window about as large as the fitted image, so the user shrinks it to a small window first.
        let opened = window_rect(&app, &windows);
        *windows.borrow_mut().values_mut().next().unwrap() = Rect::from_min_size(opened.min, vec2(320.0, 260.0));
        for _ in 0..6 {
            pass(&mut app, &ctx, &windows);
        }
        let small = window_rect(&app, &windows);
        let screen = vec2(SCREEN[0] as f32, SCREEN[1] as f32);

        run(&mut app, &ctx, &windows, "view.fitOnScreen");
        let fitted = window_rect(&app, &windows);
        assert!(fitted.height() > small.height(), "resizes={resizes}: Fit Screen grew the window to the image: {small:?} -> {fitted:?}");
        assert!(fitted.width() < fitted.height(), "resizes={resizes}: a tall image gives a tall window: {fitted:?}");
        assert!(fitted.height() < screen.y, "resizes={resizes}: inside the free area: {fitted:?}");
        let screen_rect = Rect::from_min_size(Pos2::ZERO, screen);
        assert!(screen_rect.contains_rect(fitted), "resizes={resizes}: the grown window stays on the screen: {fitted:?}");
        assert_eq!(fitted.min.x, small.min.x, "resizes={resizes}: its left edge stays while the new width fits");
        assert!(fitted.min.y <= small.min.y, "resizes={resizes}: it moves up, never down, to stay on the screen");
        let fit_zoom = app.ui.views[0].zoom;

        run(&mut app, &ctx, &windows, "view.fillScreen");
        let filled = window_rect(&app, &windows);
        assert!(
            filled.width() > fitted.width() && filled.height() >= fitted.height(),
            "resizes={resizes}: Fill Screen took the free area: {fitted:?} -> {filled:?}"
        );
        assert!(screen_rect.contains_rect(filled), "resizes={resizes}: the filled window stays on the screen: {filled:?}");
        assert!(app.ui.views[0].zoom > fit_zoom, "resizes={resizes}: Fill Screen magnifies past Fit Screen");
    }
}

#[test]
fn fit_and_fill_stay_inside_the_main_document_area() {
    for scale in [1.0, 1.25, 2.0] {
        for from_menu in [false, true] {
            let (mut app, ctx, windows) = floating_at_scale(false, scale);
            let area = app
                .document_arrange_area
                .expect("the main window lays out its document area even with all documents floating")
                .translate(APP_ORIGIN.to_vec2() / scale);
            let zoom = |app: &mut PhotocraftApp, command| {
                if from_menu {
                    assert_eq!(crate::shortcut_dispatch::fire_bridged(&ctx, command), Some(true), "the View menu reaches the floating canvas");
                    for _ in 0..8 {
                        pass(app, &ctx, &windows);
                    }
                } else {
                    run(app, &ctx, &windows, command);
                }
            };

            zoom(&mut app, "view.fitOnScreen");
            let fitted = window_rect(&app, &windows);
            let fit_zoom = app.ui.views[0].zoom;
            assert!(area.expand(1.0).contains_rect(fitted), "Fit Screen places {fitted:?} inside {area:?} at scale {scale}");
            assert!(fitted.width() < area.width(), "Fit Screen leaves side room for the tall image");

            zoom(&mut app, "view.fillScreen");
            let filled = window_rect(&app, &windows);
            assert!(area.expand(1.0).contains_rect(filled), "Fill Screen places {filled:?} inside {area:?} at scale {scale}");
            assert!(filled.expand(1.0).contains_rect(area), "Fill Screen uses all of {area:?}, got {filled:?}");
            assert!(app.ui.views[0].zoom > fit_zoom, "Fill Screen magnifies past Fit Screen");
        }
    }
}

fn move_to_second_monitor(app: &mut PhotocraftApp, ctx: &Context, windows: &Windows) -> Rect {
    let scale = ctx.zoom_factor();
    let second_origin = Pos2::new(SCREEN[0] as f32 / scale, 0.0);
    let initial = window_rect(app, windows);
    *windows.borrow_mut().values_mut().next().unwrap() = initial.translate(second_origin.to_vec2());
    pass(app, ctx, windows);
    Rect::from_min_size(second_origin, vec2(SCREEN[0] as f32, SCREEN[1] as f32) / scale)
}

/// #27773: with a transform box larger than the image, Fit Screen sizes the window to the image and the box.
#[test]
fn fit_screen_sizes_the_floating_window_to_the_transform_box_too() {
    let (mut app, ctx, windows) = floating(false);
    for (command, params) in [
        ("image.canvasSize", json!({"width": 3200, "height": 1200, "anchor": "topLeft"})),
        ("layer.new.layer", json!({})),
        ("edit.fill", json!({"contents": "color", "color": "#28a046"})),
        ("image.canvasSize", json!({"width": 800, "height": 1200, "anchor": "topLeft"})),
    ] {
        app.run(command, params).unwrap();
    }
    app.ui.tool_options.move_show_transform = false;
    run(&mut app, &ctx, &windows, "view.fitOnScreen");
    let image = window_rect(&app, &windows);
    assert!(image.width() < image.height(), "without a box the window is as tall as the image: {image:?}");

    run(&mut app, &ctx, &windows, "edit.freeTransform");
    run(&mut app, &ctx, &windows, "view.fitOnScreen");
    let boxed = window_rect(&app, &windows);
    // The image stays centred, so the window spans the box's far edge on both sides of the image's middle.
    let reach = 2.0 * (3200.0 - 400.0) * app.ui.views[0].zoom / ctx.pixels_per_point();
    assert!(boxed.width() > reach, "the window holds the box: {boxed:?}, {reach} wide");
    assert!(boxed.width() > boxed.height(), "a wide box gives a wide window: {boxed:?}");
}

#[test]
fn fill_screen_keeps_a_floating_document_on_its_other_monitor() {
    let (mut app, ctx, windows) = floating(false);
    let second_screen = move_to_second_monitor(&mut app, &ctx, &windows);
    run(&mut app, &ctx, &windows, "view.fillScreen");
    let filled = window_rect(&app, &windows);
    assert!(second_screen.expand(1.0).contains_rect(filled), "the resized window remains on its second monitor: {filled:?}");
    assert!(filled.width() > APP_SIZE.x, "the document can use the second monitor's work area: {filled:?}");
}

#[test]
fn fill_screen_keeps_the_monitor_cap_for_a_group_of_tabs() {
    let (mut app, ctx, windows) = floating(false);
    app.run("file.new", json!({"name": "another tab", "width": 800, "height": 1200})).unwrap();
    app.sync_views();
    assert_eq!(app.ui.document_windows.floating[0].0.documents.len(), 2);
    pass(&mut app, &ctx, &windows);

    run(&mut app, &ctx, &windows, "view.fillScreen");
    let filled = window_rect(&app, &windows);
    assert!(filled.width() > APP_SIZE.x, "the grouped window can use the monitor's work area: {filled:?}");
}

/// The view (zoom) and the window after `commands` are asked of a fresh floating window with the preference off, all
/// before the next pass.
fn after_queued(commands: &[&str]) -> (f32, Rect) {
    let (mut app, ctx, windows) = floating(false);
    for command in commands {
        crate::menus::invoke(&mut app, &ctx, command, json!({})).unwrap();
    }
    for _ in 0..8 {
        pass(&mut app, &ctx, &windows);
    }
    (app.ui.views[0].zoom, window_rect(&app, &windows))
}

/// Fit Screen then Fill Screen queued together end as Fill Screen, whose window is the bigger one.
#[test]
fn the_last_of_two_queued_requests_decides() {
    let (fit_zoom, fit) = after_queued(&["view.fitOnScreen"]);
    let (both_zoom, both) = after_queued(&["view.fitOnScreen", "view.fillScreen"]);
    let (fill_zoom, fill) = after_queued(&["view.fillScreen"]);
    assert!(both_zoom > fit_zoom, "Fill Screen was not turned back into Fit Screen: {fit_zoom} vs {both_zoom}");
    assert_eq!((both_zoom, both), (fill_zoom, fill), "the pair ends as Fill Screen alone does; Fit Screen alone was {fit:?}");
}

/// A request after a Fit Screen stays effective: Actual Pixels is not undone by sizing the window for the Fit.
#[test]
fn a_later_actual_pixels_is_not_undone_by_an_earlier_fit() {
    let (fit_zoom, _) = after_queued(&["view.fitOnScreen"]);
    let (actual_zoom, actual) = after_queued(&["view.actualPixels"]);
    let (both_zoom, both) = after_queued(&["view.fitOnScreen", "view.actualPixels"]);
    assert_ne!(both_zoom, fit_zoom, "the view is not the fitted one");
    assert_eq!((both_zoom, both), (actual_zoom, actual), "the pair ends as Actual Pixels alone does");
}

#[test]
fn a_later_actual_pixels_also_takes_precedence_for_routed_commands() {
    let (mut app, ctx, windows) = floating(false);
    let initial = window_rect(&app, &windows);
    for command in ["view.fitOnScreen", "view.actualPixels"] {
        assert_eq!(crate::shortcut_dispatch::fire_bridged(&ctx, command), Some(true));
    }
    for _ in 0..8 {
        pass(&mut app, &ctx, &windows);
    }
    assert_eq!(app.ui.views[0].zoom, 1.0, "Actual Pixels determines the zoom");
    assert_eq!(window_rect(&app, &windows), initial, "Fit does not resize the window");
}

/// On the other monitor, the window uses the monitor's work area in points at the interface scale.
#[test]
fn the_interface_scale_does_not_change_the_window_fit_screen_gives_on_the_other_monitor() {
    let fitted = |zoom: f32| {
        let (mut app, ctx, windows) = floating_at_scale(false, zoom);
        let screen = move_to_second_monitor(&mut app, &ctx, &windows);
        run(&mut app, &ctx, &windows, "view.fitOnScreen");
        let fitted = window_rect(&app, &windows);
        assert!(screen.expand(1.0).contains_rect(fitted), "the window stays on its monitor at scale {zoom}: {fitted:?}");
        fitted
    };
    let (plain, scaled) = (fitted(1.0), fitted(2.0));
    assert!((scaled.height() * 2.0 - plain.height()).abs() <= 0.05 * plain.height(), "the same height on the desktop: {plain:?} vs {scaled:?}");
    assert!((scaled.width() * 2.0 - plain.width()).abs() <= 0.15 * plain.width(), "about the same width on the desktop: {plain:?} vs {scaled:?}");
}
