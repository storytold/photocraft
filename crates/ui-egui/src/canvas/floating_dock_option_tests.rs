//! #26018: Preferences › Workspace › Enable Floating Document Window Docking decides whether a floating document window
//! dragged onto the main window's tabs docks there, and Ctrl (Cmd on macOS) held in the drag reverses it. Both moves are
//! driven: the one whose press and release the window sees, and the one the OS runs on its own.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use egui::{Event, Modifiers, PointerButton, Pos2, Rect, Shape, ViewportId, pos2, vec2};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::ViewKey;

type App = Box<PhotocraftApp>;

/// Where the tests hold the floating window's title bar, in the window's points.
const GRAB: Pos2 = pos2(60.0, 10.0);

/// Where the floating window opens on the desktop, off the main window's tabs.
fn opens_at() -> Rect {
    Rect::from_min_size(pos2(100.0, 200.0), vec2(500.0, 400.0))
}

/// A stand-in for the window system: each floating window's pass runs on the harness's context with its own input.
struct Desktop {
    events: HashMap<ViewportId, Vec<Event>>,
    /// The floating window opened last.
    window: Option<ViewportId>,
    /// Where it is on the desktop.
    place: Rect,
    modifiers: Modifiers,
    time: f64,
    /// Something in the window discards the pass that hears the button go up, so the window's body runs again.
    discards_the_release: bool,
    /// How many passes ran the window's body more than once.
    reruns: usize,
}

impl Desktop {
    fn infos(&self) -> egui::ViewportIdMap<egui::ViewportInfo> {
        let info = |rect: Rect, focused: bool| egui::ViewportInfo {
            inner_rect: Some(rect),
            outer_rect: Some(rect),
            focused: Some(focused),
            native_pixels_per_point: Some(1.0),
            ..Default::default()
        };
        let main = (ViewportId::ROOT, info(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0)), false));
        std::iter::once(main).chain(self.window.map(|id| (id, info(self.place, true)))).collect()
    }

    fn render(desktop: &RefCell<Self>, ctx: &egui::Context, mut viewport: egui::ImmediateViewport<'_>) {
        let id = viewport.ids.this;
        let input = {
            let mut desktop = desktop.borrow_mut();
            desktop.window = Some(id);
            desktop.time += 1.0 / 60.0;
            let mut events = vec![Event::ModifiersChanged(desktop.modifiers)];
            events.extend(desktop.events.remove(&id).unwrap_or_default());
            egui::RawInput {
                viewport_id: id,
                viewports: desktop.infos(),
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, desktop.place.size())),
                events,
                focused: true,
                time: Some(desktop.time),
                ..Default::default()
            }
        };
        let discards = desktop.borrow().discards_the_release;
        let mut runs = 0;
        let mut output = ctx.run_ui(input, |ui| {
            (viewport.viewport_ui_cb)(ui);
            runs += 1;
            if discards && ui.input(|i| i.pointer.primary_released()) {
                ui.ctx().request_discard("the test runs the window's body again");
            }
        });
        output.textures_delta.clear();
        if runs > 1 {
            desktop.borrow_mut().reruns += 1;
        }
    }
}

/// How the window is moved.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Move {
    /// The window sees the press and the release on its title bar.
    TitleBar,
    /// The OS runs the move and the app reads the button, the pointer and Ctrl from it.
    Os,
}

struct Rig {
    h: Harness<'static, App>,
    desktop: Rc<RefCell<Desktop>>,
    /// What the OS tells of the primary button, the pointer on the main window and Ctrl.
    down: Rc<Cell<bool>>,
    pointer: Rc<Cell<Option<Pos2>>>,
    command: Rc<Cell<bool>>,
}

impl Rig {
    /// Three documents, the first one floating and the others in the tabs, with the option set to `docking`.
    fn new(how: Move, docking: bool) -> Self {
        Self::floating(how, docking, false)
    }

    /// [`Rig::new`], or with a second view of the first document floating and its first one in the tabs.
    fn floating(how: Move, docking: bool, second_view: bool) -> Self {
        let desktop = Rc::new(RefCell::new(Desktop {
            events: HashMap::new(),
            window: None,
            place: opens_at(),
            modifiers: Modifiers::NONE,
            time: 0.0,
            discards_the_release: false,
            reruns: 0,
        }));
        let shared = Rc::clone(&desktop);
        egui::Context::set_immediate_viewport_renderer(move |ctx, viewport| Desktop::render(&shared, ctx, viewport));
        let h = Harness::builder().with_size(vec2(900.0, 700.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
            use craft::window::policy::{CaptionFamily, Captions, Decision, Desktop, DesktopKind, Frame};
            let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout: craft::window::Layout::default() });
            let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
            PhotocraftApp::setup_window(&cc.egui_ctx, crate::theme::AppTheme::pro(), Decision { frame, overridden: None, desktop }, None);
            cc.egui_ctx.set_embed_viewports(false);
            let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
            app.background_jobs = false;
            for name in ["Floating", "B", "C"] {
                app.run("file.new", json!({"width": 200, "height": 150, "name": name})).unwrap();
            }
            app.run("prefs.set", json!({"path": "workspace.enableFloatingDocumentWindowDocking", "value": docking})).unwrap();
            app.sync_views();
            let first = app.session.documents()[0].doc.id;
            let mut key = ViewKey::first(first);
            if second_view {
                app.session.set_active(0);
                crate::menus::invoke(&mut app, &cc.egui_ctx, "window.arrange.newWindowForDocument", json!({})).unwrap();
                key = crate::canvas::document_windows::active_key(&app).expect("the new view is active");
                assert_ne!(key, ViewKey::first(first), "a second view opened");
            }
            assert!(app.ui.document_windows.float(&key, opens_at()).is_some(), "the document floats");
            app
        });
        let mut rig = Self { h, desktop, down: Rc::default(), pointer: Rc::default(), command: Rc::default() };
        if how == Move::Os {
            rig.read_the_os();
        }
        rig.steps(5);
        rig
    }

    fn read_the_os(&mut self) {
        let pointer = Rc::clone(&self.pointer);
        let app = self.h.state_mut();
        app.services.cursor_pos = Some(Box::new(move |_| pointer.get()));
        app.services.primary_down = Some(Box::new(|| OS_DOWN.with(Cell::get)));
        app.services.command_down = Some(Box::new(|| Some(OS_COMMAND.with(Cell::get))));
    }

    fn steps(&mut self, n: usize) {
        OS_DOWN.with(|down| down.set(self.down.get()));
        OS_COMMAND.with(|command| command.set(self.command.get()));
        for _ in 0..n {
            let input = self.h.input_mut();
            input.viewports = self.desktop.borrow().infos();
            input.focused = false;
            self.h.step();
        }
    }

    fn event(&mut self, event: Event) {
        let mut desktop = self.desktop.borrow_mut();
        let id = desktop.window.expect("the floating window opened");
        desktop.events.entry(id).or_default().push(event);
    }

    fn button(&mut self, how: Move, pressed: bool) {
        self.down.set(pressed);
        if how == Move::TitleBar {
            let modifiers = self.desktop.borrow().modifiers;
            self.event(Event::PointerMoved(GRAB));
            self.event(Event::PointerButton { pos: GRAB, button: PointerButton::Primary, pressed, modifiers });
        }
    }

    /// Ctrl (Cmd on macOS), as the way the window moves tells it. In an OS move the window's own input hears nothing.
    fn hold_command(&mut self, how: Move, held: bool) {
        match how {
            Move::TitleBar => self.desktop.borrow_mut().modifiers = if held { Modifiers::COMMAND } else { Modifiers::NONE },
            Move::Os => self.command.set(held),
        }
    }

    /// Moves the held window so the pointer is at `at` in the main window.
    fn drag_to(&mut self, at: Pos2) {
        self.pointer.set(Some(at));
        self.desktop.borrow_mut().place = Rect::from_min_size(at - GRAB.to_vec2(), opens_at().size());
        self.steps(2);
    }

    fn over_tabs(&self) -> Pos2 {
        self.h.state().dock_drop_rect.expect("the tab strip shows").center()
    }

    fn floats(&self) -> bool {
        !self.h.state().ui.document_windows.floating.is_empty()
    }

    /// The names of the tabs in the main window, in order.
    fn tabs(&self) -> Vec<String> {
        let app = self.h.state();
        crate::canvas::tabs::docked_view_keys(app).into_iter().map(|(i, _)| app.session.documents()[i].doc.name.clone()).collect()
    }

    /// Whether the main window shows a frame in the theme's accent colour round the document area, tabs included.
    fn marked(&self) -> bool {
        fn frames(shape: &Shape, out: &mut Vec<egui::epaint::RectShape>) {
            match shape {
                Shape::Vec(shapes) => shapes.iter().for_each(|shape| frames(shape, out)),
                Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| frames(&clipped.shape, out)),
                Shape::Rect(rect) => out.push(rect.clone()),
                _ => {}
            }
        }
        let app = self.h.state();
        let accent = crate::theme::Tokens::get(&self.h.ctx).accent;
        let (tabs, documents) = (app.dock_drop_rect.expect("the tab strip"), app.document_arrange_area.expect("the document area"));
        let mut rects = Vec::new();
        self.h.output().shapes.iter().for_each(|clipped| frames(&clipped.shape, &mut rects));
        rects.iter().any(|rect| {
            rect.stroke.width > 0.0
                && rect.stroke.color == accent
                && rect.rect.expand(0.5).contains_rect(tabs)
                && rect.rect.expand(0.5).contains_rect(documents)
        })
    }
}

// The OS's answers for the services, whose functions may cross threads and so cannot hold the rig's cells.
thread_local! {
    static OS_DOWN: Cell<bool> = const { Cell::new(false) };
    static OS_COMMAND: Cell<bool> = const { Cell::new(false) };
}

/// The option and Ctrl decide together, the same for both moves: a window held over the tabs shows the frame exactly
/// when letting go docks it, and it docks as the last tab with its document active.
#[test]
fn the_option_and_ctrl_decide_whether_a_window_dropped_on_the_tabs_docks() {
    for how in [Move::TitleBar, Move::Os] {
        for (docking, command) in [(true, false), (false, false), (true, true), (false, true)] {
            let case = format!("{how:?}, option {docking}, Ctrl {command}");
            let docks = docking != command;
            let mut rig = Rig::new(how, docking);
            assert_eq!(rig.tabs(), ["B", "C"], "{case}");
            rig.hold_command(how, command);
            rig.button(how, true);
            rig.steps(1);
            rig.drag_to(pos2(450.0, 400.0));
            assert!(!rig.marked(), "{case}: no frame away from the tabs");
            let tabs = rig.over_tabs();
            rig.drag_to(tabs);
            assert_eq!(rig.marked(), docks, "{case}: the frame while over the tabs");
            assert!(rig.floats(), "{case}: a held window does not dock yet");
            rig.button(how, false);
            rig.steps(3);
            assert_eq!(rig.floats(), !docks, "{case}: after the drop");
            assert!(!rig.marked(), "{case}: the frame ends with the drag");
            if docks {
                assert_eq!(rig.tabs(), ["B", "C", "Floating"], "{case}: it is the last tab");
                let active = rig.h.state().session.active().map(|st| st.doc.name.clone());
                assert_eq!(active.as_deref(), Some("Floating"), "{case}: its document is active");
            }
        }
    }
}

/// Ctrl counts as it is held when the window is let go, and the frame follows it while the window rests on the tabs.
#[test]
fn ctrl_pressed_or_let_go_while_over_the_tabs_changes_the_outcome() {
    for how in [Move::TitleBar, Move::Os] {
        let mut rig = Rig::new(how, false);
        rig.button(how, true);
        rig.steps(1);
        let tabs = rig.over_tabs();
        rig.drag_to(tabs);
        assert!(!rig.marked(), "{how:?}: the option is off");
        rig.hold_command(how, true);
        rig.steps(2);
        assert!(rig.marked(), "{how:?}: Ctrl brings the frame");
        rig.hold_command(how, false);
        rig.steps(2);
        assert!(!rig.marked(), "{how:?}: and letting it go takes it away");
        rig.button(how, false);
        rig.steps(3);
        assert!(rig.floats(), "{how:?}: let go without Ctrl it keeps floating");
    }
}

/// A second view of a document whose first view is in the tabs docks beside it: no tab that was not dropped moves.
#[test]
fn a_second_view_docks_beside_its_documents_tab() {
    for how in [Move::TitleBar, Move::Os] {
        let mut rig = Rig::floating(how, true, true);
        assert_eq!(rig.tabs(), ["Floating", "B", "C"], "{how:?}: the first view is a tab");
        rig.button(how, true);
        rig.steps(1);
        let tabs = rig.over_tabs();
        rig.drag_to(tabs);
        rig.button(how, false);
        rig.steps(3);
        assert!(!rig.floats(), "{how:?}: it docks");
        assert_eq!(rig.tabs(), ["Floating", "Floating", "B", "C"], "{how:?}: beside the first view");
    }
}

/// Docking only reorders the documents: moved pixels that still float in the active one keep floating, without a
/// History step.
#[test]
fn docking_leaves_a_floating_selection_floating() {
    for how in [Move::TitleBar, Move::Os] {
        let mut rig = Rig::new(how, true);
        rig.button(how, true);
        rig.steps(1);
        let tabs = rig.over_tabs();
        rig.drag_to(tabs);
        let app = rig.h.state_mut();
        app.run("select.rect", json!({"x": 10, "y": 10, "width": 40, "height": 40})).unwrap();
        app.run("select.float", json!({"dx": 5, "dy": 0})).unwrap();
        let active = app.session.active().expect("a document is active");
        let (id, steps) = (active.doc.id, active.history.entries().len());
        rig.button(how, false);
        rig.steps(3);
        assert_eq!(rig.tabs(), ["B", "C", "Floating"], "{how:?}: it docks as the last tab");
        let documents = rig.h.state().session.documents();
        let document = documents.iter().find(|st| st.doc.id == id).expect("the document is still open");
        assert!(photocraft_engine::float_cmds::floating(document).is_some(), "{how:?}: the piece still floats");
        assert_eq!(document.history.entries().len(), steps, "{how:?}: no History step");
    }
}

/// A window whose body runs a second time in the pass of the drop, without that pass's events, still docks.
#[test]
fn a_drop_seen_only_by_the_first_run_of_the_windows_body_docks() {
    let how = Move::TitleBar;
    let mut rig = Rig::new(how, true);
    rig.desktop.borrow_mut().discards_the_release = true;
    rig.button(how, true);
    rig.steps(1);
    let tabs = rig.over_tabs();
    rig.drag_to(tabs);
    rig.button(how, false);
    rig.steps(3);
    assert!(rig.desktop.borrow().reruns > 0, "the body ran twice in the pass of the drop");
    assert!(!rig.floats(), "it docks");
}

/// A dialog that holds a tab's position (Apply Image's Source) or refuses `document.move` (the live-shape question) may
/// be open while a window is dragged: it offers no dock target, so the window keeps floating, shows no frame, and the
/// document order stays as it was.
#[test]
fn a_window_dropped_on_the_tabs_while_a_dialog_is_open_keeps_floating() {
    for how in [Move::TitleBar, Move::Os] {
        let mut rig = Rig::new(how, true);
        let ctx = rig.h.ctx.clone();
        crate::menus::invoke(rig.h.state_mut(), &ctx, "image.applyImage", json!({})).expect("Apply Image opens");
        rig.steps(3);
        assert!(rig.h.state().dialog_open(), "{how:?}: the dialog is open");
        let order = |rig: &Rig| rig.h.state().session.documents().iter().map(|st| st.doc.name.clone()).collect::<Vec<_>>();
        let before = order(&rig);
        rig.button(how, true);
        rig.steps(1);
        let tabs = rig.over_tabs();
        rig.drag_to(tabs);
        assert!(!rig.marked(), "{how:?}: no frame under a dialog");
        rig.button(how, false);
        rig.steps(3);
        assert!(rig.floats(), "{how:?}: the window keeps floating");
        assert_eq!(order(&rig), before, "{how:?}: the document order is unchanged");
        assert_eq!(rig.tabs(), ["B", "C"], "{how:?}: no tab was added");
    }
}
