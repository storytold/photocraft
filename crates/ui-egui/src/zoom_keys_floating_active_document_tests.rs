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
    for (key, command) in [(Key::Minus, "view.zoomOut"), (Key::Plus, "view.zoomIn"), (Key::Num1, "view.actualPixels"), (Key::Num0, "view.fitOnScreen")] {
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
    // The routing test needs distinct canvas sizes, but no painted background.
    for (name, width, height) in [("A", 1800, 1200), ("B", 1490, 1030), ("C", 1300, 850)] {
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

    h.state_mut().run("file.new", json!({"name": "D", "width": 1400, "height": 925, "background": "transparent"})).unwrap();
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

#[test]
fn native_menu_zoom_uses_the_window_that_just_got_keyboard_focus() {
    use craft::menu::{Backend, Dispatch, Event, MenuBar, NativeMenu};

    struct Menu(Rc<RefCell<Vec<Event>>>);

    impl Backend for Menu {
        fn sync(&mut self, _bar: &MenuBar) {}
        fn drain(&mut self) -> Vec<Event> {
            std::mem::take(&mut *self.0.borrow_mut())
        }
        fn attach(&mut self, _dispatch: Dispatch) {}
    }

    let windows = Rc::new(RefCell::new(egui::ViewportIdMap::default()));
    let focused = Rc::new(std::cell::Cell::new(ViewportId::ROOT));
    let renderer_windows = Rc::clone(&windows);
    let renderer_focus = Rc::clone(&focused);
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
        let id = viewport.ids.this;
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(500.0, 400.0));
        let mut viewports = renderer_windows.borrow_mut();
        if let Some(title) = &viewport.builder.title {
            viewports.insert(id, title.clone());
        }
        let id_list: Vec<_> = viewports.keys().copied().chain([ViewportId::ROOT]).collect();
        drop(viewports);
        let active = renderer_focus.get();
        let viewports = id_list.into_iter().map(|id| (id, native_window(rect, id == active))).collect();
        let input = egui::RawInput { viewport_id: id, viewports, screen_rect: Some(rect), focused: id == active, ..Default::default() };
        let mut output = ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui));
        output.textures_delta.clear();
    });
    let menu: Rc<RefCell<Vec<Event>>> = Default::default();
    let backend = Menu(Rc::clone(&menu));
    let mut h = Harness::builder().with_size(egui::vec2(1100.0, 780.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        cc.egui_ctx.set_embed_viewports(false);
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), documents(), Services::default());
        app.services.native_menu = Some(NativeMenu::new(Box::new(backend)));
        app
    });
    h.run_steps(4);
    invoke(&mut h, "window.arrange.floatAllInWindows");
    let window = |name: &str| windows.borrow().iter().find(|(_, title)| title.starts_with(name)).map(|(&id, _)| id).unwrap();
    let source = window("C");
    let dest = window("B");
    let focus = |h: &mut AppHarness, active| {
        focused.set(active);
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(500.0, 400.0));
        h.input_mut().viewports = windows.borrow().keys().copied().chain([ViewportId::ROOT]).map(|id| (id, native_window(rect, id == active))).collect();
    };
    focus(&mut h, source);
    h.run_steps(3);
    let before = zooms(&h);
    // AppKit supplies the shortcut with the focus change. The last completed root pass
    // still reports the old window, while the input for this pass reports the new one.
    focus(&mut h, dest);
    menu.borrow_mut().push(Event::Tap(craft::keymap::Chord::parse("Cmd+=").unwrap()));
    h.run_steps(5);
    let after = zooms(&h);
    assert!(after[1] > before[1], "the newly focused native canvas zooms in");
    assert_eq!(after[2], before[2], "the previous OS window keeps its zoom");

    focus(&mut h, source);
    menu.borrow_mut().push(Event::Tap(craft::keymap::Chord::parse("Cmd+-").unwrap()));
    h.run_steps(5);
    let after_return = zooms(&h);
    assert!(after_return[2] < after[2], "Zoom Out follows focus back to the first canvas");
    assert_eq!(after_return[1], after[1]);
}

fn native_window(rect: Rect, focused: bool) -> egui::ViewportInfo {
    egui::ViewportInfo { inner_rect: Some(rect), outer_rect: Some(rect), focused: Some(focused), native_pixels_per_point: Some(1.0), ..Default::default() }
}
