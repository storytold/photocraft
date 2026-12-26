//! #27191: with Zoom All Windows on, the other views zoom by the clicked view's factor, not by one stop of their own.

use craft::behavior::canvas::ZoomScheme;
use craft::ui::canvas::ToolHost;
use egui::{Event, Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use serde_json::json;

use crate::canvas::document_display::CanvasHost;
use crate::state::{Tool, ViewKey};
use crate::{PhotocraftApp, Services};

type Window = Harness<'static, Box<PhotocraftApp>>;

/// The last document is the active one, so its view is the clicked one.
const CLICKED: usize = 2;

/// Three 2000 × 1500 documents side by side at `zooms`, the Zoom tool selected and Zoom All Windows on, on a display with `ppp`
/// device pixels per point.
fn window(zooms: [f32; 3], animated: bool, ppp: f32) -> Window {
    // At the default step time a press of two steps is a hold with Animated Zoom on, not a click.
    let builder = Harness::builder().with_size(vec2(1500.0, 900.0)).with_pixels_per_point(ppp).with_step_dt(1.0 / 60.0);
    let mut window = builder.build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.background_jobs = false;
        for name in ["b", "c", "clicked"] {
            app.run("file.new", json!({"width": 2000, "height": 1500, "name": name})).unwrap();
        }
        app.ui.tool = Tool::Zoom;
        app.ui.tool_options.zoom_all_windows = true;
        app.session.prefs.edit(|prefs| prefs.general.animated_zoom = animated);
        app
    });
    window.run_steps(6);
    let ctx = window.ctx.clone();
    // The harness, and a machine with reduced motion, ease nothing: Animated Zoom needs the usual motion here.
    ctx.all_styles_mut(|style| style.animation_time = egui::Style::default().animation_time);
    craft::ui::testing::style::report_os_reduced_motion(&ctx, false);
    crate::menus::invoke(window.state_mut(), &ctx, "window.arrange.threeUpVertical", json!({})).unwrap();
    window.run_steps(6);
    for (view, zoom) in window.state_mut().ui.views.iter_mut().zip(zooms) {
        view.zoom = zoom;
        view.center = [1000.0, 750.0];
        view.clear_pending();
    }
    window.run_steps(4);
    assert_eq!(window.state().session.active_index(), Some(CLICKED));
    window
}

fn zooms(window: &Window) -> [f32; 3] {
    let views = &window.state().ui.views;
    [views[0].zoom, views[1].zoom, views[CLICKED].zoom]
}

/// A click without movement at the centre of the active tile.
fn click(window: &mut Window, modifiers: Modifiers) {
    let pos = ToolHost::shown_space(&window.ctx, CanvasHost::main(CLICKED).canvas_id()).expect("the active tile is shown").view.rect.center();
    window.event(Event::ModifiersChanged(modifiers));
    window.hover_at(pos);
    window.run_steps(2);
    window.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, modifiers });
    window.run_steps(2);
    window.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers });
    window.run_steps(3);
    window.event(Event::ModifiersChanged(Modifiers::NONE));
    window.run_steps(2);
}

fn assert_zooms(window: &Window, want: [f32; 3], step: &str) {
    let got = zooms(window);
    assert!(got.iter().zip(want).all(|(got, want)| (got - want).abs() < 1e-3), "{step}: {got:?}, wanted {want:?}");
}

#[test]
fn the_other_views_zoom_by_the_clicked_views_factor() {
    for (animated, ppp) in [(false, 1.0), (true, 2.0)] {
        // The measured windows B, C and the clicked A.
        let mut window = window([0.5, 2.0 / 3.0, 0.25], animated, ppp);
        click(&mut window, Modifiers::NONE);
        assert_zooms(&window, [2.0 / 3.0, 8.0 / 9.0, 1.0 / 3.0], "a click, x 4/3");
        click(&mut window, Modifiers::ALT);
        assert_zooms(&window, [0.5, 2.0 / 3.0, 0.25], "Alt+click, x 3/4");
        click(&mut window, Modifiers::ALT);
        assert_zooms(&window, [1.0 / 3.0, 4.0 / 9.0, 1.0 / 6.0], "Alt+click again, x 2/3");
        for view in &window.state().ui.views[..CLICKED] {
            assert_eq!(view.center, [1000.0, 750.0], "the other views zoom about their own centre");
        }
    }
}

#[test]
fn a_view_that_would_pass_its_limit_stops_there() {
    let scheme = ZoomScheme::PHOTOSHOP;
    let (least, most) = (scheme.min(craft::behavior::kurbo::Size::new(2000.0, 1500.0)) as f32, scheme.max_device() as f32);
    let mut zoomed_in = window([most * 0.9, 0.5, 0.25], false, 1.0);
    click(&mut zoomed_in, Modifiers::NONE);
    assert_eq!(zooms(&zoomed_in)[0], most);
    let mut zoomed_out = window([least * 1.1, 0.5, 0.25], false, 1.0);
    click(&mut zoomed_out, Modifiers::ALT);
    assert_eq!(zooms(&zoomed_out)[0], least);
}

/// One document docked at 66.67 %, and a New Window (3) of it, the pressed one, at 25 %.
fn docked_and_window() -> (Box<PhotocraftApp>, ViewKey) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 2000, "height": 1500})).unwrap();
    app.sync_views();
    app.ui.tool_options.zoom_all_windows = true;
    let doc = app.session.documents()[0].doc.id;
    let (docked, own) = (ViewKey::first(doc), ViewKey { doc, view: 3 });
    let group = |id: u64, key: ViewKey| {
        let mut group = craft::behavior::dock::DocumentGroup::new(id, vec![key]);
        group.shown = Some(key);
        group
    };
    let area = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(300.0, 200.0));
    app.ui.document_windows.docked = vec![group(0, docked)];
    app.ui.document_windows.floating = vec![(group(3, own), area)];
    app.ui.views[0].zoom = 2.0 / 3.0;
    app.ui.views[0].clear_pending();
    let mut clicked = app.ui.views[0].clone();
    clicked.zoom = 0.25;
    app.ui.extra_views.insert(own, clicked);
    app.last_canvas_rect = area;
    (app, docked)
}

#[test]
fn a_scrub_in_a_new_window_zooms_the_docked_view_by_that_windows_factor() {
    use craft::behavior::CanvasView;
    let (mut app, _) = docked_and_window();
    let area = app.last_canvas_rect;
    let next = CanvasView::new(area, craft::behavior::kurbo::Point::new(1000.0, 750.0), CanvasView::points_per_unit(1.0 / 3.0, app.ctx().pixels_per_point()));
    let mut response = craft::ui::canvas::ToolHostResponse::default();
    (response.view, response.zoom) = (Some(next), Some(craft::ui::canvas::ViewZoom::Scrub));
    // The docked view follows behind the Home screen too, as in a hidden tab.
    for home in [None, Some(app.session.documents().len())] {
        app.ui.chrome.home = home;
        app.ui.views[0].zoom = 2.0 / 3.0;
        super::follow(&mut app, &mut None, super::Source::Window(3), &response, None, true);
        assert!((app.ui.views[0].zoom - 8.0 / 9.0).abs() < 1e-3, "Home {home:?}, x 4/3: {}", app.ui.views[0].zoom);
    }
}

#[test]
fn a_zoom_rectangle_in_a_window_on_another_display_keeps_the_docked_views_scale() {
    use craft::behavior::kurbo::{Point, Size};
    use egui::{Pos2, Rect};
    let (mut app, docked) = docked_and_window();
    let ctx = app.ctx().clone();
    let view = app.ui.views[0].clone();
    let frame = |app: &mut PhotocraftApp, ppp: f32, shows: bool| {
        let mut input = egui::RawInput::default();
        input.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(ppp);
        let mut out = ctx.run_ui(input, |ui| {
            if shows {
                let rect = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0));
                crate::canvas::canvas_view(app, ui, CanvasHost::main(0), rect, view.clone(), true);
            }
        });
        out.textures_delta.clear();
    };
    // The docked canvas is on a display with 2 device pixels per point, the window with the press on one with 1.
    frame(&mut app, 2.0, true);
    frame(&mut app, 1.0, false);
    assert_eq!(ctx.pixels_per_point(), 1.0);
    let canvas = super::super::document_windows::host_of(&app, docked).expect("the docked view is shown").canvas_id();
    let room = ToolHost::shown_space(&ctx, canvas).expect("its canvas ran").view.rect.size();
    super::frame(&mut app, super::Source::Window(3), Point::new(1000.0, 750.0), Size::new(200.0, 100.0), true);
    let want = (room.x / 200.0).max(room.y / 100.0) * 2.0;
    assert!((app.ui.views[0].zoom / want - 1.0).abs() < 1e-3, "{} is not {want}", app.ui.views[0].zoom);
}

/// Runs one pass with Zoom In queued on the clicked view and the primary button's `events` in it: straight into the
/// pass's input, as the harness gives each event it is sent a pass of its own.
fn pass_with_zoom_in(window: &mut Window, pos: egui::Pos2, events: &[bool]) {
    window.state_mut().ui.views[CLICKED].request(craft::ui::canvas::ViewCommands::ZoomIn);
    let button = |&pressed: &bool| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    window.input_mut().events.extend(events.iter().map(button));
    window.step();
    window.run_steps(30);
}

#[test]
fn a_zoom_command_in_the_pass_of_a_click_stays_in_its_own_view() {
    for (animated, press_before) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut window = window([0.5, 2.0 / 3.0, 0.25], animated, 1.0);
        let pos = ToolHost::shown_space(&window.ctx, CanvasHost::main(CLICKED).canvas_id()).expect("the active tile is shown").view.rect.center();
        window.hover_at(pos);
        window.run_steps(2);
        if press_before {
            window.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
            window.run_steps(2);
            pass_with_zoom_in(&mut window, pos, &[false]);
        } else {
            pass_with_zoom_in(&mut window, pos, &[true, false]);
        }
        // Zoom In takes the clicked view from 25 % to 33.3 % and the click goes on from there to 50 %, x 3/2. Only a click
        // pressed before a command that does not ease steps from the 25 % it was pressed at, x 4/3.
        let (clicked, factor) = if press_before && !animated { (1.0 / 3.0, 4.0 / 3.0) } else { (0.5, 1.5) };
        assert_zooms(&window, [0.5 * factor, 2.0 / 3.0 * factor, clicked], &format!("animated {animated}, pressed before {press_before}"));
    }
}

#[test]
fn a_zoom_command_in_the_pass_a_rectangle_zooms_out_stays_in_its_own_view() {
    let mut window = window([0.5, 2.0 / 3.0, 0.25], false, 1.0);
    window.state_mut().ui.tool_options.zoom_scrubby = false;
    let pos = ToolHost::shown_space(&window.ctx, CanvasHost::main(CLICKED).canvas_id()).expect("the active tile is shown").view.rect.center();
    window.event(Event::ModifiersChanged(Modifiers::ALT));
    window.hover_at(pos);
    window.run_steps(2);
    window.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::ALT });
    window.run_steps(2);
    let end = pos + vec2(60.0, 40.0);
    window.hover_at(end);
    window.run_steps(2);
    window.state_mut().ui.views[CLICKED].request(craft::ui::canvas::ViewCommands::ZoomIn);
    window.input_mut().events.push(Event::PointerButton { pos: end, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::ALT });
    window.step();
    window.run_steps(3);
    // Zoom In takes the clicked view from 25 % to 33.3 %, and the rectangle steps out from there, x 3/4.
    assert_zooms(&window, [0.375, 0.5, 0.25], "a rectangle that zooms out");
}
