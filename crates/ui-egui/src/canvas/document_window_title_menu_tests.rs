//! #27778: a right click on the title bar of a floating document window opens a menu of commands for the document that
//! window shows. A stand-in for the window system runs each OS window's pass with its own input, as eframe does.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use craft::ui::runtime::windows::WindowHost;
use craft::ui::shell::ScreenMode;
use egui::accesskit::{Action, ActionRequest, NodeId, Role, TreeId};
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, ViewportCommand, ViewportId, pos2, vec2};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::ViewKey;

const ROWS: [&str; 5] = ["Duplicate…", "Image Size…", "Canvas Size…", "File Info…", "Print…"];

fn window_rect() -> Rect {
    Rect::from_min_size(pos2(1300.0, 80.0), vec2(600.0, 460.0))
}

/// What a node of a window's access tree showed.
#[derive(Clone, Debug)]
struct Shown {
    id: NodeId,
    role: Role,
    label: String,
    rect: Rect,
    enabled: bool,
}

/// The one OS window the app opened: its next input, its last access tree and the window commands it was sent.
#[derive(Default)]
struct Host {
    events: Vec<Event>,
    shown: HashMap<ViewportId, Vec<Shown>>,
    commands: Vec<ViewportCommand>,
    time: f64,
    /// The OS window has the keyboard; the main window holds it otherwise.
    focused: bool,
    /// The system asks the OS window to close in its next pass.
    closing: bool,
}

impl Host {
    fn infos(&self) -> egui::ViewportIdMap<egui::ViewportInfo> {
        let info = |rect: Rect, focused: bool| egui::ViewportInfo {
            inner_rect: Some(rect),
            outer_rect: Some(rect),
            focused: Some(focused),
            native_pixels_per_point: Some(1.0),
            ..Default::default()
        };
        let windows = self.shown.keys().map(|id| (*id, info(window_rect(), self.focused)));
        std::iter::once((ViewportId::ROOT, info(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0)), !self.focused))).chain(windows).collect()
    }

    fn render(host: &RefCell<Self>, ctx: &egui::Context, mut viewport: egui::ImmediateViewport<'_>) {
        let id = viewport.ids.this;
        let input = {
            let mut host = host.borrow_mut();
            host.shown.entry(id).or_default();
            host.time += 1.0 / 60.0;
            let mut viewports = host.infos();
            if std::mem::take(&mut host.closing) {
                viewports.entry(id).or_default().events.push(egui::ViewportEvent::Close);
            }
            egui::RawInput {
                viewport_id: id,
                viewports,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, window_rect().size())),
                events: std::mem::take(&mut host.events),
                time: Some(host.time),
                ..Default::default()
            }
        };
        let mut full = ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui));
        full.textures_delta.clear();
        let mut host = host.borrow_mut();
        host.commands.extend(full.viewport_output.get(&id).map(|output| output.commands.clone()).unwrap_or_default());
        if let Some(update) = full.platform_output.accesskit_update.take() {
            let nodes = update.nodes.iter().map(|(id, n)| Shown {
                id: *id,
                role: n.role(),
                label: n.label().unwrap_or_default().to_owned(),
                rect: n.bounds().map_or(Rect::NOTHING, |b| Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32))),
                enabled: !n.is_disabled(),
            });
            host.shown.insert(id, nodes.collect());
        }
    }
}

/// The app with "floated" in an OS window of its own and "docked", the active document, in the main window.
struct Desktop {
    h: Harness<'static, Box<PhotocraftApp>>,
    host: Rc<RefCell<Host>>,
}

impl Desktop {
    fn new() -> Self {
        let host = Rc::new(RefCell::new(Host::default()));
        let shared = host.clone();
        egui::Context::set_immediate_viewport_renderer(move |ctx, viewport| Host::render(&shared, ctx, viewport));
        let mut h = Harness::builder().with_size(vec2(1200.0, 800.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
            use craft::window::policy::{CaptionFamily, Captions, Decision, Desktop, DesktopKind, Frame};
            let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout: craft::window::Layout::default() });
            let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
            PhotocraftApp::setup_window(&cc.egui_ctx, crate::theme::AppTheme::pro(), Decision { frame, overridden: None, desktop }, None);
            cc.egui_ctx.set_embed_viewports(false);
            let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
            app.background_jobs = false;
            for (name, width) in [("floated", 200), ("docked", 320)] {
                app.run("file.new", json!({"width": width, "height": 150, "name": name})).unwrap();
            }
            app.sync_views();
            let document = app.session.documents()[0].doc.id;
            app.ui.document_windows.float(&ViewKey::first(document), window_rect()).expect("the document floats");
            app.session.set_active(1);
            app
        });
        h.run_steps(4);
        let mut desktop = Self { h, host };
        desktop.steps(3);
        assert_eq!(desktop.host.borrow().shown.len(), 1, "one OS window");
        assert_eq!(desktop.active(), "docked");
        desktop
    }

    fn steps(&mut self, n: usize) {
        for _ in 0..n {
            let infos = self.host.borrow().infos();
            let input = self.h.input_mut();
            input.focused = infos[&ViewportId::ROOT].focused == Some(true);
            input.viewports = infos;
            self.h.step();
        }
    }

    fn send(&mut self, events: Vec<Event>) {
        self.host.borrow_mut().events = events;
        self.steps(1);
    }

    fn click(&mut self, at: Pos2, button: PointerButton) {
        let press = |pressed| Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE };
        for events in [vec![Event::PointerMoved(at)], vec![press(true)], vec![press(false)]] {
            self.send(events);
        }
        self.steps(3);
    }

    fn active(&self) -> String {
        self.h.state().session.active().map(|st| st.doc.name.clone()).unwrap_or_default()
    }

    fn window(&self) -> ViewportId {
        *self.host.borrow().shown.keys().next().expect("the OS window")
    }

    fn nodes(&self, role: Role) -> Vec<Shown> {
        self.host.borrow().shown.values().flatten().filter(|n| n.role == role).cloned().collect()
    }

    /// The open menu's entries from top to bottom.
    fn rows(&self) -> Vec<Shown> {
        let mut rows = self.nodes(Role::MenuItem);
        rows.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
        rows
    }

    fn labels(&self) -> Vec<String> {
        self.rows().into_iter().map(|row| row.label).collect()
    }

    fn bar(&self) -> Rect {
        self.bar_node().rect
    }

    fn bar_node(&self) -> Shown {
        self.nodes(Role::Group).into_iter().find(|n| n.label.contains("floated") && n.rect.top() <= 1.0 && n.rect.height() < 60.0).expect("the title bar")
    }

    /// A point on the bar's free band, between the app mark and the centred title.
    fn band(&self) -> Pos2 {
        self.bar().left_center() + vec2(70.0, 0.0)
    }

    /// The context menu action of the bar's access node.
    fn ask_for_the_menu(&mut self) {
        let request = ActionRequest { action: Action::ShowContextMenu, target_tree: TreeId::ROOT, target_node: self.bar_node().id, data: None };
        self.send(vec![Event::AccessKitActionRequest(request)]);
        self.steps(3);
    }

    fn pick(&mut self, label: &str) {
        let at = self.rows().into_iter().find(|row| row.label == label).expect("the menu's row").rect.center();
        self.click(at, PointerButton::Primary);
    }
}

#[test]
fn a_right_click_on_the_title_bar_opens_its_menu_at_the_pointer() {
    let mut d = Desktop::new();
    let at = d.band();
    d.click(at, PointerButton::Secondary);
    assert_eq!(d.labels(), ROWS);
    let rows = d.rows();
    let first = rows[0].rect;
    assert!((first.left() - at.x).abs() < 40.0 && (first.top() - at.y).abs() < 40.0, "the menu {first:?} opens at {at:?}");
    let separated: Vec<bool> = rows.windows(2).map(|pair| pair[1].rect.top() - pair[0].rect.bottom() > 2.0).collect();
    assert_eq!(separated, [false, false, true, true]);
}

/// The system answers the hit test of the bar on Windows: it reports the right click, which arrives as a press and a
/// release in one pass.
#[test]
fn a_right_click_the_system_reports_opens_the_menu() {
    let mut d = Desktop::new();
    let at = d.band();
    let press = |pressed| Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
    d.send(vec![Event::PointerMoved(at), press(true), press(false)]);
    d.steps(3);
    assert_eq!(d.labels(), ROWS);
}

/// Every entry works on the document of the window it was opened in, though another one was active and the main window
/// keeps the keyboard, so only the click itself chooses the document.
#[test]
fn an_entry_acts_on_the_document_the_window_shows() {
    let mut d = Desktop::new();
    let at = d.band();
    for label in &ROWS {
        d.h.state_mut().session.set_active(1);
        d.steps(1);
        d.click(at, PointerButton::Secondary);
        d.pick(label);
        assert_eq!(d.active(), "floated", "{label}");
        assert!(d.labels().is_empty(), "{label} closes the menu");
        let dialog = d.h.state().top_dialog().unwrap_or_else(|| panic!("{label} opens its dialog"));
        let ctx = d.h.ctx.clone();
        crate::dialogs::cancel(d.h.state_mut(), &ctx, dialog).unwrap();
        d.steps(2);
        assert!(!d.h.state().dialog_open());
    }

    d.h.state_mut().session.set_active(1);
    d.steps(1);
    d.click(at, PointerButton::Secondary);
    d.pick("Duplicate…");
    let dialog = d.h.state().top_dialog().expect("Duplicate… opens its dialog");
    let ctx = d.h.ctx.clone();
    crate::dialogs::confirm(d.h.state_mut(), &ctx, dialog).unwrap();
    d.steps(2);
    let documents = d.h.state().session.documents();
    assert_eq!(documents.iter().map(|st| st.doc.size.width).collect::<Vec<_>>(), [200, 320, 200], "the window's document is copied");
}

/// The pick and the system's close arrive in one pass: the document is gone, and the command must not reach the other one.
#[test]
fn an_entry_picked_as_its_window_closes_leaves_the_other_document_alone() {
    let mut d = Desktop::new();
    let at = d.band();
    d.click(at, PointerButton::Secondary);
    let row = d.rows().into_iter().find(|row| row.label == "Image Size…").expect("the menu's row").rect.center();
    let press = |pressed| Event::PointerButton { pos: row, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    d.send(vec![Event::PointerMoved(row)]);
    d.send(vec![press(true)]);
    d.host.borrow_mut().closing = true;
    d.send(vec![press(false)]);
    d.steps(3);
    assert_eq!(d.h.state().session.documents().len(), 1, "the window closed its document");
    assert_eq!(d.active(), "docked");
    assert!(d.h.state().top_dialog().is_none(), "the command ran on the other document");
}

/// The dialog an entry opens lets releases through to the window but no press, so a right click there is a release alone.
#[test]
fn a_right_click_under_a_dialog_opens_nothing() {
    let mut d = Desktop::new();
    let at = d.band();
    d.click(at, PointerButton::Secondary);
    d.pick("Image Size…");
    assert!(d.h.state().dialog_open());
    d.click(at, PointerButton::Secondary);
    assert!(d.labels().is_empty(), "{:?}", d.labels());
    d.ask_for_the_menu();
    assert!(d.labels().is_empty(), "{:?}", d.labels());
}

/// On Windows the system reports a caption right click after the modal dropped the presses, and the runtime replays it
/// as a press and a release in one pass: that opens nothing under a dialog and keeps the active document.
#[test]
fn a_right_click_replayed_under_a_dialog_opens_nothing() {
    let mut d = Desktop::new();
    let at = d.band();
    d.click(at, PointerButton::Secondary);
    d.pick("Image Size…");
    assert!(d.h.state().dialog_open());
    d.h.state_mut().session.set_active(1);
    d.steps(1);
    assert_eq!(d.active(), "docked");
    let press = |pressed| Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
    d.send(vec![Event::PointerMoved(at), press(true), press(false)]);
    d.steps(3);
    assert!(d.labels().is_empty(), "{:?}", d.labels());
    assert_eq!(d.active(), "docked", "the click switched the active document");
}

#[test]
fn assistive_technology_opens_the_menu() {
    let mut d = Desktop::new();
    d.ask_for_the_menu();
    assert_eq!(d.labels(), ROWS);
    assert_eq!(d.active(), "floated");
}

#[test]
fn the_menu_stays_closed_after_full_screen_hid_its_window() {
    let mut d = Desktop::new();
    // Full screen hides the windows only when no document is in the main window.
    d.h.state_mut().run("file.close", json!({"save": false})).unwrap();
    d.steps(3);
    assert_eq!(d.active(), "floated");
    let at = d.band();
    d.click(at, PointerButton::Secondary);
    assert_eq!(d.labels(), ROWS);
    d.h.state_mut().ui.view.screen_mode = ScreenMode::FullScreen;
    d.steps(4);
    d.h.state_mut().ui.view.screen_mode = ScreenMode::Standard;
    d.host.borrow_mut().shown.clear();
    d.steps(4);
    assert!(d.bar().is_positive(), "the window is back");
    assert!(d.labels().is_empty(), "{:?}", d.labels());
}

#[test]
fn an_entry_is_enabled_as_in_the_menu_bar() {
    let mut d = Desktop::new();
    let at = d.band();
    // The press gives the window the keyboard before the menu opens on the release.
    d.host.borrow_mut().focused = true;
    d.click(at, PointerButton::Secondary);
    assert!(d.rows().iter().all(|row| row.enabled));
    d.send(vec![Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    d.steps(3);
    assert!(d.labels().is_empty(), "Esc closes the menu");

    let ctx = d.h.ctx.clone();
    crate::menus::invoke(d.h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    d.steps(2);
    d.click(at, PointerButton::Secondary);
    let bar: Vec<bool> = ["image.duplicate", "image.imageSize", "image.canvasSize", "file.fileInfo", "file.print"]
        .iter()
        .map(|id| crate::menus::is_enabled(d.h.state(), id))
        .collect();
    assert_eq!(d.rows().iter().map(|row| row.enabled).collect::<Vec<_>>(), bar);
}

/// A right click neither moves, docks nor closes the window, and the app mark, the caption buttons and the canvas open
/// no title bar menu, nor does a drag from the canvas that ends on the bar.
#[test]
fn a_right_click_leaves_the_window_and_the_rest_of_the_bar_alone() {
    let mut d = Desktop::new();
    d.host.borrow_mut().commands.clear();
    let at = d.band();
    d.click(at, PointerButton::Secondary);
    assert_eq!(d.labels(), ROWS);
    d.click(d.bar().center() + vec2(0.0, 250.0), PointerButton::Primary);
    assert!(d.labels().is_empty(), "a click outside closes the menu");
    let mark = d.bar().left_center() + vec2(16.0, 0.0);
    d.click(mark, PointerButton::Secondary);
    assert!(d.labels().is_empty(), "the app mark: {:?}", d.labels());
    let regions = WindowHost::of(&d.h.ctx).caption_regions(d.window()).expect("the bar's caption buttons");
    assert_eq!(regions.buttons.len(), 3);
    for (_, button) in regions.buttons {
        d.click(button.center(), PointerButton::Secondary);
        assert!(d.labels().is_empty(), "a caption button: {:?}", d.labels());
    }

    let canvas = d.bar().center() + vec2(0.0, 200.0);
    let press = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
    for events in [vec![Event::PointerMoved(canvas)], vec![press(canvas, true)], vec![Event::PointerMoved(at)], vec![press(at, false)]] {
        d.send(events);
    }
    d.steps(3);
    assert_ne!(d.labels(), ROWS, "a drag that ends on the bar");

    let app = d.h.state();
    assert_eq!(app.ui.document_windows.floating.len(), 1);
    assert_eq!(app.session.documents().len(), 2);
    let commands = d.host.borrow().commands.clone();
    let moved = |c: &ViewportCommand| {
        matches!(
            c,
            ViewportCommand::StartDrag
                | ViewportCommand::OuterPosition(_)
                | ViewportCommand::Close
                | ViewportCommand::Maximized(_)
                | ViewportCommand::Minimized(_)
        )
    };
    assert!(!commands.iter().any(moved), "{commands:?}");
}
