//! #19794: minimising the active document's floating window activates the frontmost other visible document.
//! An OS-viewport stand-in reports each floating window's focus and minimised state to the normal window path.

use crate::PhotocraftApp;
use crate::state::ViewKey;
use egui::{Pos2, Rect, ViewportId, pos2, vec2};
use egui_kittest::Harness;
use serde_json::json;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

#[derive(Default)]
struct Host {
    windows: HashMap<ViewportId, (String, Rect)>,
    focused: Option<ViewportId>,
    minimized: HashSet<ViewportId>,
    /// Windows whose OS close button was pressed.
    closing: HashSet<ViewportId>,
    time: f64,
}

impl Host {
    fn infos(&self) -> egui::ViewportIdMap<egui::ViewportInfo> {
        let info = |rect: Rect, id| egui::ViewportInfo {
            inner_rect: Some(rect),
            outer_rect: Some(rect),
            focused: Some(self.focused.unwrap_or(ViewportId::ROOT) == id),
            minimized: Some(self.minimized.contains(&id)),
            events: if self.closing.contains(&id) { vec![egui::ViewportEvent::Close] } else { Vec::new() },
            native_pixels_per_point: Some(1.0),
            ..Default::default()
        };
        std::iter::once((ViewportId::ROOT, info(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0)), ViewportId::ROOT)))
            .chain(self.windows.iter().map(|(&id, (_, rect))| (id, info(*rect, id))))
            .collect()
    }
    fn render(shared: &RefCell<Self>, ctx: &egui::Context, mut viewport: egui::ImmediateViewport<'_>) {
        let id = viewport.ids.this;
        let (time, size, infos, focused) = {
            let mut host = shared.borrow_mut();
            let title = viewport.builder.title.clone().unwrap_or_else(|| host.windows.get(&id).map_or(String::new(), |(title, _)| title.clone()));
            let rect = host
                .windows
                .get(&id)
                .map_or_else(|| Rect::from_min_size(pos2(80.0 + 60.0 * host.windows.len() as f32, 80.0), vec2(400.0, 300.0)), |(_, rect)| *rect);
            host.windows.insert(id, (title, rect));
            host.time += 1.0 / 60.0;
            (host.time, viewport.builder.inner_size.unwrap_or(rect.size()), host.infos(), host.focused == Some(id))
        };
        let input = egui::RawInput {
            viewport_id: id,
            viewports: infos,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            focused,
            time: Some(time),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui));
        output.textures_delta.clear();
    }
}

/// Opens documents named `names`, each floating in its own window, except the ones `docked` names.
fn open_documents(app: &mut PhotocraftApp, names: &[&str], docked: &[&str]) {
    for name in names {
        app.run("file.new", json!({"name":name,"width":64,"height":48,"background":"white"})).unwrap();
    }
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.panels.context_task_bar = false;
    for (i, name) in names.iter().enumerate().filter(|(_, name)| !docked.contains(name)) {
        let rect = Rect::from_min_size(pos2(80.0 + 60.0 * i as f32, 80.0), vec2(400.0, 300.0));
        let key = first_view(app, name);
        app.ui.document_windows.float(&key, rect).unwrap();
    }
}

/// The first view of the document named `name`.
fn first_view(app: &PhotocraftApp, name: &str) -> ViewKey {
    ViewKey::first(app.session.documents().iter().find(|state| state.doc.name == name).unwrap().doc.id)
}

type H = Harness<'static, Box<PhotocraftApp>>;
struct Desktop {
    h: H,
    host: Rc<RefCell<Host>>,
}

impl Desktop {
    /// Documents named `names`, each floating in its own window, except the ones `docked` names.
    fn new(names: &'static [&'static str], docked: &'static [&'static str]) -> Self {
        let host = Rc::new(RefCell::new(Host::default()));
        let shared = host.clone();
        egui::Context::set_immediate_viewport_renderer(move |ctx, viewport| Host::render(&shared, ctx, viewport));
        // With OS windows the app asks for a repaint in every pass, so the start would use up any number of steps.
        let h = Harness::builder().with_size(vec2(1400.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(4).build_eframe(|cc| {
            use craft::window::policy::{CaptionFamily, Captions, Decision, Desktop, DesktopKind, Frame};
            let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout: craft::window::Layout::default() });
            let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
            PhotocraftApp::setup_window(&cc.egui_ctx, crate::theme::AppTheme::pro(), Decision { frame, overridden: None, desktop }, None);
            cc.egui_ctx.set_embed_viewports(false);
            let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
            app.background_jobs = false;
            crate::panel_docking::probe::only_documents(&mut app);
            open_documents(&mut app, names, docked);
            app
        });
        let mut result = Self { h, host };
        result.steps(6);
        assert_eq!(result.host.borrow().windows.len(), names.len() - docked.len(), "one OS viewport per floating document");
        result
    }
    fn steps(&mut self, count: usize) {
        for _ in 0..count {
            let infos = self.host.borrow().infos();
            let focused = self.host.borrow().focused.unwrap_or(ViewportId::ROOT) == ViewportId::ROOT;
            self.h.input_mut().viewports = infos;
            self.h.input_mut().focused = focused;
            self.h.step();
        }
    }
    fn viewport(&self, name: &str) -> ViewportId {
        self.host.borrow().windows.iter().find(|(_, (title, _))| title.starts_with(name)).map(|(&id, _)| id).unwrap()
    }
    fn index(&self, name: &str) -> usize {
        self.h.state().session.documents().iter().position(|state| state.doc.name == name).unwrap()
    }
    fn active(&self) -> Option<usize> {
        self.h.state().session.active_index()
    }
    /// A second view of the active document in its own OS window, as Window › New Window used to open.
    fn new_view(&mut self) -> ViewportId {
        let before: HashSet<ViewportId> = self.host.borrow().windows.keys().copied().collect();
        let id = self.h.state().session.active().expect("an active document").doc.id;
        let view = self.h.state().ui.views[self.active().expect("an active document")].clone();
        let state = self.h.state_mut();
        let key = state.ui.extra_views.mint(id);
        state.ui.document_windows.new_window_for(&key, Rect::from_min_size(pos2(300.0, 200.0), vec2(400.0, 300.0)));
        state.ui.extra_views.insert(key, view);
        self.steps(3);
        self.host.borrow().windows.keys().copied().find(|id| !before.contains(id)).expect("the second view's OS window")
    }
    /// Gives `name`'s window OS focus (`None`: the main window), as a click on it does.
    fn focus(&mut self, name: Option<&str>) {
        let viewport = name.map(|name| self.viewport(name));
        self.focus_viewport(viewport);
    }
    fn focus_viewport(&mut self, viewport: Option<ViewportId>) {
        self.host.borrow_mut().focused = viewport;
        self.steps(3);
    }
    /// Minimises `name`'s window as the OS – button does: the window loses focus, which goes to no window of the app.
    fn minimise(&mut self, name: &str) {
        self.minimise_viewport(self.viewport(name));
    }
    fn minimise_viewport(&mut self, viewport: ViewportId) {
        let mut host = self.host.borrow_mut();
        host.minimized.insert(viewport);
        host.focused = Some(ViewportId::from_hash_of("outside the app"));
        drop(host);
        self.steps(3);
    }
    /// Minimises `minimised`'s window and presses `closed`'s OS close button, both reported in the same pass.
    fn minimise_and_close(&mut self, minimised: &str, closed: &str) {
        let (minimised, closed) = (self.viewport(minimised), self.viewport(closed));
        self.minimise_and_close_viewports(minimised, closed);
    }
    fn minimise_and_close_viewports(&mut self, minimised: ViewportId, closed: ViewportId) {
        let mut host = self.host.borrow_mut();
        host.minimized.insert(minimised);
        host.closing.insert(closed);
        host.focused = Some(ViewportId::from_hash_of("outside the app"));
        drop(host);
        self.steps(1);
        self.host.borrow_mut().closing.clear();
        self.steps(2);
    }
}

#[test]
fn minimising_a_second_view_keeps_the_document_active_in_the_main_window() {
    let mut desktop = Desktop::new(&["Other", "Docked"], &["Docked"]);
    let docked = desktop.index("Docked");
    assert_eq!(desktop.active(), Some(docked));
    let second = desktop.new_view();
    desktop.focus(Some("Other"));
    desktop.focus_viewport(Some(second));
    assert_eq!(desktop.active(), Some(docked));
    desktop.minimise_viewport(second);
    assert_eq!(desktop.active(), Some(docked), "the main view keeps its document active even behind Other");

    let app = desktop.h.state();
    let canvas = super::CanvasHost::main(docked).canvas_id();
    assert!(super::ToolHost::shown_space(app.ctx(), canvas).is_some(), "the document is still drawn in the main window");
}

#[test]
fn minimising_a_duplicate_keeps_the_document_active_in_a_floating_window_behind_another_document() {
    let mut desktop = Desktop::new(&["Other", "Front"], &[]);
    let front = desktop.index("Front");
    desktop.focus(Some("Front"));
    let primary = desktop.viewport("Front");
    let second = desktop.new_view();
    desktop.focus(Some("Other"));
    desktop.focus_viewport(Some(second));
    assert_eq!(desktop.active(), Some(front));
    desktop.minimise_viewport(second);
    assert_eq!(desktop.active(), Some(front), "the original floating view is still visible behind Other");
    desktop.minimise_viewport(primary);
    assert_eq!(desktop.active(), Some(desktop.index("Other")), "minimising the last view hands off to Other");
}

#[test]
fn a_minimised_main_window_does_not_keep_its_document_active() {
    let mut desktop = Desktop::new(&["Other", "Docked"], &["Docked"]);
    let docked = desktop.index("Docked");
    let second = desktop.new_view();
    desktop.focus(Some("Other"));
    desktop.focus_viewport(Some(second));
    assert_eq!(desktop.active(), Some(docked));
    desktop.minimise_viewport(ViewportId::ROOT);
    desktop.minimise_viewport(second);
    assert_eq!(desktop.active(), Some(desktop.index("Other")), "the minimised docked view is no successor");
}

#[test]
fn home_does_not_count_as_a_visible_document_view() {
    let mut desktop = Desktop::new(&["Other", "Docked"], &["Docked"]);
    let docked = desktop.index("Docked");
    let second = desktop.new_view();
    desktop.focus(Some("Other"));
    desktop.focus_viewport(Some(second));
    assert_eq!(desktop.active(), Some(docked));
    let ctx = desktop.h.ctx.clone();
    crate::menus::invoke(desktop.h.state_mut(), &ctx, "window.home", json!({})).unwrap();
    desktop.steps(2);
    assert!(desktop.h.state().drop_canvas_rect.is_none(), "Home covers the docked view");
    desktop.minimise_viewport(second);
    assert_eq!(desktop.active(), Some(desktop.index("Other")));
}

#[test]
fn minimising_the_active_window_activates_the_window_behind_it() {
    let mut desktop = Desktop::new(&["Back", "Behind", "Front"], &[]);
    for name in ["Behind", "Back", "Front"] {
        desktop.focus(Some(name));
    }
    let (front, back) = (desktop.index("Front"), desktop.index("Back"));
    assert_eq!(desktop.active(), Some(front), "focusing a floating window activates its document");
    desktop.minimise("Front");
    assert_ne!(desktop.active(), Some(front), "the minimised window's document no longer stays active");
    assert_eq!(desktop.active(), Some(back), "the window focused just before the minimised one comes next");
}

#[test]
fn minimising_the_active_window_falls_back_to_the_docked_document() {
    let mut desktop = Desktop::new(&["Docked", "Floating"], &["Docked"]);
    desktop.focus(Some("Floating"));
    let floating = desktop.index("Floating");
    assert_eq!(desktop.active(), Some(floating));
    desktop.minimise("Floating");
    assert_eq!(desktop.active(), Some(desktop.index("Docked")), "the main window's document is the visible one left");
}

#[test]
fn minimising_an_inactive_window_or_the_last_visible_one_keeps_the_active_document() {
    let mut desktop = Desktop::new(&["One", "Two"], &[]);
    desktop.focus(Some("Two"));
    desktop.focus(Some("One"));
    let one = desktop.index("One");
    assert_eq!(desktop.active(), Some(one));
    desktop.minimise("Two");
    assert_eq!(desktop.active(), Some(one), "minimising a window whose document is not active changes nothing");
    desktop.minimise("One");
    assert_eq!(desktop.active(), Some(one), "with no other document visible the active one stays");
}

#[test]
fn closing_an_earlier_document_in_the_same_pass_keeps_the_handoff() {
    // Windows are drawn Front, Behind, Closed; Closed's document comes first in the session, so closing it in the
    // pass that minimises Front shifts Front's index after Front's window has been read.
    let mut desktop = Desktop::new(&["Front", "Behind", "Closed"], &[]);
    let closed = desktop.index("Closed");
    desktop.h.state_mut().run("document.move", json!({"document": closed, "to": 0})).unwrap();
    desktop.steps(2);
    assert_eq!(desktop.index("Closed"), 0);
    desktop.focus(Some("Behind"));
    desktop.focus(Some("Front"));
    assert_eq!(desktop.active(), Some(desktop.index("Front")));
    desktop.minimise_and_close("Front", "Closed");
    assert!(desktop.h.state().session.documents().iter().all(|state| state.doc.name != "Closed"), "the closed document is gone");
    assert_eq!(desktop.active(), Some(desktop.index("Behind")), "the window behind the minimised one still takes over");
}

#[test]
fn a_second_view_closed_in_the_same_pass_does_not_keep_the_document_active() {
    // Front's second view sits right behind Front's own window; closing it in the pass that minimises Front leaves
    // Front with no visible window, so Behind takes over.
    let mut desktop = Desktop::new(&["Behind", "Front"], &[]);
    let primary = desktop.viewport("Front");
    let second = desktop.new_view();
    desktop.focus(Some("Behind"));
    desktop.focus_viewport(Some(second));
    desktop.focus_viewport(Some(primary));
    let front = desktop.index("Front");
    assert_eq!(desktop.active(), Some(front));
    desktop.minimise_and_close_viewports(primary, second);
    assert_eq!(desktop.active(), Some(desktop.index("Behind")), "the closed second view is no successor");
}

/// An app that draws nothing, with Docked in the main window, a window for each of `floating`, and Docked's second view
/// as the shown and active tab of Floating's window. Returns the second view and that window too.
fn undrawn(floating: &[&str]) -> (Box<PhotocraftApp>, ViewKey, u64) {
    let mut app = PhotocraftApp::with_context(egui::Context::default(), photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    open_documents(&mut app, &[&["Docked"], floating].concat(), &["Docked"]);
    let (second, window) = second_view_in_floating_window(&mut app);
    (app, second, window)
}

/// Docked's second view as the shown and active tab of Floating's window (Window › Arrange › New Window for Document,
/// the new view joining the floating window in front). Returns the second view and the window.
fn second_view_in_floating_window(app: &mut PhotocraftApp) -> (ViewKey, u64) {
    let (docked, floating) = (first_view(app, "Docked"), first_view(app, "Floating"));
    let view = super::view_of(app, docked).unwrap();
    let second = app.ui.extra_views.mint(docked.doc);
    app.ui.extra_views.insert(second, view);
    let (group, _) = app.ui.document_windows.floating.iter_mut().find(|(g, _)| g.documents.contains(&floating)).expect("Floating's window");
    group.documents.push(second);
    group.shown = Some(second);
    let window = group.id;
    super::activate_view(app, second);
    assert_eq!(super::active_key(app), Some(second));
    (second, window)
}

/// Chooses Floating's own tab in `window`, after Docked's first view was activated last of its two.
fn choose_floatings_tab(app: &mut PhotocraftApp, window: u64) {
    let (docked, floating) = (first_view(app, "Docked"), first_view(app, "Floating"));
    super::activate_view(app, docked);
    let (group, _) = app.ui.document_windows.floating.iter_mut().find(|(g, _)| g.id == window).expect("Floating's window");
    group.shown = Some(floating);
    super::activate_view(app, floating);
    assert_eq!(super::active_key(app), Some(floating));
}

/// Presses the close button of `window`, which shows `key` and holds the keyboard. `activated_by`: the window whose
/// focus gain activated a view in the same pass.
fn press_window_close(app: &mut PhotocraftApp, key: ViewKey, window: u64, activated_by: Option<u64>) {
    let ctx = app.ctx().clone();
    super::close_views(app, &ctx, vec![super::ClosedView { key, window, focused: true, tab: false }], activated_by);
}

/// Presses the × of `key`'s tab in `window`.
fn press_tab_close(app: &mut PhotocraftApp, key: ViewKey, window: u64, focused: bool) {
    let ctx = app.ctx().clone();
    let mut events = vec![craft::ui::tabs::DocumentTabsEvent::CloseRequested(crate::canvas::tabs::DocTab::View(key))];
    let mut closed = Vec::new();
    super::take_view_closes(&mut events, window, focused, &mut closed);
    assert!(events.is_empty(), "the close goes through the window's closes");
    super::close_views(app, &ctx, closed, None);
}

#[test]
fn closing_a_second_view_in_a_focused_window_of_tabs_activates_the_view_left_in_it() {
    // The window's close button closes only the second view; the window stays, showing Floating, and keeps the
    // keyboard, so Floating becomes the active document.
    let (mut app, second, window) = undrawn(&["Floating"]);
    let (docked, floating) = (first_view(&app, "Docked"), first_view(&app, "Floating"));
    press_window_close(&mut app, second, window, None);
    assert_eq!(app.ui.document_windows.floating.len(), 1, "the window stays");
    assert_eq!(app.ui.document_windows.floating[0].0.documents, vec![floating], "only the second view's tab went");
    assert_eq!(super::views_of(&app, docked.doc), vec![docked], "Docked stays open");
    assert_eq!(super::active_key(&app), Some(floating), "the focused window's remaining view is active, not Docked's other view");
}

#[test]
fn closing_the_second_views_tab_in_a_focused_window_of_tabs_activates_the_view_left_in_it() {
    // The tab's × closes only the second view; the window stays, showing Floating, and keeps the keyboard, so Floating
    // becomes the active document, as with the window's close button (#21700 review).
    let (mut app, second, window) = undrawn(&["Floating"]);
    let floating = first_view(&app, "Floating");
    press_tab_close(&mut app, second, window, true);
    assert_eq!(app.ui.document_windows.floating[0].0.documents, vec![floating], "only the second view's tab went");
    assert_eq!(super::active_key(&app), Some(floating), "the focused window's remaining view is active");
    // An unfocused window's tab close does not activate the view left in it.
    let (mut app, second, window) = undrawn(&["Floating"]);
    press_tab_close(&mut app, second, window, false);
    assert_eq!(super::active_key(&app), Some(first_view(&app, "Docked")), "the document's other view takes over");
}

#[test]
fn a_close_does_not_override_a_window_activated_in_the_same_pass() {
    // Floating's window closes Docked's second view while Other's window took the keyboard in the same pass: Other's
    // view, activated by that focus gain, stays active (#21700 review).
    let (mut app, second, window) = undrawn(&["Floating", "Other"]);
    let other = first_view(&app, "Other");
    let other_window = app.ui.document_windows.floating.iter().find(|(g, _)| g.documents.contains(&other)).expect("Other's window").0.id;
    super::activate_view(&mut app, other);
    press_window_close(&mut app, second, window, Some(other_window));
    assert_eq!(super::active_key(&app), Some(other), "the later focus choice stays");
    // The closing window's own focus gain in that pass still hands over to the view left in it.
    let (mut app, second, window) = undrawn(&["Floating"]);
    press_window_close(&mut app, second, window, Some(window));
    assert_eq!(super::active_key(&app), Some(first_view(&app, "Floating")));
}

#[test]
fn closing_a_documents_last_tab_in_a_focused_window_of_tabs_activates_the_view_left_in_it() {
    // Closing Floating's own tab closes the clean document; the window keeps the keyboard and now shows Docked's second
    // view, so that view is the active one, not the docked first view (#21700 review).
    let (mut app, second, window) = undrawn(&["Floating"]);
    choose_floatings_tab(&mut app, window);
    let floating = first_view(&app, "Floating");
    press_tab_close(&mut app, floating, window, true);
    assert_eq!(app.session.documents().len(), 1, "the clean Floating document closed");
    assert_eq!(super::window_shows(&app, window), Some(second), "the window shows Docked's second view now");
    assert_eq!(super::active_key(&app), Some(second), "the focused window's view is the active one");
}

#[test]
fn a_complete_perspective_crop_quad_keeps_a_second_view_whose_window_close_button_is_pressed() {
    // The window's close button keeps the view open, as the tab's × does (close_tab's guard).
    let (mut app, second, window) = undrawn(&["Floating"]);
    app.ui.tool = crate::Tool::PerspectiveCrop;
    let quad = [[20.0, 20.0], [180.0, 20.0], [180.0, 130.0], [20.0, 130.0]];
    app.canvas_tools.perspective.tool.set(Some(quad.map(|[x, y]| craft::behavior::kurbo::Point::new(x, y))));
    assert!(crate::perspective_crop_ui::quad(&app).is_some());
    press_window_close(&mut app, second, window, None);
    assert!(super::views_of(&app, second.doc).contains(&second), "the second view stays open");
    assert_eq!(super::window_shows(&app, window), Some(second), "the window still shows the second view");
    assert_eq!(super::active_key(&app), Some(second));
    assert!(crate::perspective_crop_ui::quad(&app).is_some(), "the quad stays");
}

#[test]
fn the_window_close_button_closing_a_documents_last_view_in_a_focused_window_of_tabs_activates_the_view_left_in_it() {
    // As `closing_a_documents_last_tab_in_a_focused_window_of_tabs_activates_the_view_left_in_it`, with the window's
    // OS close button, which `extra_windows` reads while it draws the window (#21700 review).
    let mut desktop = Desktop::new(&["Docked", "Floating"], &["Docked"]);
    let (second, window) = second_view_in_floating_window(desktop.h.state_mut());
    desktop.steps(3);
    assert_eq!(super::active_key(desktop.h.state()), Some(second), "drawing the window keeps its front tab active");
    choose_floatings_tab(desktop.h.state_mut(), window);
    desktop.steps(3);
    let viewport = desktop.viewport("Floating");
    desktop.focus_viewport(Some(viewport));
    assert_eq!(super::active_key(desktop.h.state()), Some(first_view(desktop.h.state(), "Floating")));
    desktop.host.borrow_mut().closing.insert(viewport);
    desktop.steps(1);
    desktop.host.borrow_mut().closing.clear();
    desktop.steps(2);
    let state = desktop.h.state();
    assert_eq!(state.session.documents().len(), 1, "the clean Floating document closed");
    assert_eq!(super::window_shows(state, window), Some(second), "the window shows Docked's second view now");
    assert_eq!(super::active_key(state), Some(second), "the focused window's view is the active one");
}
