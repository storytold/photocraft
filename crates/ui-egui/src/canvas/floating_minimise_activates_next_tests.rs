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
        let h = Harness::builder().with_size(vec2(1400.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
            use craft::window::policy::{CaptionFamily, Captions, Decision, Desktop, DesktopKind, Frame};
            let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout: craft::window::Layout::default() });
            let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
            PhotocraftApp::setup_window(&cc.egui_ctx, crate::theme::AppTheme::pro(), Decision { frame, overridden: None, desktop }, None);
            cc.egui_ctx.set_embed_viewports(false);
            let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
            app.background_jobs = false;
            for name in names {
                app.run("file.new", json!({"name":name,"width":64,"height":48,"background":"white"})).unwrap();
            }
            app.sync_views();
            app.ui.extras.rulers = false;
            app.ui.panels.context_task_bar = false;
            for (i, name) in names.iter().enumerate() {
                if !docked.contains(name) {
                    let id = app.session.documents()[i].doc.id;
                    app.ui.document_windows.float(&ViewKey::first(id), Rect::from_min_size(pos2(80.0 + 60.0 * i as f32, 80.0), vec2(400.0, 300.0))).unwrap();
                }
            }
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

#[test]
fn closing_a_second_view_in_a_focused_window_of_tabs_activates_the_view_left_in_it() {
    // Docked's second view is a tab of Floating's window, in front. Its window's close button closes only that view;
    // the window stays, showing Floating, and keeps the keyboard, so Floating becomes the active document.
    let mut desktop = Desktop::new(&["Docked", "Floating"], &["Docked"]);
    let docked_id = desktop.h.state().session.documents()[desktop.index("Docked")].doc.id;
    let floating_id = desktop.h.state().session.documents()[desktop.index("Floating")].doc.id;
    let view = desktop.h.state().ui.views[desktop.index("Docked")].clone();
    let state = desktop.h.state_mut();
    let second = state.ui.extra_views.mint(docked_id);
    state.ui.extra_views.insert(second, view);
    let (group, _) = state.ui.document_windows.floating.first_mut().expect("Floating's window");
    group.documents.push(second);
    group.shown = Some(second);
    let window = group.id;
    crate::canvas::document_windows::activate_view(state, second);
    desktop.steps(3);
    assert_eq!(crate::canvas::document_windows::active_key(desktop.h.state()), Some(second));
    // What the window's close button reports in the pass it is pressed (the OS close itself is not simulated here).
    let ctx = desktop.h.ctx.clone();
    let closed = vec![super::ClosedView { key: second, window, focused: true, tab: false }];
    super::close_views(desktop.h.state_mut(), &ctx, closed, None);
    let state = desktop.h.state();
    let floating = ViewKey::first(floating_id);
    assert_eq!(state.ui.document_windows.floating.len(), 1, "the window stays");
    assert_eq!(state.ui.document_windows.floating[0].0.documents, vec![floating], "only the second view's tab went");
    assert_eq!(crate::canvas::document_windows::views_of(state, docked_id), vec![ViewKey::first(docked_id)], "Docked stays open");
    assert_eq!(
        crate::canvas::document_windows::active_key(state),
        Some(floating),
        "the focused window's remaining view is the active one, not Docked's other view"
    );
}

/// Docked's second view as the shown and active tab of Floating's window (Window › Arrange › New Window for Document,
/// the new view joining the floating window in front). Returns the second view and the window.
fn second_view_in_floating_window(desktop: &mut Desktop) -> (ViewKey, u64) {
    let docked_id = desktop.h.state().session.documents()[desktop.index("Docked")].doc.id;
    let view = desktop.h.state().ui.views[desktop.index("Docked")].clone();
    let floating_id = desktop.h.state().session.documents()[desktop.index("Floating")].doc.id;
    let state = desktop.h.state_mut();
    let second = state.ui.extra_views.mint(docked_id);
    state.ui.extra_views.insert(second, view);
    let (group, _) =
        state.ui.document_windows.floating.iter_mut().find(|(g, _)| g.documents.contains(&ViewKey::first(floating_id))).expect("Floating's window");
    group.documents.push(second);
    group.shown = Some(second);
    let window = group.id;
    crate::canvas::document_windows::activate_view(state, second);
    desktop.steps(3);
    assert_eq!(crate::canvas::document_windows::active_key(desktop.h.state()), Some(second));
    (second, window)
}

#[test]
fn closing_the_second_views_tab_in_a_focused_window_of_tabs_activates_the_view_left_in_it() {
    // The tab's × closes only the second view; the window stays, showing Floating, and keeps the keyboard, so Floating
    // becomes the active document, as with the window's close button (#21700 review).
    let mut desktop = Desktop::new(&["Docked", "Floating"], &["Docked"]);
    let (second, window) = second_view_in_floating_window(&mut desktop);
    let floating = ViewKey::first(desktop.h.state().session.documents()[desktop.index("Floating")].doc.id);
    let ctx = desktop.h.ctx.clone();
    let mut events = vec![craft::ui::tabs::DocumentTabsEvent::CloseRequested(crate::canvas::tabs::DocTab::View(second))];
    let mut closed = Vec::new();
    super::take_view_closes(&mut events, window, true, &mut closed);
    assert!(events.is_empty(), "the close goes through the window's closes");
    super::close_views(desktop.h.state_mut(), &ctx, closed, None);
    let state = desktop.h.state();
    assert_eq!(state.ui.document_windows.floating[0].0.documents, vec![floating], "only the second view's tab went");
    assert_eq!(crate::canvas::document_windows::active_key(state), Some(floating), "the focused window's remaining view is active");
    // An unfocused window's tab close leaves the active view alone.
    let mut desktop = Desktop::new(&["Docked", "Floating"], &["Docked"]);
    let (second, window) = second_view_in_floating_window(&mut desktop);
    let docked = ViewKey::first(desktop.h.state().session.documents()[desktop.index("Docked")].doc.id);
    let ctx = desktop.h.ctx.clone();
    let mut closed = Vec::new();
    super::take_view_closes(
        &mut vec![craft::ui::tabs::DocumentTabsEvent::CloseRequested(crate::canvas::tabs::DocTab::View(second))],
        window,
        false,
        &mut closed,
    );
    super::close_views(desktop.h.state_mut(), &ctx, closed, None);
    assert_eq!(crate::canvas::document_windows::active_key(desktop.h.state()), Some(docked), "the document's other view takes over");
}

#[test]
fn a_close_does_not_override_a_window_activated_in_the_same_pass() {
    // Floating's window closes Docked's second view while Other's window took the keyboard in the same pass: Other's
    // view, activated by that focus gain, stays active (#21700 review).
    let mut desktop = Desktop::new(&["Docked", "Floating", "Other"], &["Docked"]);
    let (second, window) = second_view_in_floating_window(&mut desktop);
    let other = ViewKey::first(desktop.h.state().session.documents()[desktop.index("Other")].doc.id);
    let other_window = desktop.h.state().ui.document_windows.floating.iter().find(|(g, _)| g.documents.contains(&other)).expect("Other's window").0.id;
    crate::canvas::document_windows::activate_view(desktop.h.state_mut(), other);
    let ctx = desktop.h.ctx.clone();
    let closed = vec![super::ClosedView { key: second, window, focused: true, tab: false }];
    super::close_views(desktop.h.state_mut(), &ctx, closed, Some(other_window));
    assert_eq!(crate::canvas::document_windows::active_key(desktop.h.state()), Some(other), "the later focus choice stays");
    // The closing window's own focus gain in that pass still hands over to the view left in it.
    let mut desktop = Desktop::new(&["Docked", "Floating"], &["Docked"]);
    let (second, window) = second_view_in_floating_window(&mut desktop);
    let floating = ViewKey::first(desktop.h.state().session.documents()[desktop.index("Floating")].doc.id);
    let ctx = desktop.h.ctx.clone();
    let closed = vec![super::ClosedView { key: second, window, focused: true, tab: false }];
    super::close_views(desktop.h.state_mut(), &ctx, closed, Some(window));
    assert_eq!(crate::canvas::document_windows::active_key(desktop.h.state()), Some(floating));
}

#[test]
fn closing_a_documents_last_tab_in_a_focused_window_of_tabs_activates_the_view_left_in_it() {
    // Docked's first view stays docked and its second view is a tab of Floating's window. Docked's first view was
    // activated last of its two, then Floating's tab was chosen in the window. Closing that tab closes the clean
    // Floating document; the window keeps the keyboard and now shows Docked's second view, so that view is the active
    // one, not the docked first view (#21700 review).
    let mut desktop = Desktop::new(&["Docked", "Floating"], &["Docked"]);
    let (second, window) = second_view_in_floating_window(&mut desktop);
    let docked = ViewKey::first(desktop.h.state().session.documents()[desktop.index("Docked")].doc.id);
    let floating = ViewKey::first(desktop.h.state().session.documents()[desktop.index("Floating")].doc.id);
    let state = desktop.h.state_mut();
    crate::canvas::document_windows::activate_view(state, docked);
    let (group, _) = state.ui.document_windows.floating.iter_mut().find(|(g, _)| g.id == window).expect("Floating's window");
    group.shown = Some(floating);
    crate::canvas::document_windows::activate_view(state, floating);
    desktop.steps(3);
    assert_eq!(crate::canvas::document_windows::active_key(desktop.h.state()), Some(floating));
    let ctx = desktop.h.ctx.clone();
    let mut closed = Vec::new();
    super::take_view_closes(
        &mut vec![craft::ui::tabs::DocumentTabsEvent::CloseRequested(crate::canvas::tabs::DocTab::View(floating))],
        window,
        true,
        &mut closed,
    );
    super::close_views(desktop.h.state_mut(), &ctx, closed, None);
    let state = desktop.h.state();
    assert_eq!(state.session.documents().len(), 1, "the clean Floating document closed");
    assert_eq!(super::window_shows(state, window), Some(second), "the window shows Docked's second view now");
    assert_eq!(crate::canvas::document_windows::active_key(state), Some(second), "the focused window's view is the active one");
}

#[test]
fn a_complete_perspective_crop_quad_keeps_a_second_view_whose_window_close_button_is_pressed() {
    // Docked's second view is the active tab of Floating's window, with a complete Perspective Crop quad on Docked.
    // The window's close button keeps the view open, as the tab's × does (close_tab's guard).
    let mut desktop = Desktop::new(&["Docked", "Floating"], &["Docked"]);
    let (second, window) = second_view_in_floating_window(&mut desktop);
    let docked_id = second.doc;
    let state = desktop.h.state_mut();
    state.ui.tool = crate::Tool::PerspectiveCrop;
    let quad = [[20.0, 20.0], [180.0, 20.0], [180.0, 130.0], [20.0, 130.0]];
    state.canvas_tools.perspective.tool.set(Some(quad.map(|[x, y]| craft::behavior::kurbo::Point::new(x, y))));
    assert!(crate::perspective_crop_ui::quad(state).is_some());
    let ctx = desktop.h.ctx.clone();
    let closed = vec![super::ClosedView { key: second, window, focused: true, tab: false }];
    super::close_views(desktop.h.state_mut(), &ctx, closed, None);
    let state = desktop.h.state();
    assert!(crate::canvas::document_windows::views_of(state, docked_id).contains(&second), "the second view stays open");
    assert!(super::window_shows(state, window) == Some(second), "the window still shows the second view");
    assert_eq!(crate::canvas::document_windows::active_key(state), Some(second));
    assert!(crate::perspective_crop_ui::quad(state).is_some(), "the quad stays");
}

#[test]
fn the_window_close_button_closing_a_documents_last_view_in_a_focused_window_of_tabs_activates_the_view_left_in_it() {
    // As `closing_a_documents_last_tab_in_a_focused_window_of_tabs_activates_the_view_left_in_it`, with the window's
    // OS close button instead of the tab's ×: it closes the clean Floating document, and the window, which keeps the
    // keyboard, shows Docked's second view, so that view is the active one, not the docked first view (#21700 review).
    let mut desktop = Desktop::new(&["Docked", "Floating"], &["Docked"]);
    let (second, window) = second_view_in_floating_window(&mut desktop);
    let docked = ViewKey::first(desktop.h.state().session.documents()[desktop.index("Docked")].doc.id);
    let floating = ViewKey::first(desktop.h.state().session.documents()[desktop.index("Floating")].doc.id);
    let state = desktop.h.state_mut();
    crate::canvas::document_windows::activate_view(state, docked);
    let (group, _) = state.ui.document_windows.floating.iter_mut().find(|(g, _)| g.id == window).expect("Floating's window");
    group.shown = Some(floating);
    crate::canvas::document_windows::activate_view(state, floating);
    desktop.steps(3);
    let viewport = desktop.viewport("Floating");
    desktop.focus_viewport(Some(viewport));
    assert_eq!(crate::canvas::document_windows::active_key(desktop.h.state()), Some(floating));
    desktop.host.borrow_mut().closing.insert(viewport);
    desktop.steps(1);
    desktop.host.borrow_mut().closing.clear();
    desktop.steps(2);
    let state = desktop.h.state();
    assert_eq!(state.session.documents().len(), 1, "the clean Floating document closed");
    assert_eq!(super::window_shows(state, window), Some(second), "the window shows Docked's second view now");
    assert_eq!(crate::canvas::document_windows::active_key(state), Some(second), "the focused window's view is the active one");
}
