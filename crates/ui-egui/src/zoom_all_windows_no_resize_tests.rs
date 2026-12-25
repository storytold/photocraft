//! #27192: with the Zoom tool's Zoom All Windows on, a click zooms every shown document and resizes no floating window,
//! although Resize Windows to Fit is on. Real pointer input through floating OS windows on a stand-in window system.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft::behavior::{CanvasView, Monitor, MonitorKey};
use craft::ui::canvas::ToolHost;
use craft::ui::shell::ScreenMode;
use craft::window::system::FakeSystem;
use egui::{
    Context, Event, FullOutput, ImmediateViewport, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2, ViewportCommand, ViewportId, ViewportIdMap,
    ViewportInfo, pos2,
};
use serde_json::json;

use super::{CanvasHost, window_id};
use crate::PhotocraftApp;
use crate::state::{Tool, ViewKey};

const SCREEN: [u32; 2] = [3840, 2160];
/// The main window, at the origin of the screen.
const MAIN: Vec2 = Vec2::new(1440.0, 900.0);
/// Each floating window as it opens.
const FLOAT: Vec2 = Vec2::new(500.0, 400.0);

type Shared = Rc<RefCell<Os>>;

/// A stand-in window system: it opens the floating windows, hands each its own events and the keyboard, and obeys the
/// size and position commands sent to them.
#[derive(Default)]
struct Os {
    rects: ViewportIdMap<Rect>,
    events: ViewportIdMap<Vec<Event>>,
    focused: Option<ViewportId>,
}

impl Os {
    fn infos(&self) -> ViewportIdMap<ViewportInfo> {
        let root = (ViewportId::ROOT, Rect::from_min_size(Pos2::ZERO, MAIN));
        let focused = self.focused.unwrap_or(ViewportId::ROOT);
        std::iter::once(root)
            .chain(self.rects.iter().map(|(&id, &rect)| (id, rect)))
            .map(|(id, rect)| {
                let info = ViewportInfo {
                    inner_rect: Some(rect),
                    outer_rect: Some(rect),
                    focused: Some(id == focused),
                    native_pixels_per_point: Some(1.0),
                    minimized: Some(false),
                    ..Default::default()
                };
                (id, info)
            })
            .collect()
    }

    fn input(&mut self, id: ViewportId, size: Vec2) -> RawInput {
        RawInput {
            viewport_id: id,
            viewports: self.infos(),
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            focused: self.focused.unwrap_or(ViewportId::ROOT) == id,
            events: self.events.remove(&id).unwrap_or_default(),
            ..Default::default()
        }
    }

    fn obey(&mut self, output: &FullOutput) {
        for (id, viewport) in &output.viewport_output {
            let Some(rect) = self.rects.get_mut(id) else { continue };
            for command in &viewport.commands {
                match command {
                    ViewportCommand::InnerSize(size) => *rect = Rect::from_min_size(rect.min, *size),
                    ViewportCommand::OuterPosition(at) => *rect = Rect::from_min_size(*at, rect.size()),
                    _ => {}
                }
            }
        }
    }

    fn show(shared: &Shared, ctx: &Context, mut viewport: ImmediateViewport<'_>) {
        let id = viewport.ids.this;
        let input = {
            let mut os = shared.borrow_mut();
            let (at, size) = (viewport.builder.position.unwrap_or(pos2(100.0, 100.0)), viewport.builder.inner_size.unwrap_or(FLOAT));
            let size = os.rects.entry(id).or_insert_with(|| Rect::from_min_size(at, size)).size();
            os.input(id, size)
        };
        let mut output = ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui));
        output.textures_delta.clear();
        shared.borrow_mut().obey(&output);
    }
}

struct Desktop {
    app: Box<PhotocraftApp>,
    ctx: Context,
    os: Shared,
    /// The floating windows, in document order.
    windows: Vec<u64>,
}

impl Desktop {
    /// An 800 x 600 document at 50 % in each of 3 floating windows, the first one active, with the Zoom tool.
    /// Resize Windows to Fit is on.
    fn new(animated: bool) -> Self {
        let ctx = Context::default();
        let system = FakeSystem::new();
        system.set_monitors(vec![Monitor::new(MonitorKey::new("screen", SCREEN), [0, 0], SCREEN, 1.0)]);
        let spec = craft::ui::runtime::InstallSpec::new(craft::host::target::ShellInfo::default(), Arc::new(system));
        craft::ui::runtime::install(&ctx, spec).expect("a fresh context takes the runtime");
        PhotocraftApp::setup_context(&ctx, Default::default());
        ctx.set_embed_viewports(false);
        let mut app = PhotocraftApp::with_context(ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.session.prefs.edit(|prefs| {
            prefs.general.animated_zoom = animated;
            prefs.general.zoom_resizes_windows = true;
        });
        for n in 0..3 {
            app.run("file.new", json!({"name": format!("Document {n}"), "width": 800, "height": 600, "background": "white"})).unwrap();
        }
        app.run("document.activate", json!({"document": 0})).unwrap();
        app.sync_views();
        app.ui.tool = Tool::Zoom;
        app.ui.extras.rulers = false;
        app.ui.panels.context_task_bar = false;
        let mut windows = Vec::new();
        for n in 0..3 {
            let view = &mut app.ui.views[n];
            (view.zoom, view.center) = (0.5, [400.0, 300.0]);
            view.clear_pending();
            let key = ViewKey::first(app.session.documents()[n].doc.id);
            let place = Rect::from_min_size(pos2(200.0 + 700.0 * n as f32, 1000.0), FLOAT);
            windows.push(app.ui.document_windows.float(&key, place).expect("the document floats"));
        }
        let os = Shared::default();
        let shared = Rc::clone(&os);
        Context::set_immediate_viewport_renderer(move |ctx, viewport| Os::show(&shared, ctx, viewport));
        let mut desktop = Self { app, ctx, os, windows };
        desktop.passes(8);
        assert_eq!(desktop.os.borrow().rects.len(), 3, "each document has its own window");
        assert_eq!(desktop.zooms(), [0.5; 3], "the documents open at 50 %");
        assert_eq!(desktop.app.session.active_index(), Some(0));
        desktop
    }

    fn passes(&mut self, count: usize) {
        use eframe::App as _;
        for _ in 0..count {
            // The app keeps each window where the window system has moved it by now, as `follow_os_window` does.
            for (window, rect) in &mut self.app.ui.document_windows.floating {
                if let Some(moved) = self.os.borrow().rects.get(&ViewportId::from_hash_of(window_id(window.id))) {
                    *rect = *moved;
                }
            }
            let mut input = self.os.borrow_mut().input(ViewportId::ROOT, MAIN);
            self.app.raw_input_hook(&self.ctx, &mut input);
            let mut frame = eframe::Frame::_new_kittest();
            let mut output = self.ctx.run_ui(input, |ui| {
                self.app.logic(ui.ctx(), &mut frame);
                self.app.ui(ui, &mut frame);
            });
            output.textures_delta.clear();
            self.os.borrow_mut().obey(&output);
        }
    }

    fn viewport(&self, n: usize) -> ViewportId {
        ViewportId::from_hash_of(window_id(self.windows[n]))
    }

    fn send(&mut self, n: usize, events: Vec<Event>) {
        let id = self.viewport(n);
        self.os.borrow_mut().events.entry(id).or_default().extend(events);
    }

    /// The view window `n` drew last.
    fn drawn(&self, n: usize) -> CanvasView {
        let host = CanvasHost { idx: n, window: Some(self.windows[n]), view: 0 };
        ToolHost::shown_space(&self.ctx, host.canvas_id()).expect("the window shows its canvas").view
    }

    /// The point at the middle of the canvas of window `n`, in that window.
    fn middle(&self, n: usize) -> Pos2 {
        self.drawn(n).rect.center()
    }

    /// Whether window `n` is still on its way to its zoom.
    fn eases(&self, n: usize) -> bool {
        (self.drawn(n).zoom - f64::from(self.zooms()[n])).abs() > 1e-3
    }

    fn zooms(&self) -> Vec<f32> {
        self.app.ui.views.iter().map(|view| view.zoom).collect()
    }

    /// Where each floating window stands on the screen.
    fn places(&self) -> Vec<Rect> {
        (0..self.windows.len()).map(|n| self.os.borrow().rects[&self.viewport(n)]).collect()
    }

    /// Clicks the Zoom tool in the middle of window `n`, with `modifiers` held, and waits until the zoom has landed.
    fn click(&mut self, n: usize, modifiers: Modifiers) {
        self.click_and_go_on(n, modifiers);
        self.passes(40);
    }

    fn click_and_go_on(&mut self, n: usize, modifiers: Modifiers) {
        let at = self.middle(n);
        self.os.borrow_mut().focused = Some(self.viewport(n));
        self.send(n, vec![Event::ModifiersChanged(modifiers), Event::PointerMoved(at)]);
        self.passes(2);
        self.send(n, vec![button(at, true, modifiers)]);
        self.passes(1);
        self.send(n, vec![button(at, false, modifiers)]);
        self.passes(1);
        self.send(n, vec![Event::ModifiersChanged(Modifiers::NONE)]);
        self.passes(1);
    }

    /// Clicks the Zoom tool in the main window, which shows the active document in a full-screen mode.
    fn click_full_screen(&mut self) {
        let at = ToolHost::shown_space(&self.ctx, CanvasHost::main(0).canvas_id()).expect("the main window shows the canvas").view.rect.center();
        for event in [Event::PointerMoved(at), button(at, true, Modifiers::NONE), button(at, false, Modifiers::NONE)] {
            self.os.borrow_mut().events.entry(ViewportId::ROOT).or_default().push(event);
            self.passes(2);
        }
        self.passes(10);
    }

    fn screen_mode(&mut self, mode: ScreenMode) {
        self.os.borrow_mut().focused = None;
        self.app.ui.view.screen_mode = mode;
        self.passes(10);
    }

    /// Zoom In by its key in window `n`, with `modifiers` held.
    fn zoom_in_key(&mut self, n: usize, modifiers: Modifiers) {
        self.os.borrow_mut().focused = Some(self.viewport(n));
        let key = |pressed| Event::Key { key: egui::Key::Equals, physical_key: None, pressed, repeat: false, modifiers };
        self.send(n, vec![Event::ModifiersChanged(modifiers), key(true), key(false), Event::ModifiersChanged(Modifiers::NONE)]);
        self.passes(40);
    }

    fn zoom_all(&mut self, on: bool) {
        self.app.ui.tool_options.zoom_all_windows = on;
        self.passes(4);
    }
}

fn button(pos: Pos2, pressed: bool, modifiers: Modifiers) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers }
}

#[test]
fn a_click_with_zoom_all_windows_zooms_every_window_and_resizes_none() {
    for animated in [false, true] {
        for modifiers in [Modifiers::NONE, Modifiers::ALT] {
            let mut desktop = Desktop::new(animated);
            desktop.zoom_all(true);
            let places = desktop.places();
            desktop.click(0, modifiers);
            let zooms = desktop.zooms();
            let case = format!("animated {animated}, {modifiers:?}: {zooms:?}");
            assert!(zooms.iter().all(|zoom| if modifiers.alt { *zoom < 0.5 } else { *zoom > 0.5 }), "{case}");
            assert_eq!(desktop.places(), places, "{case}");
        }
    }
}

#[test]
fn several_clicks_with_zoom_all_windows_keep_every_size() {
    let mut desktop = Desktop::new(false);
    desktop.zoom_all(true);
    let places = desktop.places();
    for _ in 0..3 {
        desktop.click(0, Modifiers::NONE);
    }
    assert!(desktop.zooms().iter().all(|zoom| *zoom > 1.0), "{:?}", desktop.zooms());
    assert_eq!(desktop.places(), places);
}

#[test]
fn without_zoom_all_windows_a_click_resizes_the_active_window_alone() {
    let mut desktop = Desktop::new(false);
    let places = desktop.places();
    desktop.click(0, Modifiers::NONE);
    let after = desktop.places();
    assert_ne!(after[0].size(), places[0].size(), "the clicked window fits its new zoom");
    assert_eq!(after[1..], places[1..]);
}

#[test]
fn turning_zoom_all_windows_off_resizes_nothing_and_the_next_click_does() {
    let mut desktop = Desktop::new(false);
    desktop.zoom_all(true);
    desktop.click(0, Modifiers::NONE);
    let places = desktop.places();
    desktop.zoom_all(false);
    desktop.passes(10);
    assert_eq!(desktop.places(), places, "the checkbox alone resizes nothing");
    desktop.click(0, Modifiers::NONE);
    let after = desktop.places();
    assert_ne!(after[0].size(), places[0].size(), "the next click fits the window");
    assert_eq!(after[1..], places[1..], "the others stay");
}

#[test]
fn a_zoom_key_with_zoom_all_windows_on_still_resizes_its_window() {
    let mut desktop = Desktop::new(false);
    desktop.zoom_all(true);
    desktop.click(0, Modifiers::NONE);
    let places = desktop.places();
    desktop.zoom_in_key(0, Modifiers::COMMAND);
    let after = desktop.places();
    assert_ne!(after[0].size(), places[0].size(), "the click before it leaves nothing behind");
    assert_eq!(after[1..], places[1..]);
}

#[test]
fn a_zoom_key_while_the_click_still_eases_resizes_its_window() {
    // With Resize Windows to Fit off, Ctrl+Alt and the key turn it on for that zoom.
    for (resizes, modifiers) in [(true, Modifiers::COMMAND), (false, Modifiers::COMMAND | Modifiers::ALT)] {
        let mut desktop = Desktop::new(true);
        desktop.app.session.prefs.edit(|prefs| prefs.general.zoom_resizes_windows = resizes);
        desktop.zoom_all(true);
        let places = desktop.places();
        desktop.click_and_go_on(0, Modifiers::NONE);
        assert!((0..3).all(|n| desktop.eases(n)), "the click's zoom is on its way: {:?}", desktop.zooms());
        desktop.zoom_in_key(0, modifiers);
        let after = desktop.places();
        assert_ne!(after[0].size(), places[0].size(), "{modifiers:?}: the key's zoom fits the window");
        assert_eq!(after[1..], places[1..], "{modifiers:?}: the others only had the click's");
    }
}

#[test]
fn a_zoom_in_full_screen_right_after_the_click_fits_the_window_as_before() {
    // The click's zoom has not landed when the full-screen mode hides the windows, with or without another zoom there,
    // which may end where the click's would have.
    for (zoomed_there, back) in [(false, false), (true, false), (true, true)] {
        let mut desktop = Desktop::new(true);
        desktop.zoom_all(true);
        let places = desktop.places();
        desktop.click_and_go_on(0, Modifiers::NONE);
        assert!(desktop.eases(0), "the click's zoom is on its way: {:?}", desktop.zooms());
        let clicked = desktop.zooms()[0];
        desktop.screen_mode(ScreenMode::FullScreenWithMenuBar);
        desktop.zoom_all(false);
        if zoomed_there {
            desktop.click_full_screen();
            desktop.passes(40);
            assert_ne!(desktop.zooms()[0], clicked);
        }
        if back {
            desktop.app.ui.views[0].zoom = clicked;
            desktop.passes(40);
        }
        desktop.screen_mode(ScreenMode::Standard);
        desktop.passes(40);
        let after = desktop.places();
        assert_eq!(after[0].size() != places[0].size(), zoomed_there, "zoomed in full screen {zoomed_there}, back {back}: {:?}", desktop.zooms());
        assert_eq!(after[1..], places[1..]);
    }
}

#[test]
fn a_window_already_at_the_largest_zoom_resizes_with_its_next_zoom() {
    let mut desktop = Desktop::new(false);
    desktop.app.session.prefs.edit(|prefs| prefs.general.zoom_resizes_windows = false);
    desktop.app.ui.views[1].zoom = 128.0;
    desktop.passes(4);
    desktop.app.session.prefs.edit(|prefs| prefs.general.zoom_resizes_windows = true);
    desktop.zoom_all(true);
    desktop.click(0, Modifiers::NONE);
    assert_eq!(desktop.zooms()[1], 128.0, "the click cannot zoom it further");
    let places = desktop.places();
    desktop.app.ui.views[1].zoom = 0.25;
    desktop.passes(6);
    assert_ne!(desktop.places()[1].size(), places[1].size(), "a later zoom of that window fits it");
}

#[test]
fn a_zoom_all_click_in_full_screen_leaves_nothing_behind_for_a_later_zoom() {
    // The windows are hidden in full screen, and back in Standard Screen Mode the active one fits its zoom as before.
    let size_after = |zoom_all: bool| {
        let mut desktop = Desktop::new(false);
        desktop.zoom_all(zoom_all);
        let places = desktop.places();
        desktop.screen_mode(ScreenMode::FullScreenWithMenuBar);
        desktop.click_full_screen();
        desktop.zoom_all(false);
        desktop.click_full_screen();
        assert!(desktop.zooms()[0] > 0.7, "both clicks zoomed: {:?}", desktop.zooms());
        desktop.screen_mode(ScreenMode::Standard);
        assert_ne!(desktop.places()[0].size(), places[0].size(), "Zoom All Windows {zoom_all}: the window fits its zoom");
        desktop.places()[0].size()
    };
    assert_eq!(size_after(true), size_after(false));
}

#[test]
fn a_drag_with_zoom_all_windows_resizes_no_window_also_when_cancelled() {
    for scrubby in [true, false] {
        for cancelled in [false, true] {
            let mut desktop = Desktop::new(false);
            desktop.app.ui.tool_options.zoom_scrubby = scrubby;
            desktop.zoom_all(true);
            let places = desktop.places();
            let at = desktop.middle(0);
            desktop.os.borrow_mut().focused = Some(desktop.viewport(0));
            desktop.send(0, vec![Event::PointerMoved(at)]);
            desktop.passes(2);
            desktop.send(0, vec![button(at, true, Modifiers::NONE)]);
            desktop.passes(1);
            for step in 1..=10 {
                desktop.send(0, vec![Event::PointerMoved(at + Vec2::new(8.0, 5.0) * step as f32)]);
                desktop.passes(1);
            }
            let case = format!("scrubby {scrubby}, cancelled {cancelled}");
            assert_eq!(desktop.zooms().iter().all(|zoom| *zoom > 0.6), scrubby, "{case}: a scrub is live: {:?}", desktop.zooms());
            if cancelled {
                let key = |pressed| Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
                desktop.send(0, vec![key(true), key(false)]);
                desktop.passes(2);
            }
            desktop.send(0, vec![button(at + Vec2::new(80.0, 50.0), false, Modifiers::NONE)]);
            desktop.passes(10);
            let zooms = desktop.zooms();
            assert!(zooms.iter().all(|zoom| if cancelled { *zoom == 0.5 } else { *zoom > 0.6 }), "{case}: {zooms:?}");
            assert_eq!(desktop.places(), places, "{case}");
        }
    }
}
