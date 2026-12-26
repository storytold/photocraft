//! Zoom shortcuts and View menu commands both use the active document when all documents float.

use std::cell::RefCell;
use std::rc::Rc;

use egui::{Key, Modifiers, Pos2, Rect, ViewportId};
use egui_kittest::Harness;
use serde_json::json;

use crate::shortcut_dispatch::tests::{app_harness, tap};
use crate::{PhotocraftApp, Services};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn zooms(h: &AppHarness) -> Vec<f32> {
    h.state().ui.views.iter().map(|view| view.zoom).collect()
}

fn invoke(h: &mut AppHarness, command: &str) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
    h.run_steps(4);
}

fn assert_shortcuts_match_menu(h: &mut AppHarness, active: usize) {
    assert_eq!(h.state().session.active_index(), Some(active));
    // A zoom step and a fit: the other zoom keys take the same route to the document.
    for (key, command) in [(Key::Minus, "view.zoomOut"), (Key::Num0, "view.fitOnScreen")] {
        h.state_mut().ui.views[active].zoom = 0.73;
        h.run_steps(3);
        let before = zooms(h);
        invoke(h, command);
        let expected = zooms(h);
        assert_ne!(expected[active], before[active], "{command} must exercise a change");
        for (index, zoom) in before.iter().copied().enumerate() {
            if index != active {
                assert_eq!(expected[index], zoom, "{command} changed inactive document {index}");
            }
            h.state_mut().ui.views[index].zoom = zoom;
        }
        h.run_steps(3);

        tap(h, key, Modifiers::COMMAND);
        assert_eq!(zooms(h), expected, "{key:?} must give the same views as {command}");
        assert_eq!(h.state().session.active_index(), Some(active));
    }
}

fn documents() -> photocraft_engine::Session {
    let mut session = photocraft_engine::Session::new();
    session.execute("prefs.set", json!({"path": "general.animatedZoom", "value": false})).unwrap();
    // The routing test needs distinct canvas sizes and aspect ratios so Fit differs by document.
    for (name, width, height) in [("A", 720, 480), ("B", 596, 412), ("C", 520, 340)] {
        session.execute("file.new", json!({"name": name, "width": width, "height": height, "background": "transparent"})).unwrap();
    }
    session
}

#[test]
fn zoom_shortcuts_follow_the_active_document_when_all_documents_float() {
    let mut h = app_harness(PhotocraftApp::new(documents(), Services::default()));
    invoke(&mut h, "window.arrange.floatAllInWindows");
    assert!(h.state().ui.document_windows.docked.is_empty());
    assert_eq!(h.state().ui.document_windows.floating.len(), 3);
    assert_shortcuts_match_menu(&mut h, 2);

    invoke(&mut h, "window.document.1");
    assert_shortcuts_match_menu(&mut h, 1);

    h.state_mut().run("file.new", json!({"name": "D", "width": 560, "height": 370, "background": "transparent"})).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().ui.document_windows.floating.len(), 3);
    assert_shortcuts_match_menu(&mut h, 3);

    invoke(&mut h, "window.arrange.consolidateAllToTabs");
    assert!(h.state().ui.document_windows.floating.is_empty());
    assert_shortcuts_match_menu(&mut h, 3);
}

#[test]
fn main_window_zoom_shortcuts_reach_a_separate_viewport() {
    // Render each floating window with its own viewport while the main window has OS focus.
    // The immediate viewport renderer is thread-local so it does not affect the other tests.
    let shown = Rc::new(RefCell::new(egui::ViewportIdMap::default()));
    let shown_in_renderer = Rc::clone(&shown);
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
        let id = viewport.ids.this;
        let rect = Rect::from_min_size(Pos2::ZERO, viewport.builder.inner_size.unwrap_or(egui::vec2(500.0, 400.0)));
        let native = egui::ViewportInfo {
            inner_rect: Some(rect),
            outer_rect: Some(rect),
            focused: Some(false),
            native_pixels_per_point: Some(1.0),
            ..Default::default()
        };
        shown_in_renderer.borrow_mut().insert(id, native);
        let mut viewports = shown_in_renderer.borrow().clone();
        viewports.insert(ViewportId::ROOT, egui::ViewportInfo { focused: Some(true), ..Default::default() });
        let input = egui::RawInput { viewport_id: id, viewports, screen_rect: Some(rect), focused: false, ..Default::default() };
        let mut output = ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui));
        output.textures_delta.clear();
    });
    let mut h = Harness::builder().with_size(egui::vec2(1100.0, 780.0)).with_max_steps(64).build_eframe(|cc| {
        use craft::window::policy::{CaptionFamily, Captions, Decision, Desktop, DesktopKind, Frame};

        let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout: craft::window::Layout::default() });
        let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
        PhotocraftApp::setup_window(&cc.egui_ctx, Default::default(), Decision { frame, overridden: None, desktop }, None);
        cc.egui_ctx.set_embed_viewports(false);
        PhotocraftApp::with_context(cc.egui_ctx.clone(), documents(), Services::default())
    });
    h.run_steps(4);
    invoke(&mut h, "window.arrange.floatAllInWindows");
    assert_eq!(shown.borrow().len(), 3, "the three floating documents have separate viewports");
    // Like eframe, give the root frame the full list of open windows too.
    h.input_mut().viewports.extend(shown.borrow().clone());
    h.run_steps(3);
    assert_shortcuts_match_menu(&mut h, 2);
    invoke(&mut h, "window.document.1");
    assert_shortcuts_match_menu(&mut h, 1);
}

/// Document windows that each keep their own input and focus, with the keyboard in one of them. `None` is the main window.
mod key_window {
    use std::collections::HashMap;

    use craft::behavior::kurbo::Point;
    use craft::keymap::CommandRef;
    use craft::menu::{Backend, Dispatch, Event as MenuEvent, MenuBar, NativeMenu};
    use craft::ui::canvas::ToolHost;
    use egui::accesskit::Role;
    use egui::{Event, PointerButton, ViewportIdMap, ViewportInfo, vec2};
    use egui_kittest::kittest::Queryable;

    use super::*;
    use crate::canvas::document_windows::{host_of, views_of};
    use crate::state::{Tool, ViewKey};

    const MAIN: egui::Vec2 = vec2(1100.0, 780.0);

    #[derive(Default)]
    struct Desktop {
        places: ViewportIdMap<Rect>,
        events: HashMap<ViewportId, Vec<Event>>,
        keyboard: Option<ViewportId>,
        time: f64,
    }

    impl Desktop {
        fn infos(&self) -> ViewportIdMap<ViewportInfo> {
            let info = |rect: Rect, focused: bool| ViewportInfo {
                inner_rect: Some(rect),
                outer_rect: Some(rect),
                focused: Some(focused),
                native_pixels_per_point: Some(1.0),
                ..Default::default()
            };
            let main = (ViewportId::ROOT, info(Rect::from_min_size(Pos2::ZERO, MAIN), self.keyboard.is_none()));
            std::iter::once(main).chain(self.places.iter().map(|(id, rect)| (*id, info(*rect, self.keyboard == Some(*id))))).collect()
        }

        fn render(desktop: &RefCell<Self>, ctx: &egui::Context, mut viewport: egui::ImmediateViewport<'_>) {
            let id = viewport.ids.this;
            let input = {
                let mut desktop = desktop.borrow_mut();
                let builder = &viewport.builder;
                let place = Rect::from_min_size(builder.position.unwrap_or(Pos2::new(1200.0, 80.0)), builder.inner_size.unwrap_or(vec2(500.0, 400.0)));
                let size = desktop.places.entry(id).or_insert(place).size();
                egui::RawInput {
                    viewport_id: id,
                    viewports: desktop.infos(),
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                    events: desktop.events.remove(&id).unwrap_or_default(),
                    focused: desktop.keyboard == Some(id),
                    time: Some(desktop.time),
                    ..Default::default()
                }
            };
            ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui)).textures_delta.clear();
        }
    }

    /// The macOS menu bar, reporting the clicks queued for it.
    struct Clicks(Rc<RefCell<Vec<MenuEvent>>>);

    impl Backend for Clicks {
        fn sync(&mut self, _: &MenuBar) {}
        fn drain(&mut self) -> Vec<MenuEvent> {
            std::mem::take(&mut *self.0.borrow_mut())
        }
        fn attach(&mut self, _: Dispatch) {}
    }

    struct Windows {
        h: AppHarness,
        desktop: Rc<RefCell<Desktop>>,
        clicks: Rc<RefCell<Vec<MenuEvent>>>,
    }

    impl Windows {
        /// Documents 0 and 1; `docked` keeps document 0 in the main window, else both float.
        fn new(docked: bool) -> Self {
            let desktop = Rc::new(RefCell::new(Desktop::default()));
            let shared = Rc::clone(&desktop);
            egui::Context::set_immediate_viewport_renderer(move |ctx, viewport| Desktop::render(&shared, ctx, viewport));
            let mut h = Harness::builder().with_size(MAIN).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
                PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
                cc.egui_ctx.set_embed_viewports(false);
                let mut session = documents();
                // Keys that every platform and layout can press, for the commands without a plain one.
                session.prefs.edit(|prefs| {
                    for (id, key) in [("view.fillScreen", "F9"), ("view.rotateRight", "F10"), ("view.rotateLeft", "F11")] {
                        prefs.shortcuts.insert(id.into(), format!("Cmd+Alt+Shift+{key}"));
                    }
                });
                session.execute("file.close", json!({"save": false})).unwrap();
                let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, Services::default());
                app.background_jobs = false;
                app.ui.tool = Tool::Hand;
                app
            });
            h.run_steps(4);
            for index in usize::from(docked)..2 {
                let key = key_of(h.state(), index);
                let place = Rect::from_min_size(Pos2::new(1200.0, 80.0 + 450.0 * index as f32), vec2(520.0, 420.0));
                h.state_mut().ui.document_windows.float(&key, place).expect("the view floats");
            }
            let clicks = Rc::default();
            h.state_mut().services.native_menu = Some(NativeMenu::new(Box::new(Clicks(Rc::clone(&clicks)))));
            let mut windows = Self { h, desktop, clicks };
            windows.steps(4);
            assert_eq!(windows.desktop.borrow().places.len(), if docked { 1 } else { 2 });
            windows
        }

        fn steps(&mut self, n: usize) {
            for _ in 0..n {
                let infos = {
                    let mut desktop = self.desktop.borrow_mut();
                    desktop.time += 1.0 / 60.0;
                    desktop.infos()
                };
                let input = self.h.input_mut();
                input.focused = infos[&ViewportId::ROOT].focused == Some(true);
                input.viewports = infos;
                self.h.step();
            }
        }

        /// The OS window that shows document `index`.
        fn viewport(&self, index: usize) -> Option<ViewportId> {
            let host = host_of(self.h.state(), key_of(self.h.state(), index)).expect("a window shows the document");
            host.window.map(|window| ViewportId::from_hash_of(crate::canvas::document_windows::window_id(window)))
        }

        /// Sends `event` to the window that holds the keyboard.
        fn send(&mut self, event: Event) {
            let keyboard = self.desktop.borrow().keyboard;
            match keyboard {
                Some(id) => self.desktop.borrow_mut().events.entry(id).or_default().push(event),
                None => self.h.input_mut().events.push(event),
            }
            self.steps(2);
        }

        /// The user clicks once in the canvas of document `index`: its window takes the keyboard.
        fn click(&mut self, index: usize) {
            let viewport = self.viewport(index);
            self.desktop.borrow_mut().keyboard = viewport;
            self.steps(2);
            let host = host_of(self.h.state(), key_of(self.h.state(), index)).unwrap();
            let size = self.h.state().session.documents()[index].doc.size;
            let middle = Point::new(f64::from(size.width) / 2.0, f64::from(size.height) / 2.0);
            let pos = ToolHost::shown_space(&self.h.ctx, host.canvas_id()).expect("the window draws its canvas").view.to_screen(middle);
            self.send(Event::PointerMoved(pos));
            for pressed in [true, false] {
                self.send(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            }
            assert_eq!(self.h.state().session.active_index(), Some(index), "the click activates document {index}");
        }

        fn press(&mut self, key: Key, modifiers: Modifiers) {
            let modifiers =
                if modifiers.command { Modifiers { ctrl: !cfg!(target_os = "macos"), mac_cmd: cfg!(target_os = "macos"), ..modifiers } } else { modifiers };
            self.send(Event::ModifiersChanged(modifiers));
            for pressed in [true, false] {
                self.send(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
            }
            self.send(Event::ModifiersChanged(Modifiers::NONE));
            self.steps(2);
        }

        fn views(&self) -> Vec<(f32, f32)> {
            self.h.state().ui.views.iter().map(|view| (view.zoom, view.rotation)).collect()
        }

        /// Puts every view at a zoom and a rotation that each command under test changes.
        fn reset(&mut self) {
            for view in &mut self.h.state_mut().ui.views {
                view.zoom = 0.73;
                view.rotation = 0.0;
            }
            self.steps(3);
        }

        /// In the window of document `index`, the first `count` View shortcuts and their menu commands change that document
        /// only.
        fn assert_keys_stay_in(&mut self, index: usize, count: usize) {
            let plain = Modifiers::COMMAND | Modifiers::ALT | Modifiers::SHIFT;
            for (key, modifiers, command) in [
                (Key::Plus, Modifiers::COMMAND, "view.zoomIn"),
                (Key::Minus, Modifiers::COMMAND, "view.zoomOut"),
                (Key::Num1, Modifiers::COMMAND, "view.actualPixels"),
                (Key::Num0, Modifiers::COMMAND, "view.fitOnScreen"),
                (Key::F9, plain, "view.fillScreen"),
                (Key::F10, plain, "view.rotateRight"),
                (Key::F11, plain, "view.rotateLeft"),
            ]
            .into_iter()
            .take(count)
            {
                self.reset();
                let before = self.views();
                self.press(key, modifiers);
                let by_key = self.views();
                assert_ne!(by_key[index], before[index], "{command} from the window of document {index}");
                assert_eq!(by_key[1 - index], before[1 - index], "{command} reached the other document");

                self.reset();
                self.clicks.borrow_mut().push(MenuEvent::Click(CommandRef::new(command)));
                let ctx = self.h.ctx.clone();
                crate::native_menu::poll(self.h.state_mut(), &ctx);
                self.steps(3);
                assert_eq!(self.views(), by_key, "{command}: the menu and the key act alike");
            }
        }
    }

    fn key_of(app: &PhotocraftApp, index: usize) -> ViewKey {
        views_of(app, app.session.documents()[index].doc.id)[0]
    }

    #[test]
    fn view_shortcuts_act_on_the_floating_window_that_got_the_key() {
        let mut windows = Windows::new(false);
        windows.click(0);
        windows.click(1);
        // Both canvases had the focus; each window in turn, so neither place in the window order wins by luck.
        // Every command once; which window gets it is decided before the command is known.
        for (index, count) in [(1, 7), (0, 1), (1, 1)] {
            windows.click(index);
            windows.assert_keys_stay_in(index, count);
        }
    }

    #[test]
    fn view_shortcuts_act_on_the_window_that_got_the_key_beside_the_main_window() {
        let mut windows = Windows::new(true);
        windows.click(0);
        windows.click(1);
        // Every command once; which window gets it is decided before the command is known.
        for (index, count) in [(1, 7), (0, 1), (1, 1)] {
            windows.click(index);
            windows.assert_keys_stay_in(index, count);
        }
    }

    /// A click on the main window's own menu bar moves the keyboard there, not the active document.
    #[test]
    fn the_main_windows_menu_bar_acts_on_the_active_floating_document() {
        // Document 0 is docked, so the main window has a document of its own that the menu could take.
        let mut windows = Windows::new(true);
        windows.h.state_mut().services.native_menu = None;
        windows.click(0);
        windows.click(1);
        windows.reset();
        let before = windows.views();
        windows.desktop.borrow_mut().keyboard = None;
        windows.steps(2);
        for row in ["View", "Zoom In"] {
            windows.h.get_by_role_and_label(Role::MenuItem, row).click();
            windows.steps(4);
        }
        let after = windows.views();
        assert_ne!(after[1], before[1]);
        assert_eq!(after[0], before[0]);
    }
}
