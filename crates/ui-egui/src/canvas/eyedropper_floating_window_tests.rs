//! #17717: actual floating-window input samples the visible document without activating it.
//! Original synthetic color layers; an OS-viewport stand-in feeds the normal window/tool path.

use crate::canvas::document_display::CanvasHost;
use crate::{PhotocraftApp, state::Tool};
use craft::behavior::kurbo::Point;
use craft::color_ui::ui::{SampleSize, SampleSource};
use craft::ui::canvas::ToolHost;
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, ViewportId, pos2, vec2};
use egui_kittest::Harness;
use serde_json::json;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

#[path = "eyedropper_drag_other_window_tests.rs"]
mod eyedropper_drag_other_window_tests;

#[derive(Default)]
struct Host {
    windows: HashMap<ViewportId, (String, Rect)>,
    events: HashMap<ViewportId, Vec<Event>>,
    focused: Option<ViewportId>,
    modifiers: HashMap<ViewportId, Modifiers>,
    time: f64,
    /// The screenshots the app asked for, each with the window it is of.
    screenshots: Vec<(ViewportId, egui::ScreenshotCallback)>,
    /// Where B's window lies in its own points and its display's scale, when not beside A at scale 1.
    b_display: Option<(Pos2, f32)>,
}

impl Host {
    fn infos(&self) -> egui::ViewportIdMap<egui::ViewportInfo> {
        let scale = |id| self.b_display.filter(|_| self.windows.get(&id).is_some_and(|(title, _)| title.contains("Source B"))).map_or(1.0, |(_, scale)| scale);
        let info = |rect: Rect, id| egui::ViewportInfo {
            inner_rect: Some(rect),
            outer_rect: Some(rect),
            focused: Some(self.focused.unwrap_or(ViewportId::ROOT) == id),
            native_pixels_per_point: Some(scale(id)),
            ..Default::default()
        };
        std::iter::once((ViewportId::ROOT, info(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0)), ViewportId::ROOT)))
            .chain(self.windows.iter().map(|(&id, (_, rect))| (id, info(*rect, id))))
            .collect()
    }
    fn render(shared: &RefCell<Self>, ctx: &egui::Context, mut viewport: egui::ImmediateViewport<'_>) {
        let id = viewport.ids.this;
        let (events, time, size, infos, focused) = {
            let mut host = shared.borrow_mut();
            let title = viewport.builder.title.clone().unwrap_or_else(|| host.windows.get(&id).map_or(String::new(), |(title, _)| title.clone()));
            let rect = Rect::from_min_size(
                if title.contains("Source B") { host.b_display.map_or(pos2(760.0, 80.0), |(at, _)| at) } else { pos2(80.0, 80.0) },
                vec2(650.0, 500.0),
            );
            host.windows.insert(id, (title, rect));
            host.time += 1.0 / 60.0;
            let mut events = host.events.remove(&id).unwrap_or_default();
            for event in &events {
                if let Event::PointerButton { modifiers, .. } = event {
                    host.modifiers.insert(id, *modifiers);
                }
            }
            let modifiers = host.modifiers.get(&id).copied().unwrap_or_default();
            events.insert(0, Event::ModifiersChanged(modifiers));
            (events, host.time, viewport.builder.inner_size.unwrap_or(rect.size()), host.infos(), host.focused == Some(id))
        };
        let input = egui::RawInput {
            viewport_id: id,
            viewports: infos,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            events,
            focused,
            time: Some(time),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui));
        output.textures_delta.clear();
        shared.borrow_mut().take_screenshots(&output.viewport_output);
    }
    fn take_screenshots(&mut self, output: &egui::OrderedViewportIdMap<egui::ViewportOutput>) {
        for (&id, output) in output {
            self.screenshots.extend(output.commands.iter().filter_map(|command| match command {
                egui::ViewportCommand::Screenshot(callback) => Some((id, callback.clone())),
                _ => None,
            }));
        }
    }
}

type H = Harness<'static, Box<PhotocraftApp>>;
struct Desktop {
    h: H,
    host: Rc<RefCell<Host>>,
    a: u64,
    b: u64,
}

impl Desktop {
    fn new() -> Self {
        Self::build(false)
    }
    /// Where the platform offers no OS windows: the floating windows are drawn on the fallback layer inside the
    /// root viewport.
    fn fallback() -> Self {
        Self::build(true)
    }
    fn build(embed: bool) -> Self {
        let host = Rc::new(RefCell::new(Host::default()));
        let shared = host.clone();
        egui::Context::set_immediate_viewport_renderer(move |ctx, viewport| Host::render(&shared, ctx, viewport));
        let mut ids = (0, 0);
        // The OS windows ask for a repaint in every pass, so the start runs all the steps it may.
        let h = Harness::builder().with_size(vec2(1400.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(4).build_eframe(|cc| {
            use craft::window::policy::{CaptionFamily, Captions, Decision, Desktop, DesktopKind, Frame};
            let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout: craft::window::Layout::default() });
            let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
            PhotocraftApp::setup_window(&cc.egui_ctx, crate::theme::AppTheme::pro(), Decision { frame, overridden: None, desktop }, None);
            cc.egui_ctx.set_embed_viewports(embed);
            let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
            app.background_jobs = false;
            app.run("file.new", json!({"name":"Source A","width":800,"height":600,"background":"white"})).unwrap();
            app.run("layer.new.layer", json!({"name":"Red"})).unwrap();
            app.session
                .edit("Original red patch", |doc, active| {
                    doc.layer_mut(active.unwrap())
                        .unwrap()
                        .surface_mut()
                        .unwrap()
                        .fill_rect(photocraft_geom::Rect::new(100, 100, 300, 250), &[220.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0, 1.0]);
                    Ok(())
                })
                .unwrap();
            app.run("file.new", json!({"name":"Source B","width":400,"height":300,"background":"#f0c814"})).unwrap();
            app.run("layer.new.layer", json!({"name":"Cyan"})).unwrap();
            let cyan = app.session.active().unwrap().active_layer.unwrap();
            app.session
                .edit("Original cyan patch", |doc, active| {
                    doc.layer_mut(active.unwrap())
                        .unwrap()
                        .surface_mut()
                        .unwrap()
                        .fill_rect(photocraft_geom::Rect::new(100, 0, 200, 300), &[20.0 / 255.0, 180.0 / 255.0, 200.0 / 255.0, 1.0]);
                    Ok(())
                })
                .unwrap();
            app.run("layer.new.layer", json!({"name":"Orange"})).unwrap();
            app.session
                .edit("Original orange patch", |doc, active| {
                    doc.layer_mut(active.unwrap())
                        .unwrap()
                        .surface_mut()
                        .unwrap()
                        .fill_rect(photocraft_geom::Rect::new(100, 0, 300, 300), &[250.0 / 255.0, 120.0 / 255.0, 0.0, 1.0]);
                    Ok(())
                })
                .unwrap();
            app.run("layer.select", json!({"layer":cyan.0})).unwrap();
            app.run("document.activate", json!({"document":0})).unwrap();
            app.sync_views();
            app.ui.tool = Tool::Eyedropper;
            app.ui.extras.rulers = false;
            app.ui.panels.context_task_bar = false;
            for (idx, center, zoom) in [(0, [400.0, 300.0], 1.0), (1, [200.0, 150.0], 0.5)] {
                app.ui.views[idx].center = center;
                app.ui.views[idx].zoom = zoom;
                app.ui.views[idx].pending.clear();
            }
            let docs: [_; 2] = [app.session.documents()[0].doc.id, app.session.documents()[1].doc.id];
            ids.0 = app.ui.document_windows.float(&crate::state::ViewKey::first(docs[0]), Rect::from_min_size(pos2(80.0, 80.0), vec2(650.0, 500.0))).unwrap();
            ids.1 = app.ui.document_windows.float(&crate::state::ViewKey::first(docs[1]), Rect::from_min_size(pos2(760.0, 80.0), vec2(650.0, 500.0))).unwrap();
            app
        });
        let mut result = Self { h, host, a: ids.0, b: ids.1 };
        result.steps(6);
        let windows = result.host.borrow().windows.len();
        assert_eq!(windows, if embed { 0 } else { 2 }, "OS viewports exist only when windows are not embedded");
        result
    }
    fn steps(&mut self, count: usize) {
        for _ in 0..count {
            let infos = self.host.borrow().infos();
            let focused = self.host.borrow().focused.unwrap_or(ViewportId::ROOT) == ViewportId::ROOT;
            self.h.input_mut().viewports = infos;
            self.h.input_mut().focused = focused;
            self.h.step();
            self.host.borrow_mut().take_screenshots(&self.h.output().viewport_output);
        }
    }
    fn viewport(&self, b: bool) -> ViewportId {
        self.host.borrow().windows.iter().find(|(_, (name, _))| name.contains(if b { "Source B" } else { "Source A" })).map(|(&id, _)| id).unwrap()
    }
    fn at(&self, b: bool, point: [f64; 2]) -> Pos2 {
        let host = CanvasHost { idx: if b { 1 } else { 0 }, window: Some(if b { self.b } else { self.a }), view: 0 };
        let view = ToolHost::shown_space(&self.h.ctx, host.canvas_id()).unwrap().view;
        let at = view.to_screen(Point::new(point[0], point[1]));
        assert!(view.rect.contains(at));
        at
    }
    fn event(&mut self, b: bool, event: Event) {
        let id = self.viewport(b);
        self.host.borrow_mut().events.insert(id, vec![event]);
        self.steps(1);
    }
    fn click(&mut self, b: bool, point: [f64; 2], modifiers: Modifiers) {
        let at = self.at(b, point);
        self.event(b, Event::PointerMoved(at));
        let viewport = self.viewport(b);
        self.host.borrow_mut().focused = Some(viewport);
        self.event(b, Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers });
        self.event(b, Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers });
        self.steps(2);
    }
    /// Feeds `event` to the main window, whose input the windows drawn inside it share.
    fn inside_main(&mut self, event: Event) {
        self.h.input_mut().events.push(event);
        self.steps(1);
    }
    fn click_inside_main(&mut self, at: Pos2) {
        self.inside_main(Event::PointerMoved(at));
        for pressed in [true, false] {
            self.inside_main(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        }
        self.steps(2);
    }
    fn delete_inside_main(&mut self) {
        for pressed in [true, false] {
            self.inside_main(Event::Key { key: egui::Key::Delete, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
        }
        self.steps(3);
    }
    /// Samples B in its window inside the main window, which leaves A active. Returns where.
    fn sample_b_inside_main(&mut self) -> Pos2 {
        let at = self.at(true, [150.0, 150.0]);
        self.click_inside_main(at);
        assert_eq!(self.h.state().session.active_index(), Some(0), "sampling B leaves A active");
        at
    }
}

fn near(actual: [f32; 4], expected: [f32; 3]) {
    for (a, e) in actual.into_iter().zip(expected) {
        assert!((a - e).abs() <= 1.0 / 255.0, "actual {actual:?}, expected {expected:?}");
    }
}
fn saved(app: &PhotocraftApp) -> Vec<(photocraft_doc::DocId, Option<photocraft_doc::LayerId>, usize, u64)> {
    app.session.documents().iter().map(|state| (state.doc.id, state.active_layer, state.history.past_len(), state.revision)).collect()
}

#[test]
fn inactive_floating_click_uses_its_own_document_layer_and_zoom_for_all_options() {
    let mut desktop = Desktop::new();
    let before = saved(desktop.h.state());
    for source in SampleSource::ALL {
        for size in SampleSize::ALL {
            // Alt picks the destination swatch for the same document sample.
            let state = &desktop.h.state().session.documents()[1];
            let expected = photocraft_engine::sample_cmds::sample_color_at(
                &state.doc,
                state.active_layer,
                150.0,
                150.0,
                size.pixels(),
                Some(0.5),
                photocraft_engine::sample_cmds::SampleLayers::parse(source.id()).unwrap(),
            );
            assert!(expected[3] > 0.0);
            for alt in [false, true] {
                let app = desktop.h.state_mut();
                app.ui.tool_options.eyedropper.source = source;
                app.ui.tool_options.eyedropper.size = size;
                app.run("tools.setColors", json!({"foreground":"#112233","background":"#334455"})).unwrap();
                let untouched = if alt { app.session.tools.foreground } else { app.session.tools.background };
                desktop.click(true, [150.0, 150.0], if alt { Modifiers::ALT } else { Modifiers::NONE });
                let app = desktop.h.state();
                let actual = if alt { app.session.tools.background } else { app.session.tools.foreground };
                assert!(
                    actual.into_iter().take(3).zip(expected).all(|(a, e)| (a - e).abs() <= 1.0 / 255.0),
                    "#17717 wrong-document sample: actual {actual:?}, expected B {expected:?}; {source:?}/{size:?}/Alt={alt}"
                );
                assert_eq!(if alt { app.session.tools.foreground } else { app.session.tools.background }, untouched);
                assert_eq!(app.session.active_index(), Some(0), "sampling B must not activate it");
                assert_eq!(desktop.host.borrow().focused, Some(desktop.viewport(true)), "the click really focused B's OS window");
                assert_eq!(saved(app), before, "sampling changes no layer, document History or revision");
            }
        }
    }
}

#[test]
fn floating_coordinates_transparency_and_active_window_keep_their_own_samples() {
    let mut desktop = Desktop::new();
    for (point, expected) in [([250.0, 200.0], [250.0, 120.0, 0.0]), ([350.0, 50.0], [240.0, 200.0, 20.0])] {
        desktop.h.state_mut().ui.tool_options.eyedropper.source = SampleSource::All;
        desktop.click(true, point, Modifiers::NONE);
        near(desktop.h.state().session.tools.foreground, expected.map(|value| value / 255.0));
        assert_eq!(desktop.h.state().session.active_index(), Some(0));
    }
    desktop.h.state_mut().ui.tool_options.eyedropper.source = SampleSource::Current;
    let colors = (desktop.h.state().session.tools.foreground, desktop.h.state().session.tools.background);
    desktop.click(true, [50.0, 200.0], Modifiers::NONE);
    assert_eq!(
        (desktop.h.state().session.tools.foreground, desktop.h.state().session.tools.background),
        colors,
        "transparent B current layer cannot sample A's white background"
    );
    desktop.h.state_mut().ui.tool_options.eyedropper.source = SampleSource::All;
    desktop.click(false, [250.0, 200.0], Modifiers::NONE);
    near(desktop.h.state().session.tools.foreground, [220.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0]);
}

#[test]
fn floating_hover_and_release_of_another_canvases_drag_do_not_sample_b() {
    let mut desktop = Desktop::new();
    let before = (desktop.h.state().session.tools.foreground, desktop.h.state().session.tools.background);
    let b = desktop.at(true, [150.0, 150.0]);
    desktop.event(true, Event::PointerMoved(b));
    assert_eq!((desktop.h.state().session.tools.foreground, desktop.h.state().session.tools.background), before);
    assert_eq!(desktop.h.state().session.active_index(), Some(0));
    let a = desktop.at(false, [250.0, 200.0]);
    let viewport = desktop.viewport(false);
    desktop.host.borrow_mut().focused = Some(viewport);
    desktop.event(false, Event::PointerMoved(a));
    desktop.event(false, Event::PointerButton { pos: a, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    let selected = desktop.h.state().session.tools.foreground;
    near(selected, [220.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0]);
    let viewport = desktop.viewport(true);
    desktop.host.borrow_mut().focused = Some(viewport);
    desktop.event(true, Event::PointerMoved(b));
    desktop.event(true, Event::PointerButton { pos: b, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    assert_eq!(desktop.h.state().session.tools.foreground, selected, "B's release without its own press must not introduce a B pick");
}

#[test]
fn a_press_after_an_eyedropper_sample_in_the_focused_window_edits_that_windows_document() {
    let mut desktop = Desktop::new();
    desktop.h.state_mut().ui.tool_options.eyedropper.source = SampleSource::All;
    desktop.click(true, [250.0, 200.0], Modifiers::NONE);
    assert_eq!(desktop.h.state().session.active_index(), Some(0), "the sample leaves A active");
    // The first Shift press activates the inactive document without editing either document.
    desktop.click(true, [150.0, 150.0], Modifiers::SHIFT);
    let app = desktop.h.state();
    let samplers: Vec<usize> = app.session.documents().iter().map(|state| state.color_samplers.len()).collect();
    assert_eq!(samplers, [0, 0], "activation adds no colour sampler");
    assert_eq!(app.session.active_index(), Some(1), "the focused window's document is active for its next press");
    desktop.click(true, [150.0, 150.0], Modifiers::SHIFT);
    let app = desktop.h.state();
    let samplers: Vec<usize> = app.session.documents().iter().map(|state| state.color_samplers.len()).collect();
    assert_eq!(samplers, [0, 1], "the colour sampler lands in B, never in A");
}

pub(crate) fn verify_inactive_floating_drag() {
    let mut desktop = Desktop::new();
    desktop.h.state_mut().ui.tool_options.eyedropper.source = SampleSource::Current;
    let before = saved(desktop.h.state());
    let from = desktop.at(true, [350.0, 150.0]);
    let to = desktop.at(true, [150.0, 150.0]);
    let b = desktop.viewport(true);
    let old = desktop.h.state().session.tools.foreground;
    desktop.event(true, Event::PointerMoved(from));
    // The OS focuses the window with the press, as in `Desktop::click`: a hover alone never focuses it.
    desktop.host.borrow_mut().focused = Some(b);
    desktop.event(true, Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    assert_eq!(desktop.h.state().session.tools.foreground, old);
    assert_eq!(desktop.h.state().session.active_index(), Some(0), "press does not activate B");
    desktop.steps(2);
    assert_eq!(desktop.h.state().session.active_index(), Some(0), "OS focus during the hold does not activate B");
    desktop.event(true, Event::PointerMoved(to));
    near(desktop.h.state().session.tools.foreground, [20.0 / 255.0, 180.0 / 255.0, 200.0 / 255.0]);
    assert_eq!(desktop.h.state().session.active_index(), Some(0), "drag does not activate B");
    desktop.event(true, Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    desktop.steps(2);
    assert_eq!(desktop.h.state().session.active_index(), Some(0));
    assert_eq!(saved(desktop.h.state()), before);
}

#[test]
fn delete_after_sampling_a_floating_window_edits_and_undoes_only_its_document() {
    let mut desktop = Desktop::new();
    desktop.click(true, [150.0, 150.0], Modifiers::NONE);
    assert_eq!(desktop.h.state().session.active_index(), Some(0), "sampling B preserves A as the active document");
    let before: Vec<_> = desktop.h.state().session.documents().iter().map(|state| (state.doc.clone(), state.history.past_len())).collect();
    desktop.event(true, Event::Key { key: egui::Key::Delete, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    desktop.event(true, Event::Key { key: egui::Key::Delete, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE });
    desktop.steps(3);
    let app = desktop.h.state_mut();
    let a = &app.session.documents()[0];
    assert!(std::sync::Arc::ptr_eq(&a.doc, &before[0].0), "Delete in B must never edit A's pixels or layers");
    assert_eq!(a.history.past_len(), before[0].1, "Delete in B must never add History to A");
    let b = &app.session.documents()[1];
    let after = b.doc.clone();
    assert_ne!(b.doc.layers.len(), before[1].0.layers.len(), "the actual key deletes B's active layer");
    assert_eq!(b.history.past_len(), before[1].1 + 1, "one edit in B's History");
    assert_eq!(app.session.active_index(), Some(1), "the focused window is active before the edit is dispatched");
    app.run("edit.undo", json!({})).unwrap();
    assert!(std::sync::Arc::ptr_eq(&app.session.documents()[1].doc, &before[1].0), "Undo restores B's layer");
    assert!(std::sync::Arc::ptr_eq(&app.session.documents()[0].doc, &before[0].0), "Undo still leaves A untouched");
    app.run("edit.redo", json!({})).unwrap();
    assert!(std::sync::Arc::ptr_eq(&app.session.documents()[1].doc, &after), "Redo edits B again");
}

#[test]
fn idle_hover_and_release_only_in_the_sampled_window_preserve_activation() {
    let mut desktop = Desktop::new();
    desktop.click(true, [150.0, 150.0], Modifiers::NONE);
    let before = saved(desktop.h.state());
    let colors = (desktop.h.state().session.tools.foreground, desktop.h.state().session.tools.background);
    desktop.steps(3);
    desktop.event(true, Event::PointerMoved(desktop.at(true, [250.0, 200.0])));
    desktop.event(true, Event::Key { key: egui::Key::Delete, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE });
    desktop.steps(3);
    assert_eq!(desktop.h.state().session.active_index(), Some(0), "no genuine keyboard input occurred in B");
    assert_eq!(saved(desktop.h.state()), before, "idle/hover/release adds no History or document revision");
    assert_eq!((desktop.h.state().session.tools.foreground, desktop.h.state().session.tools.background), colors, "no new sample");
}

#[test]
fn a_key_after_focus_returns_to_a_does_not_promote_or_edit_b() {
    let mut desktop = Desktop::new();
    desktop.click(true, [150.0, 150.0], Modifiers::NONE);
    let before: Vec<_> = desktop.h.state().session.documents().iter().map(|state| (state.doc.clone(), state.history.past_len())).collect();
    let a = desktop.viewport(false);
    desktop.host.borrow_mut().focused = Some(a);
    desktop.steps(2);
    desktop.event(false, Event::Key { key: egui::Key::Delete, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    desktop.event(false, Event::Key { key: egui::Key::Delete, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE });
    desktop.steps(3);
    let app = desktop.h.state_mut();
    assert_eq!(app.session.active_index(), Some(0), "A owns its key; the pending marker must not promote B");
    assert_eq!(app.session.documents()[0].history.past_len(), before[0].1 + 1);
    assert_ne!(app.session.documents()[0].doc.layers.len(), before[0].0.layers.len(), "the real key edits A");
    assert!(std::sync::Arc::ptr_eq(&app.session.documents()[1].doc, &before[1].0), "B remains untouched");
    assert_eq!(app.session.documents()[1].history.past_len(), before[1].1);
    app.run("edit.undo", json!({})).unwrap();
    assert!(std::sync::Arc::ptr_eq(&app.session.documents()[0].doc, &before[0].0));
    assert!(std::sync::Arc::ptr_eq(&app.session.documents()[1].doc, &before[1].0));
}

#[test]
fn a_key_from_b_keeps_its_document_when_focus_changes_before_the_drain() {
    let mut desktop = Desktop::new();
    desktop.click(true, [150.0, 150.0], Modifiers::NONE);
    let before: Vec<_> = desktop.h.state().session.documents().iter().map(|state| (state.doc.clone(), state.history.past_len())).collect();
    // This pass queues the real key in B. Return OS focus to A before the next root logic pass
    // drains it: routing based on the later focused window would incorrectly edit A.
    desktop.event(true, Event::Key { key: egui::Key::Delete, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    assert_eq!(desktop.h.state().session.active_index(), Some(1), "the key's input pass promotes B, before dispatch");
    let a = desktop.viewport(false);
    desktop.host.borrow_mut().focused = Some(a);
    desktop.steps(3);
    let app = desktop.h.state();
    assert!(std::sync::Arc::ptr_eq(&app.session.documents()[0].doc, &before[0].0), "later focus must not retarget B's queued key to A");
    assert_eq!(app.session.documents()[0].history.past_len(), before[0].1);
    assert_ne!(app.session.documents()[1].doc.layers.len(), before[1].0.layers.len(), "B's queued edit still applies to B");
    assert_eq!(app.session.documents()[1].history.past_len(), before[1].1 + 1);
}

/// The documents and their History lengths, to tell which document an input edited.
fn contents(desktop: &Desktop) -> Vec<(std::sync::Arc<photocraft_doc::Document>, usize)> {
    desktop.h.state().session.documents().iter().map(|state| (state.doc.clone(), state.history.past_len())).collect()
}
/// Whether the document at `index` is as it was in `before`, its History included.
fn untouched(desktop: &Desktop, before: &[(std::sync::Arc<photocraft_doc::Document>, usize)], index: usize) -> bool {
    let state = &desktop.h.state().session.documents()[index];
    std::sync::Arc::ptr_eq(&state.doc, &before[index].0) && state.history.past_len() == before[index].1
}

#[test]
fn a_key_after_an_eyedropper_sample_promotes_a_fallback_layer_window() {
    let mut desktop = Desktop::fallback();
    desktop.sample_b_inside_main();
    let before = contents(&desktop);
    desktop.delete_inside_main();
    assert_eq!(desktop.h.state().session.active_index(), Some(1), "the key after sampling B promotes B");
    assert!(untouched(&desktop, &before, 0), "the key must not edit A");
    assert_ne!(desktop.h.state().session.documents()[1].doc.layers.len(), before[1].0.layers.len(), "the key edits B");
}

#[test]
fn a_paste_after_an_eyedropper_sample_lands_in_the_fallback_layer_window() {
    let mut desktop = Desktop::fallback();
    desktop.h.state_mut().run("select.all", json!({})).unwrap();
    desktop.h.state_mut().run("edit.copy", json!({})).unwrap();
    desktop.sample_b_inside_main();
    let before = contents(&desktop);
    desktop.inside_main(Event::Paste(String::new()));
    desktop.steps(3);
    assert_eq!(desktop.h.state().session.active_index(), Some(1), "the paste after sampling B promotes B");
    assert!(untouched(&desktop, &before, 0), "the paste must not edit A");
    assert!(desktop.h.state().session.documents()[1].doc.layers.len() > before[1].0.layers.len(), "the paste adds a layer to B");
}

#[test]
fn a_press_outside_the_sampled_fallback_layer_window_keeps_the_next_key_in_the_active_document() {
    // The options bar, above both windows, stands for a panel.
    for (place, same_pass) in [("A", false), ("A", true), ("panel", false), ("panel", true)] {
        let mut desktop = Desktop::fallback();
        desktop.sample_b_inside_main();
        let at = if place == "A" { desktop.at(false, [400.0, 300.0]) } else { pos2(1000.0, 45.0) };
        let before = contents(&desktop);
        desktop.inside_main(Event::PointerMoved(at));
        let press = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        if same_pass {
            desktop.h.input_mut().events.push(press(true));
            desktop.delete_inside_main();
            desktop.inside_main(press(false));
        } else {
            desktop.inside_main(press(true));
            desktop.inside_main(press(false));
            desktop.delete_inside_main();
        }
        desktop.steps(2);
        assert_eq!(desktop.h.state().session.active_index(), Some(0), "a press on {place} ends the wait for B (same pass: {same_pass})");
        assert!(untouched(&desktop, &before, 1), "the key after a press on {place} must not edit B (same pass: {same_pass})");
        assert!(!untouched(&desktop, &before, 0), "the key after a press on {place} edits A (same pass: {same_pass})");
    }
}

#[test]
fn a_key_that_arrives_just_before_a_press_elsewhere_still_acts_on_the_sampled_fallback_layer_window() {
    let mut desktop = Desktop::fallback();
    desktop.sample_b_inside_main();
    let at = desktop.at(false, [400.0, 300.0]);
    let before = contents(&desktop);
    desktop.h.input_mut().events.push(Event::Key { key: egui::Key::Delete, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    desktop.inside_main(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    desktop.inside_main(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    desktop.steps(3);
    assert!(untouched(&desktop, &before, 0), "the key came before the press on A");
    assert!(!untouched(&desktop, &before, 1), "the key edits B");
}

#[test]
fn a_press_on_the_sampled_fallback_layer_windows_title_bar_keeps_the_next_key_in_it() {
    let mut desktop = Desktop::fallback();
    desktop.sample_b_inside_main();
    let before = contents(&desktop);
    let b = desktop.b;
    let rect = desktop.h.state().ui.document_windows.floating.iter().find(|(group, _)| group.id == b).unwrap().1;
    desktop.click_inside_main(rect.center_top() + vec2(0.0, 10.0));
    desktop.delete_inside_main();
    assert_eq!(desktop.h.state().session.active_index(), Some(1), "the keyboard stays with B");
    assert!(untouched(&desktop, &before, 0));
    assert!(!untouched(&desktop, &before, 1), "the key edits B");
}

#[test]
fn a_middle_press_in_the_sampled_fallback_layer_window_keeps_the_next_key_in_it() {
    let mut desktop = Desktop::fallback();
    let at = desktop.sample_b_inside_main();
    let before = contents(&desktop);
    for pressed in [true, false] {
        desktop.inside_main(Event::PointerButton { pos: at, button: PointerButton::Middle, pressed, modifiers: Modifiers::NONE });
    }
    desktop.steps(2);
    desktop.delete_inside_main();
    assert_eq!(desktop.h.state().session.active_index(), Some(1), "the keyboard stays with B");
    assert!(untouched(&desktop, &before, 0));
    assert!(!untouched(&desktop, &before, 1), "the key edits B");
}

#[test]
fn a_modifier_click_on_the_other_fallback_layer_window_in_the_keys_pass_leaves_the_key_with_the_sampled_one() {
    // A is sampled while B is active; the key comes before B's Ctrl-click in the same input, whichever window draws first.
    for a_drawn_first in [true, false] {
        let mut desktop = Desktop::fallback();
        desktop.h.state_mut().run("document.activate", json!({"document":1})).unwrap();
        if !a_drawn_first {
            desktop.h.state_mut().ui.document_windows.floating.swap(0, 1);
        }
        desktop.steps(3);
        let sample = desktop.at(false, [150.0, 150.0]);
        desktop.click_inside_main(sample);
        assert_eq!(desktop.h.state().session.active_index(), Some(1), "sampling A leaves B active");
        let on_b = desktop.at(true, [150.0, 150.0]);
        let before = contents(&desktop);
        desktop.inside_main(Event::PointerMoved(on_b));
        desktop.h.input_mut().events.push(Event::Key { key: egui::Key::Delete, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
        for pressed in [true, false] {
            desktop.inside_main(Event::PointerButton { pos: on_b, button: PointerButton::Primary, pressed, modifiers: Modifiers::CTRL });
        }
        desktop.steps(4);
        assert!(untouched(&desktop, &before, 1), "the key came before the click on B (A drawn first: {a_drawn_first})");
        assert!(!untouched(&desktop, &before, 0), "the key edits the sampled A (A drawn first: {a_drawn_first})");
    }
}

#[test]
fn a_view_that_replaces_the_sampled_one_in_its_fallback_layer_window_does_not_inherit_the_next_key() {
    // With the key in a later pass, and in the first pass after the change (a command run after the pass's settling
    // closed the sampled view, so no settling came in between).
    for settled_first in [true, false] {
        let mut desktop = Desktop::fallback();
        desktop.sample_b_inside_main();
        // The sampled view went (its tab closed with no press or activation elsewhere) and another view of the window's
        // document, which was not sampled, took its place.
        let b = desktop.b;
        let b_doc = desktop.h.state().session.documents()[1].doc.id;
        let view = desktop.h.state().ui.views[1].clone();
        let state = desktop.h.state_mut();
        let second = state.ui.extra_views.mint(b_doc);
        state.ui.extra_views.insert(second, view);
        let (group, _) = state.ui.document_windows.floating.iter_mut().find(|(group, _)| group.id == b).unwrap();
        group.documents = vec![second];
        group.shown = Some(second);
        if settled_first {
            desktop.steps(3);
        }
        let before = contents(&desktop);
        desktop.delete_inside_main();
        assert_eq!(desktop.h.state().session.active_index(), Some(0), "the key does not make the window's new view active (settled first: {settled_first})");
        assert!(untouched(&desktop, &before, 1), "the key must not edit B through the view that took the sampled one's place (settled first: {settled_first})");
        assert!(!untouched(&desktop, &before, 0), "the key edits A (settled first: {settled_first})");
    }
}

#[test]
fn a_sample_elsewhere_in_the_keys_pass_leaves_the_key_with_the_window_sampled_before() {
    // Three documents: A is active, B is sampled, then one input holds Delete and a sampling press on C, which draws
    // before B.
    let mut desktop = Desktop::fallback();
    let state = desktop.h.state_mut();
    state.run("file.new", json!({"name":"Source C","width":400,"height":300,"background":"#10c010"})).unwrap();
    // A layer with pixels above the background, which Delete clears as it does B's.
    state.run("layer.new.layer", json!({"name":"Extra"})).unwrap();
    state
        .session
        .edit("Original extra patch", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 400, 300), &[0.1, 0.2, 0.9, 1.0]);
            Ok(())
        })
        .unwrap();
    state.run("document.activate", json!({"document":0})).unwrap();
    state.sync_views();
    state.ui.views[2].center = [200.0, 150.0];
    state.ui.views[2].zoom = 0.5;
    state.ui.views[2].pending.clear();
    let c_doc = state.session.documents()[2].doc.id;
    let c = state.ui.document_windows.float(&crate::state::ViewKey::first(c_doc), Rect::from_min_size(pos2(760.0, 560.0), vec2(500.0, 300.0))).unwrap();
    let floating = &mut state.ui.document_windows.floating;
    let last = floating.len() - 1;
    floating.swap(1, last);
    desktop.steps(6);
    desktop.sample_b_inside_main();
    let host = CanvasHost { idx: 2, window: Some(c), view: 0 };
    let view = ToolHost::shown_space(&desktop.h.ctx, host.canvas_id()).unwrap().view;
    let on_c = view.to_screen(Point::new(100.0, 100.0));
    assert!(view.rect.contains(on_c));
    let before = contents(&desktop);
    desktop.inside_main(Event::PointerMoved(on_c));
    desktop.h.input_mut().events.push(Event::Key { key: egui::Key::Delete, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    for pressed in [true, false] {
        desktop.inside_main(Event::PointerButton { pos: on_c, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    }
    desktop.steps(4);
    assert!(untouched(&desktop, &before, 0), "the key came before the press on C, after the sample in B");
    assert!(untouched(&desktop, &before, 2), "the key must not edit C");
    assert!(!untouched(&desktop, &before, 1), "the key edits the sampled B");
    // The sample on C is the last one, so it keeps its mark past the pass and owns the next key.
    desktop.inside_main(Event::Key { key: egui::Key::Delete, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE });
    let before = contents(&desktop);
    desktop.delete_inside_main();
    assert_eq!(desktop.h.state().session.active_index(), Some(2), "the next key promotes C, sampled last");
    assert!(!untouched(&desktop, &before, 2), "the next key edits C");
}

#[test]
fn a_press_while_the_active_document_shows_full_screen_keeps_the_next_key_in_it() {
    let mut desktop = Desktop::fallback();
    desktop.sample_b_inside_main();
    let ctx = desktop.h.ctx.clone();
    crate::menus::invoke(desktop.h.state_mut(), &ctx, "view.screenMode.fullScreenWithMenuBar", json!({})).unwrap();
    desktop.steps(3);
    assert!(super::full_screen_shows_active(desktop.h.state()), "A shows alone, without the floating windows");
    desktop.click_inside_main(pos2(700.0, 450.0));
    crate::menus::invoke(desktop.h.state_mut(), &ctx, "view.screenMode.standard", json!({})).unwrap();
    desktop.steps(6);
    let before = contents(&desktop);
    desktop.delete_inside_main();
    assert_eq!(desktop.h.state().session.active_index(), Some(0), "the press on A ended the wait for B");
    assert!(untouched(&desktop, &before, 1), "the key must not edit B");
    assert!(!untouched(&desktop, &before, 0), "the key edits A");
}

#[test]
fn a_held_modifier_alone_does_not_promote_a_sampled_fallback_layer_window() {
    let mut desktop = Desktop::fallback();
    desktop.sample_b_inside_main();
    desktop.inside_main(Event::ModifiersChanged(Modifiers::SHIFT));
    desktop.steps(3);
    assert_eq!(desktop.h.state().session.active_index(), Some(0), "no key was pressed");
}

#[test]
fn a_sample_in_the_window_a_key_just_promoted_leaves_no_mark_for_a_later_active_change() {
    let mut desktop = Desktop::fallback();
    let at = desktop.sample_b_inside_main();
    // A key and a second sample land in one pass: the key promotes B, and the sample is then in the active window.
    desktop.h.input_mut().events.push(Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    for pressed in [true, false] {
        desktop.inside_main(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    }
    desktop.steps(2);
    assert_eq!(desktop.h.state().session.active_index(), Some(1), "the key promoted B");
    // Another way than a press makes A active: the next key must edit A, not promote the sampled B again.
    desktop.h.state_mut().session.set_active(0);
    desktop.steps(2);
    let before = contents(&desktop);
    desktop.delete_inside_main();
    assert_eq!(desktop.h.state().session.active_index(), Some(0), "a key after a change to A must not promote B");
    assert!(untouched(&desktop, &before, 1));
}

#[test]
fn first_brush_stroke_follows_focus_between_floating_documents() {
    let mut desktop = Desktop::new();
    desktop.h.state_mut().ui.tool = Tool::Brush;
    desktop.steps(2);

    for b in [true, false] {
        let index = usize::from(b);
        let before = saved(desktop.h.state());
        let from = desktop.at(b, [160.0, 180.0]);
        let to = desktop.at(b, [230.0, 180.0]);
        desktop.event(b, Event::PointerMoved(from));
        assert_eq!(desktop.h.state().session.active_index(), Some(1 - index), "hover leaves the previous window active");

        let viewport = desktop.viewport(b);
        desktop.host.borrow_mut().focused = Some(viewport);
        desktop.event(b, Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
        let live_target = desktop.h.state().live_stroke.as_ref().map(|stroke| stroke.doc);
        desktop.event(b, Event::PointerMoved(to));
        desktop.event(b, Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
        desktop.steps(2);

        let after = saved(desktop.h.state());
        assert_eq!(desktop.h.state().session.active_index(), Some(index));
        assert_eq!(live_target, Some(before[index].0), "the press previews in the clicked window; A/B state before {before:?}, after release {after:?}");
        assert_eq!(after[1 - index], before[1 - index], "the previous window stays untouched");
        assert_eq!(after[index].2, before[index].2 + 1, "one stroke in the clicked window's History");
    }
}

#[test]
fn first_right_erase_follows_focus_between_floating_documents() {
    let mut desktop = Desktop::new();
    desktop.h.state_mut().ui.tool = Tool::Eraser;
    desktop.h.state_mut().run("prefs.set", json!({"path": "tools.rightClickWithPaintingTools", "value": "erase"})).unwrap();
    desktop.steps(2);

    for b in [true, false] {
        let index = usize::from(b);
        let before = saved(desktop.h.state());
        let from = desktop.at(b, [160.0, 180.0]);
        let to = desktop.at(b, [230.0, 180.0]);
        desktop.event(b, Event::PointerMoved(from));
        assert_eq!(desktop.h.state().session.active_index(), Some(1 - index), "hover leaves the previous window active");

        let viewport = desktop.viewport(b);
        desktop.host.borrow_mut().focused = Some(viewport);
        desktop.event(b, Event::PointerButton { pos: from, button: PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE });
        let live_target = desktop.h.state().live_stroke.as_ref().map(|stroke| stroke.doc);
        desktop.event(b, Event::PointerMoved(to));
        desktop.event(b, Event::PointerButton { pos: to, button: PointerButton::Secondary, pressed: false, modifiers: Modifiers::NONE });
        desktop.steps(2);

        let after = saved(desktop.h.state());
        assert_eq!(desktop.h.state().session.active_index(), Some(index));
        assert_eq!(live_target, Some(before[index].0), "the right press erases in the clicked window; A/B state before {before:?}, after release {after:?}");
        assert_eq!(after[1 - index], before[1 - index], "the previous window stays untouched");
        assert_eq!(after[index].2, before[index].2 + 1, "one erase in the clicked window's History");
    }
}
