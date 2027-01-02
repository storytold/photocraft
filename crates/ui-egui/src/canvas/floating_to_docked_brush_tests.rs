//! #35459: when both a floating window and a fixed (docked) window are open and focus is on the
//! floating window, clicking or dragging with the Brush tool on the fixed window must activate the
//! fixed window before the tool runs, so brush input lands in the fixed window and leaves the
//! floating window untouched.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use craft::behavior::kurbo::Point;
use craft::ui::canvas::ToolHost;
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, ViewportId, pos2, vec2};
use egui_kittest::Harness;
use serde_json::json;

use super::super::document_display::CanvasHost;
use super::super::document_windows::{activate_view, active_key, host_of, views_of};
use super::super::strokes::live_stroke;
use crate::state::{Tool, ViewKey};
use crate::{PhotocraftApp, Services};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const MAIN: egui::Vec2 = vec2(1200.0, 800.0);

fn floating_rect(x: f32, y: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(320.0, 260.0))
}

fn green_at(app: &PhotocraftApp, doc_idx: usize, x: i32, y: i32) -> f32 {
    let st = &app.session.documents()[doc_idx];
    let layer = st.active_layer.expect("document has an active layer");
    st.doc.layer(layer).expect("layer exists").surface().expect("raster layer").sample_channel(x, y, 1)
}

fn is_white_everywhere(app: &PhotocraftApp, doc_idx: usize) -> bool {
    let st = &app.session.documents()[doc_idx];
    let layer = st.active_layer.expect("document has an active layer");
    let surface = st.doc.layer(layer).expect("layer exists").surface().expect("raster layer");
    let size = st.doc.size;
    (0..size.height as i32).step_by(4).all(|y| (0..size.width as i32).step_by(4).all(|x| surface.sample_channel(x, y, 1) > 0.99))
}

fn doc_to_screen(h: &AppHarness, host: CanvasHost, x: f64, y: f64) -> Pos2 {
    let space = ToolHost::shown_space(&h.ctx, host.canvas_id()).expect("canvas is shown");
    let pos = space.view.to_screen(Point::new(x, y));
    assert!(space.view.rect.contains(pos), "{pos:?} must be inside {:?}", space.view.rect);
    pos
}

fn setup_embedded(float_pos: (f32, f32)) -> (AppHarness, ViewKey, ViewKey) {
    let mut h = Harness::builder().with_size(MAIN).with_pixels_per_point(1.0).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.background_jobs = false;
        app.ui.extras.rulers = false;
        app.ui.panels.context_task_bar = false;
        app.run("file.new", json!({"name": "Fixed", "width": 200, "height": 150, "background": "white"})).unwrap();
        app.run("file.new", json!({"name": "Floating", "width": 200, "height": 150, "background": "white"})).unwrap();
        app.run("tools.setColors", json!({"foreground": "#ff0000", "background": "#ffffff"})).unwrap();
        app.run("tools.setBrush", json!({"brush": {"size": 24.0, "hardness": 1.0, "opacity": 1.0, "flow": 1.0}})).unwrap();
        app.session.tools.brush.smoothing.enabled = false;
        app.ui.tool = Tool::Brush;
        app
    });
    h.run_steps(4);
    let (fixed_key, float_key) = {
        let app = h.state_mut();
        let fixed = views_of(app, app.session.documents()[0].doc.id)[0];
        let float = views_of(app, app.session.documents()[1].doc.id)[0];
        app.ui.document_windows.float(&float, floating_rect(float_pos.0, float_pos.1)).expect("float second doc");
        activate_view(app, float);
        (fixed, float)
    };
    h.run_steps(4);
    assert_eq!(h.state().session.active_index(), Some(1), "floating window starts active");
    assert_eq!(active_key(h.state()), Some(float_key));
    (h, fixed_key, float_key)
}

#[test]
fn clicking_fixed_window_with_brush_while_floating_window_is_active_paints_fixed_only() {
    // Place the floating window in the bottom-right corner so the fixed canvas center is unobstructed.
    let (mut h, fixed_key, _float_key) = setup_embedded((860.0, 500.0));
    let fixed_host = host_of(h.state(), fixed_key).expect("fixed canvas is shown");
    let rev_fixed_before = h.state().session.documents()[0].revision;
    let rev_float_before = h.state().session.documents()[1].revision;

    let click_at = doc_to_screen(&h, fixed_host, 100.0, 75.0);
    h.event(Event::PointerMoved(click_at));
    h.event(Event::PointerButton { pos: click_at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.event(Event::PointerButton { pos: click_at, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);

    assert_eq!(h.state().session.active_index(), Some(0), "fixed window becomes active");
    assert!(h.state().session.documents()[0].revision > rev_fixed_before, "fixed document receives the brush stroke");
    assert!(green_at(h.state(), 0, 100, 75) < 0.2, "fixed document is painted red at click point");
    assert_eq!(h.state().session.documents()[1].revision, rev_float_before, "floating document revision is unchanged");
    assert!(is_white_everywhere(h.state(), 1), "floating document pixels remain untouched");
}

#[test]
fn dragging_brush_on_fixed_window_while_floating_window_is_active_never_starts_live_stroke_on_floating() {
    let (mut h, fixed_key, _float_key) = setup_embedded((860.0, 500.0));
    let fixed_host = host_of(h.state(), fixed_key).expect("fixed canvas is shown");
    let rev_float_before = h.state().session.documents()[1].revision;

    let start = doc_to_screen(&h, fixed_host, 60.0, 75.0);
    let end = doc_to_screen(&h, fixed_host, 140.0, 75.0);

    // Press down on the fixed canvas and inspect immediately after the press frame (before release).
    h.event(Event::PointerMoved(start));
    h.event(Event::PointerButton { pos: start, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);

    assert_eq!(h.state().session.active_index(), Some(0), "fixed window becomes active on press");
    assert!(live_stroke(h.state(), 1).is_none(), "floating window must not receive a live brush stroke");

    // Drag and release on the fixed canvas.
    h.event(Event::PointerMoved(end));
    h.run_steps(1);
    assert!(live_stroke(h.state(), 1).is_none(), "floating window must stay free of live strokes during drag");

    h.event(Event::PointerButton { pos: end, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);

    assert_eq!(h.state().session.active_index(), Some(0));
    assert!(green_at(h.state(), 0, 60, 75) < 0.2, "fixed document is painted at drag start");
    assert!(green_at(h.state(), 0, 140, 75) < 0.2, "fixed document is painted at drag end");
    assert_eq!(h.state().session.documents()[1].revision, rev_float_before, "floating document revision is unchanged");
    assert!(is_white_everywhere(h.state(), 1), "floating document pixels remain untouched");
}

#[test]
fn clicking_overlapping_floating_window_keeps_floating_window_active_and_paints_it() {
    // Place the floating window over the center of the main window, overlapping the fixed canvas.
    let (mut h, _fixed_key, float_key) = setup_embedded((440.0, 260.0));
    let float_host = host_of(h.state(), float_key).expect("floating canvas is shown");
    let rev_fixed_before = h.state().session.documents()[0].revision;

    let click_at = doc_to_screen(&h, float_host, 100.0, 75.0);
    h.event(Event::PointerMoved(click_at));
    h.event(Event::PointerButton { pos: click_at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.event(Event::PointerButton { pos: click_at, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);

    assert_eq!(h.state().session.active_index(), Some(1), "floating window stays active when clicked over the fixed canvas");
    assert!(green_at(h.state(), 1, 100, 75) < 0.2, "floating document receives the brush stroke");
    assert_eq!(h.state().session.documents()[0].revision, rev_fixed_before, "fixed document underneath is untouched");
    assert!(is_white_everywhere(h.state(), 0), "fixed document pixels remain untouched");
}

/// Multi-viewport OS floating window host (mirrors `document_window_input_tests`).
#[derive(Default)]
struct MultiViewportHost {
    viewports: Vec<ViewportId>,
    focused: Option<ViewportId>,
    events: HashMap<ViewportId, Vec<Event>>,
    time: f64,
}

impl MultiViewportHost {
    fn infos(&self) -> egui::ViewportIdMap<egui::ViewportInfo> {
        let info = |rect: Rect, focused: bool| egui::ViewportInfo {
            inner_rect: Some(rect),
            outer_rect: Some(rect),
            focused: Some(focused),
            native_pixels_per_point: Some(1.0),
            ..Default::default()
        };
        let os_rect = Rect::from_min_size(pos2(1260.0, 80.0), vec2(500.0, 420.0));
        let root_focused = self.focused.is_none() || self.focused == Some(ViewportId::ROOT);
        let children = self.viewports.iter().map(|&id| (id, info(os_rect, self.focused == Some(id))));
        std::iter::once((ViewportId::ROOT, info(Rect::from_min_size(Pos2::ZERO, MAIN), root_focused))).chain(children).collect()
    }

    fn render(host: &RefCell<Self>, ctx: &egui::Context, mut viewport: egui::ImmediateViewport<'_>) {
        let id = viewport.ids.this;
        let input = {
            let mut host = host.borrow_mut();
            if !host.viewports.contains(&id) {
                host.viewports.push(id);
                host.focused = Some(id);
            }
            let focused = host.focused == Some(id);
            egui::RawInput {
                viewport_id: id,
                viewports: host.infos(),
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(500.0, 420.0))),
                events: host.events.remove(&id).unwrap_or_default(),
                focused,
                time: Some(host.time),
                ..Default::default()
            }
        };
        let mut full = ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui));
        full.textures_delta.clear();
    }
}

#[test]
fn clicking_fixed_window_in_multi_viewport_mode_while_os_floating_window_is_focused_paints_fixed_only() {
    let host = Rc::new(RefCell::new(MultiViewportHost::default()));
    let shared = host.clone();
    egui::Context::set_immediate_viewport_renderer(move |ctx, viewport| MultiViewportHost::render(&shared, ctx, viewport));

    let mut h = Harness::builder().with_size(MAIN).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        super::super::testing::not_a_mac(&cc.egui_ctx);
        cc.egui_ctx.set_embed_viewports(false);
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.background_jobs = false;
        app.ui.extras.rulers = false;
        app.ui.panels.context_task_bar = false;
        app.run("file.new", json!({"name": "Fixed", "width": 200, "height": 150, "background": "white"})).unwrap();
        app.run("file.new", json!({"name": "Floating", "width": 200, "height": 150, "background": "white"})).unwrap();
        app.run("tools.setColors", json!({"foreground": "#ff0000", "background": "#ffffff"})).unwrap();
        app.run("tools.setBrush", json!({"brush": {"size": 24.0, "hardness": 1.0, "opacity": 1.0, "flow": 1.0}})).unwrap();
        app.session.tools.brush.smoothing.enabled = false;
        app.ui.tool = Tool::Brush;
        app
    });

    let step = |h: &mut AppHarness, host: &RefCell<MultiViewportHost>, n: usize| {
        for _ in 0..n {
            let infos = {
                let mut host = host.borrow_mut();
                host.time += 1.0 / 60.0;
                host.infos()
            };
            let input = h.input_mut();
            input.focused = infos[&ViewportId::ROOT].focused == Some(true);
            input.viewports = infos;
            h.step();
        }
    };

    step(&mut h, &host, 3);
    let (fixed_key, float_key) = {
        let app = h.state_mut();
        let fixed = views_of(app, app.session.documents()[0].doc.id)[0];
        let float = views_of(app, app.session.documents()[1].doc.id)[0];
        app.ui.document_windows.float(&float, Rect::from_min_size(pos2(1260.0, 80.0), vec2(500.0, 420.0))).expect("float doc");
        (fixed, float)
    };
    step(&mut h, &host, 3);
    activate_view(h.state_mut(), float_key);
    step(&mut h, &host, 3);
    assert_eq!(host.borrow().viewports.len(), 1, "one native floating OS window");
    assert_eq!(h.state().session.active_index(), Some(1), "floating window is active");

    let fixed_host = host_of(h.state(), fixed_key).expect("fixed canvas is shown");
    let rev_float_before = h.state().session.documents()[1].revision;
    let start = doc_to_screen(&h, fixed_host, 70.0, 75.0);
    let end = doc_to_screen(&h, fixed_host, 130.0, 75.0);

    // Click-through on the main window while OS focus is still transitioning from the floating window.
    h.event(Event::PointerMoved(start));
    h.event(Event::PointerButton { pos: start, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    step(&mut h, &host, 1);

    assert_eq!(h.state().session.active_index(), Some(0), "fixed window becomes active on press");
    assert!(live_stroke(h.state(), 1).is_none(), "floating OS window must not receive a live brush stroke");

    // OS focus moves to the main window as the drag continues and finishes.
    host.borrow_mut().focused = Some(ViewportId::ROOT);
    h.event(Event::PointerMoved(end));
    step(&mut h, &host, 1);
    h.event(Event::PointerButton { pos: end, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    step(&mut h, &host, 3);

    assert_eq!(h.state().session.active_index(), Some(0));
    assert!(green_at(h.state(), 0, 70, 75) < 0.2, "fixed document is painted at drag start");
    assert!(green_at(h.state(), 0, 130, 75) < 0.2, "fixed document is painted at drag end");
    assert_eq!(h.state().session.documents()[1].revision, rev_float_before, "floating document revision is unchanged");
    assert!(is_white_everywhere(h.state(), 1), "floating document pixels remain untouched");
}
