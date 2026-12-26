//! #27038: Space held over one document window pans it while another document shows in an OS window of its own. Each
//! window gets its own input here, as eframe gives it, so the other window never sees the key.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use craft::behavior::CanvasView;
use craft::ui::canvas::{MomentaryCommands, ToolHost};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, ViewportId, pos2, vec2};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::document_display::CanvasHost;
use crate::state::{Tool, ViewKey};

const MAIN: egui::Vec2 = vec2(1200.0, 800.0);

fn window_rect() -> Rect {
    Rect::from_min_size(pos2(1300.0, 80.0), vec2(700.0, 560.0))
}

/// The window system: the floating windows, the input waiting for each and the one with the keyboard.
struct Host {
    events: HashMap<ViewportId, Vec<Event>>,
    focus: ViewportId,
    time: f64,
}

impl Host {
    fn infos(&self) -> egui::ViewportIdMap<egui::ViewportInfo> {
        let info = |id: ViewportId, rect: Rect| {
            let info = egui::ViewportInfo {
                inner_rect: Some(rect),
                outer_rect: Some(rect),
                focused: Some(self.focus == id),
                native_pixels_per_point: Some(1.0),
                ..Default::default()
            };
            (id, info)
        };
        let main = info(ViewportId::ROOT, Rect::from_min_size(Pos2::ZERO, MAIN));
        std::iter::once(main).chain(self.events.keys().map(|&id| info(id, window_rect()))).collect()
    }

    fn render(host: &RefCell<Self>, ctx: &egui::Context, mut viewport: egui::ImmediateViewport<'_>) {
        let id = viewport.ids.this;
        let input = {
            let mut host = host.borrow_mut();
            let events = std::mem::take(host.events.entry(id).or_default());
            egui::RawInput {
                viewport_id: id,
                viewports: host.infos(),
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, window_rect().size())),
                events,
                focused: host.focus == id,
                time: Some(host.time),
                ..Default::default()
            }
        };
        ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui)).textures_delta.clear();
    }
}

/// The app with the Brush selected, its first document docked and its second one floating in a window never clicked.
struct Desktop {
    h: Harness<'static, Box<PhotocraftApp>>,
    host: Rc<RefCell<Host>>,
    window: u64,
}

impl Desktop {
    fn new() -> Self {
        let host = Rc::new(RefCell::new(Host { events: HashMap::new(), focus: ViewportId::ROOT, time: 0.0 }));
        let shared = host.clone();
        egui::Context::set_immediate_viewport_renderer(move |ctx, viewport| Host::render(&shared, ctx, viewport));
        let h = Harness::builder().with_size(MAIN).with_step_dt(1.0 / 60.0).build_eframe(|cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            cc.egui_ctx.set_embed_viewports(false);
            let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
            app.background_jobs = false;
            app.ui.panels.context_task_bar = false;
            for name in ["Docked", "Floating"] {
                app.run("file.new", json!({"name": name, "width": 3000, "height": 2000, "background": "white"})).unwrap();
            }
            app.run("prefs.set", json!({"path": "general.animatedZoom", "value": false})).unwrap();
            app.session.edit_prefs(|p| {
                p.general.automatically_check_updates = false;
                // A panned document would glide on under the next case.
                p.tools.enable_flick_panning = false;
            });
            app.sync_views();
            for view in &mut app.ui.views {
                view.center = [1500.0, 1000.0];
                view.zoom = 1.0;
                view.pending.clear();
            }
            app.ui.tool = Tool::Brush;
            app
        });
        let mut desktop = Self { h, host, window: 0 };
        desktop.steps(3);
        let app = desktop.h.state_mut();
        let floated = ViewKey::first(app.session.documents()[1].doc.id);
        desktop.window = app.ui.document_windows.float(&floated, window_rect()).expect("the document floats");
        app.session.set_active(0);
        desktop.steps(5);
        assert_eq!(desktop.host.borrow().events.len(), 1, "the floating document has an OS window of its own");
        desktop
    }

    fn steps(&mut self, count: usize) {
        for _ in 0..count {
            let (infos, focused) = {
                let mut host = self.host.borrow_mut();
                host.time += 1.0 / 60.0;
                (host.infos(), host.focus == ViewportId::ROOT)
            };
            let input = self.h.input_mut();
            input.viewports = infos;
            input.focused = focused;
            self.h.step();
        }
    }

    fn send(&mut self, floating: bool, event: Event) {
        if floating {
            self.host.borrow_mut().events.values_mut().for_each(|events| events.push(event.clone()));
        } else {
            self.h.input_mut().events.push(event);
        }
        self.steps(1);
    }

    /// Gives the floating window the keyboard.
    fn focus_floating(&mut self) {
        let id = *self.host.borrow().events.keys().next().expect("the floating window");
        self.host.borrow_mut().focus = id;
        self.h.input_mut().events.push(Event::WindowFocused(false));
        self.send(true, Event::WindowFocused(true));
    }

    fn key(&mut self, floating: bool, pressed: bool, modifiers: Modifiers) {
        self.send(floating, Event::ModifiersChanged(modifiers));
        self.send(floating, Event::Key { key: Key::Space, physical_key: Some(Key::Space), pressed, repeat: false, modifiers });
    }

    fn view(&self, floating: bool) -> CanvasView {
        let host = if floating { CanvasHost { idx: 1, window: Some(self.window), view: 0 } } else { CanvasHost::primary(self.h.state(), 0) };
        ToolHost::shown_space(&self.h.ctx, host.canvas_id()).expect("the document is shown").view
    }

    fn held(&self) -> Option<MomentaryCommands> {
        self.h.state().canvas_tools.momentary.held()
    }

    /// Drags in the window from its canvas's centre with the primary button.
    fn drag(&mut self, floating: bool, modifiers: Modifiers) {
        let from = self.view(floating).rect.center();
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers };
        self.send(floating, button(from, true));
        for step in 1..=4 {
            self.send(floating, Event::PointerMoved(from + vec2(10.0, 5.0) * step as f32));
        }
        self.send(floating, button(from + vec2(40.0, 20.0), false));
        self.steps(2);
    }

    fn history(&self) -> Vec<(usize, u64)> {
        self.h.state().session.documents().iter().map(|state| (state.history.past_len(), state.revision)).collect()
    }
}

#[test]
fn space_holds_the_hand_and_the_zoom_with_another_document_floating() {
    let mut desktop = Desktop::new();
    let command = Modifiers { command: true, mac_cmd: cfg!(target_os = "macos"), ctrl: !cfg!(target_os = "macos"), ..Modifiers::NONE };
    for (modifiers, zoom) in [(command, MomentaryCommands::ZoomIn), (Modifiers::ALT, MomentaryCommands::ZoomOut)] {
        let (history, other, docked) = (desktop.history(), desktop.view(true), desktop.view(false));
        desktop.send(false, Event::PointerMoved(docked.rect.center()));
        desktop.key(false, true, modifiers);
        desktop.steps(5);
        assert_eq!(desktop.held(), Some(zoom), "{modifiers:?}+Space holds the Zoom");
        desktop.drag(false, modifiers);
        assert_eq!(desktop.history(), history, "{modifiers:?}+Space: no stroke and no history step");
        // With Scrubby on, the held Zoom's drag changes the zoom of the document it runs on; a Hand would pan it and keep the zoom.
        assert_ne!(desktop.view(false).zoom, docked.zoom, "{modifiers:?}+Space: the drag zooms the docked document, not pans it");
        let after = desktop.view(true);
        assert_eq!((after.center, after.zoom), (other.center, other.zoom), "{modifiers:?}+Space: the floating document stays");
        assert_eq!(desktop.held(), Some(zoom), "{modifiers:?}+Space: the Zoom lasts past the drag");
        desktop.key(false, false, Modifiers::NONE);
        assert_eq!(desktop.held(), None, "{modifiers:?}+Space: Space up ends the Zoom");
    }

    for floating in [false, true] {
        if floating {
            // Space held over the docked window ends when the focus moves to the other one.
            desktop.key(false, true, Modifiers::NONE);
            desktop.steps(5);
            assert_eq!(desktop.held(), Some(MomentaryCommands::Hand));
            desktop.focus_floating();
            assert_eq!(desktop.held(), None, "the keyboard went to the other window");
        }
        let (before, other) = (desktop.view(floating), desktop.view(!floating));
        let history = desktop.history();
        desktop.send(floating, Event::PointerMoved(before.rect.center()));
        desktop.key(floating, true, Modifiers::NONE);
        desktop.steps(5);
        assert_eq!(desktop.held(), Some(MomentaryCommands::Hand), "floating {floating}: Space holds the Hand");
        desktop.drag(floating, Modifiers::NONE);
        assert_ne!(desktop.view(floating).center, before.center, "floating {floating}: the drag pans");
        let stays = desktop.view(!floating);
        assert_eq!((stays.center, stays.zoom), (other.center, other.zoom), "floating {floating}: the other document stays");
        assert_eq!(desktop.history(), history, "floating {floating}: no stroke and no history step");

        desktop.key(floating, false, Modifiers::NONE);
        assert_eq!(desktop.held(), None, "floating {floating}: Space up ends the Hand");
        desktop.drag(floating, Modifiers::NONE);
        assert_ne!(desktop.history(), history, "floating {floating}: the Brush paints again");
    }
}
