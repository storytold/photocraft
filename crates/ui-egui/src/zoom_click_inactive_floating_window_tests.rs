//! #27193: the first click of the Zoom tool into an inactive floating window brings its document to the front and does
//! nothing else; the next click zooms. Real pointer input through floating OS windows on a stand-in window system.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft::behavior::{CanvasView, Monitor, MonitorKey};
use craft::ui::canvas::ToolHost;
use craft::window::system::FakeSystem;
use egui::{
    Context, Event, FullOutput, ImmediateViewport, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2, ViewportCommand, ViewportId, ViewportIdMap,
    ViewportInfo, pos2, vec2,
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
    /// The clock of every window, in seconds: each pass of the desktop takes a sixtieth.
    time: f64,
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
            time: Some(self.time),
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
    /// An 800 x 600 document at 50 % in each of 2 floating windows, the first one active, with the Zoom tool.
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
        for n in 0..2 {
            app.run("file.new", json!({"name": format!("Document {n}"), "width": 800, "height": 600, "background": "white"})).unwrap();
        }
        app.run("document.activate", json!({"document": 0})).unwrap();
        app.sync_views();
        app.ui.tool = Tool::Zoom;
        app.ui.extras.rulers = false;
        app.ui.panels.context_task_bar = false;
        let mut windows = Vec::new();
        for n in 0..2 {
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
        assert_eq!(desktop.os.borrow().rects.len(), 2, "each document has its own window");
        assert_eq!(desktop.zooms(), [0.5; 2], "the documents open at 50 %");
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
            self.os.borrow_mut().time += 1.0 / 60.0;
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

    fn zooms(&self) -> Vec<f32> {
        self.app.ui.views.iter().map(|view| view.zoom).collect()
    }

    /// Where each floating window stands on the screen.
    fn places(&self) -> Vec<Rect> {
        (0..self.windows.len()).map(|n| self.os.borrow().rects[&self.viewport(n)]).collect()
    }

    /// Presses and releases at `at` in window `n` a pass apart; the press brings the keyboard to that window.
    fn click_at(&mut self, n: usize, at: Pos2, modifiers: Modifiers) {
        self.send(n, vec![Event::ModifiersChanged(modifiers), Event::PointerMoved(at)]);
        self.passes(2);
        self.os.borrow_mut().focused = Some(self.viewport(n));
        self.send(n, vec![button(at, true, modifiers)]);
        self.passes(1);
        self.send(n, vec![button(at, false, modifiers)]);
        self.passes(1);
        self.send(n, vec![Event::ModifiersChanged(Modifiers::NONE)]);
        self.passes(40);
    }

    fn click(&mut self, n: usize, modifiers: Modifiers) {
        let at = self.middle(n);
        self.click_at(n, at, modifiers);
    }

    fn active(&self) -> Option<usize> {
        self.app.session.active_index()
    }
}

fn button(pos: Pos2, pressed: bool, modifiers: Modifiers) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers }
}

#[test]
fn a_zoom_click_into_an_inactive_window_only_activates_it() {
    for animated in [false, true] {
        for modifiers in [Modifiers::NONE, Modifiers::ALT] {
            let mut desktop = Desktop::new(animated);
            let places = desktop.places();
            desktop.click(1, modifiers);
            let case = format!("animated {animated}, {modifiers:?}");
            assert_eq!(desktop.active(), Some(1), "{case}: the document is active");
            assert_eq!(desktop.zooms(), [0.5, 0.5], "{case}: nothing zooms");
            assert_eq!(desktop.places(), places, "{case}: no window changes its size or place");
        }
    }
}

#[test]
fn with_animated_zoom_the_activating_click_never_shows_another_zoom() {
    let mut desktop = Desktop::new(true);
    let (before, at) = (desktop.drawn(1), desktop.middle(1));
    desktop.send(1, vec![Event::PointerMoved(at)]);
    desktop.passes(2);
    desktop.os.borrow_mut().focused = Some(desktop.viewport(1));
    for (pressed, passes) in [(true, 2), (false, 30)] {
        desktop.send(1, vec![button(at, pressed, Modifiers::NONE)]);
        for pass in 0..passes {
            desktop.passes(1);
            let drawn = desktop.drawn(1);
            assert_eq!((drawn.zoom, drawn.center), (before.zoom, before.center), "pressed {pressed}, pass {pass}");
        }
    }
    assert_eq!(desktop.active(), Some(1));
}

#[test]
fn the_next_click_zooms_the_window() {
    for modifiers in [Modifiers::NONE, Modifiers::ALT] {
        let mut desktop = Desktop::new(false);
        desktop.click(1, modifiers);
        desktop.click(1, modifiers);
        let zooms = desktop.zooms();
        assert_eq!(zooms[0], 0.5, "{modifiers:?}: the other document stays");
        assert!(if modifiers.alt { zooms[1] < 0.5 } else { zooms[1] > 0.5 }, "{modifiers:?}: {zooms:?}");
    }
}

#[test]
fn a_click_in_the_active_window_zooms_at_once() {
    let mut desktop = Desktop::new(false);
    desktop.click(0, Modifiers::NONE);
    assert!(desktop.zooms()[0] > 0.5);
    // Back and forth: each change of window takes a click of its own.
    desktop.click(1, Modifiers::NONE);
    assert_eq!((desktop.active(), desktop.zooms()[1]), (Some(1), 0.5));
    let zoom = desktop.zooms()[0];
    desktop.click(0, Modifiers::NONE);
    assert_eq!((desktop.active(), desktop.zooms()[0]), (Some(0), zoom));
}

#[test]
fn a_press_and_release_in_one_pass_only_activates_the_window() {
    let mut desktop = Desktop::new(false);
    let at = desktop.middle(1);
    desktop.send(1, vec![Event::PointerMoved(at)]);
    desktop.passes(2);
    desktop.os.borrow_mut().focused = Some(desktop.viewport(1));
    desktop.send(1, vec![button(at, true, Modifiers::NONE), button(at, false, Modifiers::NONE)]);
    desktop.passes(4);
    assert_eq!((desktop.active(), desktop.zooms()), (Some(1), vec![0.5, 0.5]));
    desktop.click(1, Modifiers::NONE);
    assert!(desktop.zooms()[1] > 0.5, "the next click zooms");
}

#[test]
fn a_click_whose_pointer_shakes_a_little_only_activates_the_window() {
    // Scrubby Zoom starts 12 points from the press; short of that the release is a click.
    for scrubby in [false, true] {
        let mut desktop = Desktop::new(false);
        desktop.app.ui.tool_options.zoom_scrubby = scrubby;
        let at = desktop.middle(1);
        let shake = if scrubby { 6.0 } else { 1.0 };
        desktop.send(1, vec![Event::PointerMoved(at)]);
        desktop.passes(2);
        desktop.os.borrow_mut().focused = Some(desktop.viewport(1));
        desktop.send(1, vec![button(at, true, Modifiers::NONE)]);
        desktop.passes(1);
        desktop.send(1, vec![Event::PointerMoved(at + vec2(shake, 0.0))]);
        desktop.passes(1);
        desktop.send(1, vec![button(at + vec2(shake, 0.0), false, Modifiers::NONE)]);
        desktop.passes(3);
        assert_eq!((desktop.active(), desktop.zooms()), (Some(1), vec![0.5, 0.5]), "scrubby {scrubby}");
    }
}

#[test]
fn a_zoom_drag_that_starts_in_an_inactive_window_still_zooms_it() {
    for scrubby in [false, true] {
        let mut desktop = Desktop::new(false);
        desktop.app.ui.tool_options.zoom_scrubby = scrubby;
        let at = desktop.middle(1);
        desktop.send(1, vec![Event::PointerMoved(at)]);
        desktop.passes(2);
        desktop.os.borrow_mut().focused = Some(desktop.viewport(1));
        desktop.send(1, vec![button(at, true, Modifiers::NONE)]);
        desktop.passes(1);
        for i in 1..=6 {
            desktop.send(1, vec![Event::PointerMoved(at + vec2(10.0 * i as f32, 8.0 * i as f32))]);
            desktop.passes(1);
        }
        desktop.send(1, vec![button(at + vec2(60.0, 48.0), false, Modifiers::NONE)]);
        desktop.passes(4);
        assert_eq!(desktop.active(), Some(1));
        assert_ne!(desktop.zooms()[1], 0.5, "scrubby {scrubby}");
    }
}

/// The zoom of window `n` after a press in its middle and `after`, each group of events in a pass of its own, `late`
/// seconds after the pass before it.
fn zoom_after_press(n: usize, animated: bool, late: f64, after: impl Fn(Pos2) -> Vec<Vec<Event>>) -> f32 {
    let mut desktop = Desktop::new(animated);
    desktop.app.ui.tool_options.zoom_scrubby = true;
    let at = desktop.middle(n);
    desktop.send(n, vec![Event::PointerMoved(at)]);
    desktop.passes(2);
    desktop.os.borrow_mut().focused = Some(desktop.viewport(n));
    desktop.send(n, vec![button(at, true, Modifiers::NONE)]);
    desktop.passes(1);
    for events in after(at) {
        desktop.os.borrow_mut().time += late;
        desktop.send(n, events);
        desktop.passes(1);
    }
    desktop.passes(40);
    assert_eq!(desktop.active(), Some(n));
    assert_eq!(desktop.zooms()[1 - n], 0.5, "the other document stays");
    desktop.zooms()[n]
}

#[test]
fn a_scrub_out_and_back_zooms_an_inactive_window_as_it_does_the_active_one() {
    // 40 points out is a scrub, and it stays one 5 points from its start: also when it all comes in one pass.
    let [out, back] = [40.0, 5.0].map(|x| move |at: Pos2| Event::PointerMoved(at + vec2(x, 0.0)));
    let up = |at: Pos2| button(at + vec2(5.0, 0.0), false, Modifiers::NONE);
    let slow = |at: Pos2| vec![vec![out(at)], vec![back(at)], vec![up(at)]];
    let fast = |at: Pos2| vec![vec![out(at), back(at), up(at)]];
    let [active, inactive] = [0, 1].map(|n| [zoom_after_press(n, false, 0.0, slow), zoom_after_press(n, false, 0.0, fast)]);
    assert!(active.iter().all(|zoom| *zoom != 0.5), "the fixture: the scrub zooms, {active:?}");
    assert_eq!(inactive, active);
}

#[test]
fn a_press_held_still_zooms_an_inactive_window_as_it_does_the_active_one() {
    // The release is the first pass after the half second the press was held.
    let release = |at: Pos2| vec![vec![button(at, false, Modifiers::NONE)]];
    let [active, inactive] = [0, 1].map(|n| zoom_after_press(n, true, 0.5, release));
    assert!(active > 0.5 && active < 0.6, "the fixture: the hold zooms a little, a click would step to 66.7 %: {active}");
    assert_eq!(inactive, active);
}

#[test]
fn with_zoom_all_windows_the_activating_click_zooms_no_window() {
    let mut desktop = Desktop::new(false);
    desktop.app.ui.tool_options.zoom_all_windows = true;
    desktop.click(1, Modifiers::NONE);
    assert_eq!(desktop.zooms(), [0.5, 0.5]);
    desktop.click(1, Modifiers::NONE);
    assert!(desktop.zooms().iter().all(|zoom| *zoom > 0.5), "the next click zooms them all: {:?}", desktop.zooms());
}

#[test]
fn another_tool_still_acts_with_the_click_that_activates_the_window() {
    let mut desktop = Desktop::new(false);
    desktop.app.ui.tool = Tool::Brush;
    desktop.passes(2);
    let steps = |desktop: &Desktop| desktop.app.session.documents().iter().map(|state| state.history.past_len()).collect::<Vec<_>>();
    let before = steps(&desktop);
    desktop.click(1, Modifiers::NONE);
    assert_eq!(desktop.active(), Some(1));
    assert_eq!(steps(&desktop), [before[0], before[1] + 1], "the Brush paints a dab in the window it activates");
}
