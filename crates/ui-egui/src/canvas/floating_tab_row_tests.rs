//! #20773 and #20771: a floating window's tab row opens the tab menu on a right click, and a tab torn off it opens
//! its window under the pointer, as the main strip does.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use egui::accesskit::{Action, ActionRequest, Node, NodeId, Role, TreeId};
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, ViewportId, pos2, vec2};
use egui_kittest::Harness;
use photocraft_doc::DocId;
use serde_json::json;

use crate::PhotocraftApp;

type App = Box<PhotocraftApp>;

/// Where the main window stands on the desktop: away from the desktop's origin, so its offset shows.
fn main_rect() -> Rect {
    Rect::from_min_size(pos2(300.0, 200.0), vec2(900.0, 700.0))
}

/// Where the floating window stands on the desktop: up and left of the main window.
fn window_rect() -> Rect {
    Rect::from_min_size(pos2(40.0, 30.0), vec2(500.0, 400.0))
}

/// A stand-in for the window system: each floating window's pass runs on the harness's context with its own input
/// and window facts, as eframe does, and keeps the window's access tree.
#[derive(Default)]
struct Host {
    events: HashMap<ViewportId, Vec<Event>>,
    nodes: HashMap<ViewportId, HashMap<NodeId, Node>>,
    time: f64,
}

impl Host {
    fn infos(id: ViewportId) -> egui::ViewportIdMap<egui::ViewportInfo> {
        let info = |rect: Rect, focused: bool| egui::ViewportInfo {
            inner_rect: Some(rect),
            outer_rect: Some(rect),
            focused: Some(focused),
            native_pixels_per_point: Some(1.0),
            ..Default::default()
        };
        [(ViewportId::ROOT, info(main_rect(), false)), (id, info(window_rect(), true))].into_iter().collect()
    }

    fn render(host: &RefCell<Self>, ctx: &egui::Context, mut viewport: egui::ImmediateViewport<'_>) {
        let id = viewport.ids.this;
        let (events, time) = {
            let mut host = host.borrow_mut();
            host.time += 1.0 / 60.0;
            (host.events.remove(&id).unwrap_or_default(), host.time)
        };
        let input = egui::RawInput {
            viewport_id: id,
            viewports: Self::infos(id),
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, window_rect().size())),
            events,
            focused: true,
            time: Some(time),
            ..Default::default()
        };
        let mut full = ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui));
        full.textures_delta.clear();
        if let Some(update) = full.platform_output.accesskit_update.take() {
            host.borrow_mut().nodes.entry(id).or_default().extend(update.nodes);
        }
    }
}

/// An app whose documents A and B float together in one OS window as tabs, B in front, and the window's id.
fn floating_tabs() -> (Harness<'static, App>, Rc<RefCell<Host>>, ViewportId) {
    let host = Rc::new(RefCell::new(Host::default()));
    let shared = host.clone();
    egui::Context::set_immediate_viewport_renderer(move |ctx, viewport| Host::render(&shared, ctx, viewport));
    let mut h: Harness<'static, App> = Harness::builder().with_size(main_rect().size()).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        cc.egui_ctx.set_embed_viewports(false);
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        for name in ["A", "B"] {
            app.run("file.new", json!({"width": 200, "height": 150, "name": name})).unwrap();
        }
        app.sync_views();
        let ids: Vec<DocId> = app.session.documents().iter().map(|st| st.doc.id).collect();
        assert!(app.ui.document_windows.float(&ids[0], window_rect()).is_some(), "A floats");
        crate::canvas::document_windows::join_active_window(&mut app, ids[0], &[ids[1]]);
        app
    });
    h.run_steps(2);
    steps(&mut h, &host, 4);
    let id = *host.borrow().nodes.keys().next().expect("the floating window opened");
    assert_eq!(h.state().ui.document_windows.floating.len(), 1, "one window holds both tabs");
    (h, host, id)
}

fn steps(h: &mut Harness<'static, App>, host: &Rc<RefCell<Host>>, n: usize) {
    for _ in 0..n {
        let id = *host.borrow().nodes.keys().next().unwrap_or(&ViewportId::ROOT);
        let input = h.input_mut();
        input.viewports = Host::infos(id);
        input.focused = false;
        h.step();
    }
}

/// The centre of the floating window's tab for document `name`, in the window's points.
fn tab_centre(host: &Rc<RefCell<Host>>, id: ViewportId, name: &str) -> Pos2 {
    let host = host.borrow();
    let nodes = host.nodes.get(&id).expect("the window's access tree");
    let tab = nodes.values().find(|n| n.role() == Role::Tab && n.label().is_some_and(|l| l.starts_with(name))).expect("the window has the tab");
    let b = tab.bounds().expect("the tab has bounds");
    pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)
}

fn press(pos: Pos2, button: PointerButton, pressed: bool) -> Event {
    Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE }
}

fn doc(h: &Harness<'static, App>, name: &str) -> Option<DocId> {
    h.state().session.documents().iter().find(|st| st.doc.name.starts_with(name)).map(|st| st.doc.id)
}

/// A right click on a tab in the floating window's row opens the tab menu for that tab's document: its Close closes
/// that document, not the one the window shows.
#[test]
fn a_right_click_on_a_floating_windows_tab_opens_its_tab_menu() {
    let (mut h, host, id) = floating_tabs();
    let at = tab_centre(&host, id, "A");
    host.borrow_mut().events.insert(id, vec![Event::PointerMoved(at), press(at, PointerButton::Secondary, true)]);
    steps(&mut h, &host, 1);
    host.borrow_mut().events.insert(id, vec![press(at, PointerButton::Secondary, false)]);
    steps(&mut h, &host, 3);
    let close = {
        let host = host.borrow();
        let nodes = host.nodes.get(&id).expect("the window's access tree");
        let labels: Vec<String> = nodes.values().filter_map(|n| n.label().map(str::to_owned)).collect();
        assert!(labels.iter().any(|l| l == "Move to New Window"), "the tab menu opened in the window: {labels:?}");
        nodes.iter().find(|(_, n)| n.label() == Some("Close") && n.role() != Role::Button).map(|(node, _)| *node).expect("the menu has Close")
    };
    host.borrow_mut()
        .events
        .insert(id, vec![Event::AccessKitActionRequest(ActionRequest { action: Action::Click, target_tree: TreeId::ROOT, target_node: close, data: None })]);
    steps(&mut h, &host, 3);
    assert!(doc(&h, "A").is_none(), "the menu's Close closed the right-clicked tab's document");
    assert!(doc(&h, "B").is_some(), "and left the shown one open");
}

/// A tab torn off the floating window's row is released at a point of that window: moved into the main window's
/// points as the row's tear-off is, `window.arrange.floatInWindow` opens its window under that point on the desktop,
/// at the floating window's origin plus the release point, not the main window's.
#[test]
fn a_tab_torn_off_a_floating_window_opens_under_the_pointer() {
    let (mut h, _host, id) = floating_tabs();
    let a = doc(&h, "A").expect("A is open");
    let release = pos2(250.0, 300.0);
    let ctx = h.ctx.clone();
    let at = release + super::window_offset(&ctx, id);
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.floatInWindow", json!({"document": a.0, "position": [at.x, at.y]})).expect("A tears off");
    let windows = &h.state().ui.document_windows.floating;
    let (_, placed) = windows.iter().find(|(group, _)| group.documents == [a]).expect("A tore off into a window of its own");
    let under_pointer = window_rect().min + release.to_vec2();
    let from_main = main_rect().min + release.to_vec2();
    assert!(placed.min.distance(under_pointer) < 1.0, "the window opens under the pointer: {:?}, want {under_pointer:?}", placed.min);
    assert!(placed.min.distance(from_main) > 1.0, "not offset by the main window's origin");
}

/// A floating row's menu pick runs after the pass's other closes: a document closed before it shifts the places of the
/// ones after it, and the queued Close still closes the document its menu was opened for, not the one now in its place.
#[test]
fn a_queued_tab_menu_close_closes_its_own_document_after_an_earlier_close() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for name in ["A", "B", "C", "D"] {
        app.run("file.new", json!({"width": 8, "height": 8, "name": name})).unwrap();
    }
    let ctx = app.ctx().clone();
    let id = |app: &PhotocraftApp, name: &str| app.session.documents().iter().find(|st| st.doc.name == name).map(|st| st.doc.id);
    let c = id(&app, "C").expect("C is open");
    let close = crate::canvas::tabs::tab_context_items(c, 0, 1, false).iter().position(|(label, ..)| *label == "Close").expect("the menu has Close");
    // The pass's earlier close: A goes, and C moves up a place.
    let a = app.session.documents().iter().position(|st| st.doc.name == "A").expect("A is open");
    crate::menus::invoke(&mut app, &ctx, "file.close", json!({"document": a})).expect("A closes");
    super::super::tabs::run_tab_menu_row(&mut app, &ctx, c, close);
    assert!(id(&app, "C").is_none(), "the queued Close closed C");
    assert!(id(&app, "D").is_some(), "and not D, which now stands where C stood");
    assert!(id(&app, "B").is_some(), "nor B");
}

/// Consolidate All to Here on a floating window's tab gathers every document into that window: with A docked and B
/// and C floating together, it does not close the window and dock all three, as Consolidate All to Tabs does.
#[test]
fn consolidate_all_to_here_on_a_floating_tab_gathers_into_its_window() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for name in ["A", "B", "C"] {
        app.run("file.new", json!({"width": 8, "height": 8, "name": name})).unwrap();
    }
    let ctx = app.ctx().clone();
    let id = |app: &PhotocraftApp, name: &str| app.session.documents().iter().find(|st| st.doc.name == name).map(|st| st.doc.id).expect("open");
    let (a, b, c) = (id(&app, "A"), id(&app, "B"), id(&app, "C"));
    crate::menus::invoke(&mut app, &ctx, "window.arrange.floatInWindow", json!({"document": b.0})).expect("B floats");
    // C joins B's window as a tab, as a tab dragged onto its row does.
    let windows = &mut app.ui.document_windows;
    for group in &mut windows.docked {
        group.documents.retain(|d| *d != c);
    }
    let (group, _) = windows.floating.iter_mut().find(|(group, _)| group.documents.contains(&b)).expect("B's window");
    group.documents.push(c);
    let window = group.id;
    let row = crate::canvas::tabs::tab_context_items(b, 1, 3, false)
        .iter()
        .position(|(label, ..)| *label == "Consolidate All to Here")
        .expect("the menu has Consolidate All to Here");
    super::super::tabs::run_tab_menu_row(&mut app, &ctx, b, row);
    let windows = &app.ui.document_windows;
    assert!(windows.docked.iter().all(|group| !group.documents.contains(&a)), "A left the main window's tabs");
    let (group, _) = windows.floating.iter().find(|(group, _)| group.id == window).expect("B's window stays open");
    assert!([a, b, c].iter().all(|d| group.documents.contains(d)), "every document is a tab of B's window");
}
