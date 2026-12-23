//! #19797: with Open Documents as Tabs on, a new document opens as a tab next to the active document, wherever its
//! window is: in the active floating window when that document floats, in the docked tabs when it is docked.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{DocId, Document};
use photocraft_geom::Size;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::ViewKey;

/// An app with Open Documents as Tabs on (the default) and a document per name in `names`, the last one active, that
/// opens any file as a small RGB document.
fn app_with(names: &[&str]) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.services.import = Some(Box::new(|name: &str, _: &[u8], _: &photocraft_io::ImportOptions| {
        Ok((Document::new(name, Size::new(40, 30), ColorMode::Rgb, SampleType::U8), Vec::new()))
    }));
    assert!(app.session.prefs().workspace.open_documents_as_tabs, "the preference is on");
    for name in names {
        app.run("file.new", json!({"width": 400, "height": 300, "name": name})).unwrap();
    }
    app.sync_views();
    app
}

fn invoke(app: &mut PhotocraftApp, id: &str, params: serde_json::Value) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, params).unwrap();
}

fn active(app: &PhotocraftApp) -> DocId {
    app.session.active().expect("a document is active").doc.id
}

/// The floating window holding `doc`, when one does.
fn window_of(app: &PhotocraftApp, doc: DocId) -> Option<u64> {
    app.ui.document_windows.floating.iter().find(|(group, _)| group.documents.contains(&ViewKey::first(doc))).map(|(group, _)| group.id)
}

fn docked(app: &PhotocraftApp) -> Vec<DocId> {
    app.ui.document_windows.docked.iter().flat_map(|group| group.documents.iter().map(|key| key.doc)).collect()
}

/// A way to open a document.
type Open = fn(&mut PhotocraftApp);

/// File > New, File > Open and Image > Duplicate, each with every document floating: the new document becomes the
/// active tab of the window the active document floats in, and the docked area stays empty.
#[test]
fn new_documents_join_the_active_floating_window_as_tabs() {
    let mut app = app_with(&["N1", "N2", "N3"]);
    invoke(&mut app, "window.arrange.floatAllInWindows", json!({}));
    let window = window_of(&app, active(&app)).expect("the active document floats");
    let windows = app.ui.document_windows.floating.len();
    let opens: [(&str, Open); 3] = [
        ("File > New", |app| {
            app.run("file.new", json!({"width": 200, "height": 100, "name": "M1"})).unwrap();
        }),
        ("File > Open", |app| {
            app.open_bytes("opened.png", b"x").unwrap();
        }),
        ("Image > Duplicate", |app| {
            app.run("image.duplicate", json!({})).unwrap();
        }),
    ];
    for (how, open) in opens {
        let before = active(&app);
        open(&mut app);
        app.sync_views();
        let new = active(&app);
        assert_ne!(new, before, "{how} makes the new document active");
        assert_eq!(window_of(&app, new), Some(window), "{how}: the new document is a tab of the active window");
        let group = &app.ui.document_windows.floating.iter().find(|(group, _)| group.id == window).expect("the window stays").0;
        assert_eq!(group.shown, Some(ViewKey::first(new)), "{how}: the window shows the new tab");
        assert!(docked(&app).is_empty(), "{how}: nothing lands in the docked area behind the windows");
        assert_eq!(app.ui.document_windows.floating.len(), windows, "{how}: no window opens or closes");
    }
}

/// With the active document docked beside a floating one, a new document joins the docked tabs as before.
#[test]
fn a_new_document_joins_the_docked_tabs_when_the_active_document_is_docked() {
    let mut app = app_with(&["Floating", "Docked"]);
    let floating = app.session.documents()[0].doc.id;
    invoke(&mut app, "window.arrange.floatInWindow", json!({"document": floating.0}));
    app.session.set_active(1);
    app.sync_views();
    assert!(docked(&app).contains(&active(&app)), "the active document is docked");
    app.run("file.new", json!({"width": 200, "height": 100, "name": "New"})).unwrap();
    app.sync_views();
    let new = active(&app);
    assert!(docked(&app).contains(&new), "the new document is a docked tab");
    assert_eq!(window_of(&app, new), None, "and floats in no window");
}

/// The window a new document joined shows a tab row with both documents; picking the other tab activates its
/// document, and the window shows it.
#[test]
fn the_joined_window_shows_a_tab_row_whose_tabs_switch_documents() {
    let mut h = Harness::builder().with_size(vec2(1200.0, 800.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300, "name": "Before"})).unwrap();
        app.sync_views();
        invoke(&mut app, "window.arrange.floatAllInWindows", json!({}));
        app.run("file.new", json!({"width": 400, "height": 300, "name": "Joined"})).unwrap();
        app
    });
    h.run_steps(6);
    let tab = |h: &Harness<'_, Box<PhotocraftApp>>, name: &str| {
        h.query_all_by_role(Role::Tab).filter(|n| n.accesskit_node().label().is_some_and(|label| label.contains(name))).count()
    };
    assert_eq!(h.state().ui.document_windows.floating.len(), 1, "one floating window holds both documents");
    assert_eq!((tab(&h, "Before"), tab(&h, "Joined")), (1, 1), "its tab row has a tab for each document");
    h.query_all_by_role(Role::Tab).find(|n| n.accesskit_node().label().is_some_and(|label| label.contains("Before"))).expect("the first tab").click();
    h.run_steps(4);
    let state = h.state();
    let before = state.session.documents().iter().find(|st| st.doc.name.starts_with("Before")).expect("Before is open").doc.id;
    assert_eq!(active(state), before, "picking a tab activates its document");
    assert_eq!(state.ui.document_windows.floating[0].0.shown, Some(ViewKey::first(before)), "and the window shows it");
}

/// The floating window's height and its canvas's height, as the last pass drew them.
fn window_and_canvas(h: &Harness<'_, Box<PhotocraftApp>>) -> (f32, f32) {
    let app = h.state();
    let (group, rect) = &app.ui.document_windows.floating[0];
    let shown = group.shown.or_else(|| group.documents.first().copied()).expect("the window shows a document");
    let idx = crate::canvas::tabs::document_index(app, shown.doc).expect("its document is open");
    let canvas = super::CanvasHost { idx, window: Some(group.id), view: shown.view }.canvas_id();
    let space = craft::ui::canvas::ToolHost::shown_space(&h.ctx, canvas).expect("the window drew its canvas");
    (rect.height(), space.view.rect.height())
}

/// #20664: a floating window that gets a second document grows by its tab row, so its canvas keeps its size, and it
/// shrinks by the row again when it is back to one document.
#[test]
fn a_floating_window_grows_by_its_tab_row_and_shrinks_back_without_it() {
    let mut h = Harness::builder().with_size(vec2(1200.0, 800.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300, "name": "Before"})).unwrap();
        app.sync_views();
        invoke(&mut app, "window.arrange.floatAllInWindows", json!({}));
        app
    });
    h.run_steps(6);
    let (window, canvas) = window_and_canvas(&h);

    h.state_mut().run("file.new", json!({"width": 400, "height": 300, "name": "Joined"})).unwrap();
    h.run_steps(6);
    assert_eq!(h.state().ui.document_windows.floating[0].0.documents.len(), 2, "the new document joined the window");
    let (taller, kept) = window_and_canvas(&h);
    assert!(taller > window + 1.0, "the window grows for its tab row: {window} -> {taller}");
    assert!((kept - canvas).abs() < 0.5, "and its canvas keeps its height: {canvas} -> {kept}");

    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "file.close", json!({})).unwrap();
    h.run_steps(6);
    assert_eq!(h.state().ui.document_windows.floating[0].0.documents.len(), 1, "the window is back to one document");
    let (back, canvas_back) = window_and_canvas(&h);
    assert!((back - window).abs() < 0.5, "the window shrinks by the row again: {taller} -> {back}, first {window}");
    assert!((canvas_back - canvas).abs() < 0.5, "and its canvas still keeps its height: {canvas} -> {canvas_back}");
}

/// #20664: a floating window moved by the OS before the OS applies the height its tab row added keeps that height, and
/// closing the second document takes the window back to the height it had.
#[test]
fn a_floating_window_moved_before_its_tab_row_growth_applies_keeps_the_growth() {
    use std::cell::RefCell;
    use std::rc::Rc;

    use egui::ViewportId;

    use desktop::{Host, window_rect};

    type App = Box<PhotocraftApp>;
    let host = Rc::new(RefCell::new(Host::default()));
    let shared = host.clone();
    egui::Context::set_immediate_viewport_renderer(move |ctx, viewport| Host::render(&shared, ctx, viewport));
    let mut h: Harness<'static, App> = Harness::builder().with_size(vec2(900.0, 700.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        cc.egui_ctx.set_embed_viewports(false);
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("file.new", json!({"width": 200, "height": 150, "name": "Before"})).unwrap();
        app.sync_views();
        let doc = active(&app);
        assert!(app.ui.document_windows.float(&ViewKey::first(doc), window_rect()).is_some(), "the document floats");
        app
    });
    // The host's facts never take a size the app asks for: they keep the height the window opened at, as the OS
    // does for the passes before it applies a new one.
    let steps = |h: &mut Harness<'static, App>, n: usize| {
        for _ in 0..n {
            let id = *host.borrow().nodes.keys().next().unwrap_or(&ViewportId::ROOT);
            let infos = host.borrow().infos(id);
            let input = h.input_mut();
            input.viewports = infos;
            input.focused = false;
            h.step();
        }
    };
    let rect = |h: &Harness<'static, App>| h.state().ui.document_windows.floating[0].1;
    h.run_steps(2);
    steps(&mut h, 4);
    let opened = rect(&h);

    h.state_mut().run("file.new", json!({"width": 200, "height": 150, "name": "Joined"})).unwrap();
    steps(&mut h, 6);
    assert_eq!(h.state().ui.document_windows.floating[0].0.documents.len(), 2, "the new document joined the window");
    let grown = rect(&h);
    assert!(grown.height() > opened.height() + 1.0, "the window grows for its tab row: {opened:?} -> {grown:?}");

    let moved = window_rect().translate(vec2(60.0, 40.0));
    host.borrow_mut().moved = Some(moved);
    steps(&mut h, 4);
    let after = rect(&h);
    assert!((after.min - moved.min).length() < 0.5, "the window goes where the OS moved it: {moved:?} -> {after:?}");
    assert!((after.height() - grown.height()).abs() < 0.5, "and keeps the height its tab row added: {grown:?} -> {after:?}");

    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "file.close", json!({})).unwrap();
    steps(&mut h, 6);
    assert_eq!(h.state().ui.document_windows.floating[0].0.documents.len(), 1, "the window is back to one document");
    let back = rect(&h);
    assert!((back.height() - opened.height()).abs() < 0.5, "the window shrinks back to its first height: {opened:?} -> {back:?}");
}

/// #20664: a floating window the OS resizes only in width before the OS applies the height its tab row added takes the
/// width and keeps that height.
#[test]
fn a_floating_window_resized_in_width_before_its_tab_row_growth_applies_keeps_the_growth() {
    use std::cell::RefCell;
    use std::rc::Rc;

    use egui::ViewportId;

    use desktop::{Host, window_rect};

    type App = Box<PhotocraftApp>;
    let host = Rc::new(RefCell::new(Host::default()));
    let shared = host.clone();
    egui::Context::set_immediate_viewport_renderer(move |ctx, viewport| Host::render(&shared, ctx, viewport));
    let mut h: Harness<'static, App> = Harness::builder().with_size(vec2(900.0, 700.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        cc.egui_ctx.set_embed_viewports(false);
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("file.new", json!({"width": 200, "height": 150, "name": "Before"})).unwrap();
        app.sync_views();
        let doc = active(&app);
        assert!(app.ui.document_windows.float(&ViewKey::first(doc), window_rect()).is_some(), "the document floats");
        app
    });
    // The host's facts never take a size the app asks for, as the OS does for the passes before it applies a new one.
    let steps = |h: &mut Harness<'static, App>, n: usize| {
        for _ in 0..n {
            let id = *host.borrow().nodes.keys().next().unwrap_or(&ViewportId::ROOT);
            let infos = host.borrow().infos(id);
            let input = h.input_mut();
            input.viewports = infos;
            input.focused = false;
            h.step();
        }
    };
    let rect = |h: &Harness<'static, App>| h.state().ui.document_windows.floating[0].1;
    h.run_steps(2);
    steps(&mut h, 4);
    let opened = rect(&h);

    h.state_mut().run("file.new", json!({"width": 200, "height": 150, "name": "Joined"})).unwrap();
    steps(&mut h, 6);
    assert_eq!(h.state().ui.document_windows.floating[0].0.documents.len(), 2, "the new document joined the window");
    let grown = rect(&h);
    assert!(grown.height() > opened.height() + 1.0, "the window grows for its tab row: {opened:?} -> {grown:?}");

    let wider = egui::Rect::from_min_size(window_rect().min, vec2(window_rect().width() + 80.0, window_rect().height()));
    host.borrow_mut().moved = Some(wider);
    steps(&mut h, 4);
    let after = rect(&h);
    assert!((after.width() - wider.width()).abs() < 0.5, "the window takes the width the OS gave it: {wider:?} -> {after:?}");
    assert!((after.height() - grown.height()).abs() < 0.5, "and keeps the height its tab row added: {grown:?} -> {after:?}");
}

/// #20664: a floating window of two tabs at its smallest height keeps its canvas when a tab closes and a document joins
/// again. The OS holds the window at its smallest height when the close takes the tab row off it, so the height the
/// app keeps must not go below it either, or the next join adds the row to a height the window never had and the row
/// comes out of the canvas.
#[test]
fn a_floating_window_at_its_smallest_height_keeps_its_canvas_when_a_tab_closes_and_one_joins_again() {
    use std::cell::RefCell;
    use std::rc::Rc;

    use egui::ViewportId;

    use desktop::{Host, window_rect};

    type App = Box<PhotocraftApp>;
    let host = Rc::new(RefCell::new(Host::default()));
    host.borrow_mut().min = Some(super::MIN_SIZE);
    let shared = host.clone();
    egui::Context::set_immediate_viewport_renderer(move |ctx, viewport| Host::render(&shared, ctx, viewport));
    let mut h: Harness<'static, App> = Harness::builder().with_size(vec2(900.0, 700.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        cc.egui_ctx.set_embed_viewports(false);
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("file.new", json!({"width": 200, "height": 150, "name": "Before"})).unwrap();
        app.sync_views();
        let doc = active(&app);
        assert!(app.ui.document_windows.float(&ViewKey::first(doc), window_rect()).is_some(), "the document floats");
        app
    });
    let steps = |h: &mut Harness<'static, App>, n: usize| {
        for _ in 0..n {
            let id = *host.borrow().nodes.keys().next().unwrap_or(&ViewportId::ROOT);
            let infos = host.borrow().infos(id);
            let input = h.input_mut();
            input.viewports = infos;
            input.focused = false;
            h.step();
            host.borrow_mut().apply(h.output());
        }
    };
    h.run_steps(2);
    steps(&mut h, 4);
    h.state_mut().run("file.new", json!({"width": 200, "height": 150, "name": "Joined"})).unwrap();
    steps(&mut h, 6);
    assert_eq!(h.state().ui.document_windows.floating[0].0.documents.len(), 2, "the new document joined the window");

    // The user drags the window of two tabs down to its smallest size.
    host.borrow_mut().size = Some(super::MIN_SIZE);
    steps(&mut h, 4);

    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "file.close", json!({})).unwrap();
    steps(&mut h, 6);
    assert_eq!(h.state().ui.document_windows.floating[0].0.documents.len(), 1, "the window is back to one document");
    let (_, alone) = window_and_canvas(&h);

    h.state_mut().run("file.new", json!({"width": 200, "height": 150, "name": "Again"})).unwrap();
    steps(&mut h, 6);
    assert_eq!(h.state().ui.document_windows.floating[0].0.documents.len(), 2, "a document joined the window again");
    let (_, rejoined) = window_and_canvas(&h);
    assert!(rejoined >= alone - 0.5, "the window grows by its tab row again, so its canvas keeps its height: {alone} -> {rejoined}");
}

/// A stand-in for the window system: the floating window's pass runs on the harness's context with its own input and
/// window facts, as eframe does, and keeps the window's access tree.
mod desktop {
    use std::cell::RefCell;
    use std::collections::HashMap;

    use egui::accesskit::{Node, NodeId};
    use egui::{Event, FullOutput, Pos2, Rect, Vec2, ViewportCommand, ViewportId, pos2, vec2};

    /// Where the floating window opens on the desktop.
    pub(super) fn window_rect() -> Rect {
        Rect::from_min_size(pos2(100.0, 80.0), vec2(500.0, 400.0))
    }

    #[derive(Default)]
    pub(super) struct Host {
        pub(super) events: HashMap<ViewportId, Vec<Event>>,
        pub(super) nodes: HashMap<ViewportId, HashMap<NodeId, Node>>,
        time: f64,
        /// Where the OS has the floating window, once it moved from where it opened.
        pub(super) moved: Option<Rect>,
        /// With a smallest size, the OS applies the sizes the app asks for the floating window, never going below it.
        /// Without one, the window keeps the size it opened at.
        pub(super) min: Option<Vec2>,
        /// The size the OS gives the floating window, once it applied one.
        pub(super) size: Option<Vec2>,
    }

    impl Host {
        /// The window facts of the main window and the floating window `id`, the floating one with the keyboard.
        pub(super) fn infos(&self, id: ViewportId) -> egui::ViewportIdMap<egui::ViewportInfo> {
            let info = |rect: Rect, focused: bool| egui::ViewportInfo {
                inner_rect: Some(rect),
                outer_rect: Some(rect),
                focused: Some(focused),
                native_pixels_per_point: Some(1.0),
                ..Default::default()
            };
            let main = info(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0)), false);
            let window = self.moved.unwrap_or_else(window_rect);
            let window = self.size.map_or(window, |size| Rect::from_min_size(window.min, size));
            [(ViewportId::ROOT, main), (id, info(window, true))].into_iter().collect()
        }

        /// Applies the sizes `output` asks for the floating windows, as the OS does when the host has a smallest size.
        pub(super) fn apply(&mut self, output: &FullOutput) {
            let Some(min) = self.min else { return };
            for (id, viewport) in &output.viewport_output {
                for command in &viewport.commands {
                    if let (true, ViewportCommand::InnerSize(size)) = (*id != ViewportId::ROOT, command) {
                        self.size = Some(size.max(min));
                    }
                }
            }
        }

        pub(super) fn render(host: &RefCell<Self>, ctx: &egui::Context, mut viewport: egui::ImmediateViewport<'_>) {
            let id = viewport.ids.this;
            let size = host.borrow().size.or(viewport.builder.inner_size).unwrap_or(window_rect().size());
            let (events, time) = {
                let mut host = host.borrow_mut();
                host.time += 1.0 / 60.0;
                (host.events.remove(&id).unwrap_or_default(), host.time)
            };
            let viewports = host.borrow().infos(id);
            let input = egui::RawInput {
                viewport_id: id,
                viewports,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                events,
                focused: true,
                time: Some(time),
                ..Default::default()
            };
            let mut full = ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui));
            full.textures_delta.clear();
            host.borrow_mut().apply(&full);
            if let Some(update) = full.platform_output.accesskit_update.take() {
                host.borrow_mut().nodes.entry(id).or_default().extend(update.nodes);
            }
        }
    }
}

/// A floating window of tabs docked by an OS move in the same pass as one of its tabs closes: the document the window
/// showed comes to the front, though the close moved it up the document list.
#[test]
fn docking_a_window_of_tabs_while_one_of_its_tabs_closes_fronts_the_shown_document() {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use egui::accesskit::{Action, ActionRequest, TreeId};
    use egui::{Event, Rect, ViewportId};

    use desktop::{Host, window_rect};

    type App = Box<PhotocraftApp>;
    let host = Rc::new(RefCell::new(Host::default()));
    let shared = host.clone();
    egui::Context::set_immediate_viewport_renderer(move |ctx, viewport| Host::render(&shared, ctx, viewport));
    let mut h: Harness<'static, App> = Harness::builder().with_size(vec2(900.0, 700.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        // The app's own frame, whose title bar the window is moved and docked by.
        use craft::window::policy::{CaptionFamily, Captions, Decision, Desktop, DesktopKind, Frame};
        let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout: craft::window::Layout::default() });
        let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
        PhotocraftApp::setup_window(&cc.egui_ctx, crate::theme::AppTheme::pro(), Decision { frame, overridden: None, desktop }, None);
        cc.egui_ctx.set_embed_viewports(false);
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        // Closing, Shown and Docked, in that order: Shown and Closing float together as tabs, Shown in front.
        for name in ["Closing", "Shown", "Docked"] {
            app.run("file.new", json!({"width": 200, "height": 150, "name": name})).unwrap();
        }
        app.sync_views();
        let ids: Vec<DocId> = app.session.documents().iter().map(|st| st.doc.id).collect();
        assert!(app.ui.document_windows.float(&ViewKey::first(ids[0]), window_rect()).is_some(), "Closing floats");
        crate::canvas::document_windows::join_active_window(&mut app, ids[0], &[ids[1]]);
        app.session.set_active(1);
        app
    });
    let steps = |h: &mut Harness<'static, App>, n: usize| {
        for _ in 0..n {
            let id = *host.borrow().nodes.keys().next().unwrap_or(&ViewportId::ROOT);
            let infos = host.borrow().infos(id);
            let input = h.input_mut();
            input.viewports = infos;
            input.focused = false;
            h.step();
        }
    };
    h.run_steps(2);
    steps(&mut h, 4);
    let id = *host.borrow().nodes.keys().next().expect("the floating window opened");
    let doc = |h: &Harness<'static, App>, name: &str| h.state().session.documents().iter().find(|st| st.doc.name.starts_with(name)).map(|st| st.doc.id);
    let shown = doc(&h, "Shown").expect("Shown is open");
    assert_eq!(h.state().ui.document_windows.floating[0].0.documents.len(), 2, "one window holds both tabs");

    // The OS runs the move: the window moves with the button held, onto the main window's tabs.
    let down = Arc::new(AtomicBool::new(false));
    let pointer = Rc::new(Cell::new(None::<egui::Pos2>));
    {
        let (down, pointer) = (Arc::clone(&down), Rc::clone(&pointer));
        let app = h.state_mut();
        app.services.primary_down = Some(Box::new(move || down.load(Ordering::SeqCst)));
        app.services.cursor_pos = Some(Box::new(move |_| pointer.get()));
    }
    let target = h.state().dock_drop_rect.expect("the main window has a place to dock");
    let grab = egui::vec2(40.0, 10.0);
    let over = Rect::from_min_size(target.center() - grab, window_rect().size());
    down.store(true, Ordering::SeqCst);
    host.borrow_mut().moved = Some(over);
    pointer.set(Some(over.min + grab));
    steps(&mut h, 2);

    // The pass the button goes up in, the closing tab's close button is pressed too.
    let close = {
        let host = host.borrow();
        let nodes = host.nodes.get(&id).expect("the window's access tree");
        let labels: Vec<String> = nodes.values().filter_map(|n| n.label().map(str::to_owned)).collect();
        nodes
            .iter()
            .find(|(_, n)| n.role() == egui::accesskit::Role::Button && n.label().is_some_and(|l| l.contains("Close") && l.contains("Closing")))
            .map(|(node, _)| *node)
            .unwrap_or_else(|| panic!("the Closing tab has a close button: {labels:?}"))
    };
    host.borrow_mut()
        .events
        .insert(id, vec![Event::AccessKitActionRequest(ActionRequest { action: Action::Click, target_tree: TreeId::ROOT, target_node: close, data: None })]);
    down.store(false, Ordering::SeqCst);
    steps(&mut h, 1);

    let state = h.state();
    assert!(doc(&h, "Closing").is_none(), "the tab's document closed in the pass");
    assert!(state.ui.document_windows.floating.is_empty(), "the window docked in the same pass");
    assert_eq!(active(state), shown, "the document the window showed is in front");
}

/// #26017: a tab row that changes height on a window at its smallest height (a Large Tabs preview) and changes back
/// leaves the window as it was. A change of its height in between, even one there and back, ends that, and a row that appears always
/// grows the window.
#[test]
fn a_tab_row_resized_at_the_smallest_height_and_back_leaves_the_window_as_it_was() {
    let mut app = app_with(&["N1"]);
    invoke(&mut app, "window.arrange.floatAllInWindows", json!({}));
    let window = window_of(&app, active(&app)).expect("the document floats");
    let ctx = app.ctx().clone();
    let resize = |app: &mut PhotocraftApp, height: f32| {
        let rect = &mut app.ui.document_windows.floating.iter_mut().find(|(group, _)| group.id == window).unwrap().1;
        rect.max.y = rect.min.y + height;
    };
    let fit = |app: &mut PhotocraftApp, row: f32| {
        super::fit_tab_row(app, &ctx, window, row);
        app.ui.document_windows.floating.iter().find(|(group, _)| group.id == window).unwrap().1.height()
    };
    let (small, large, smallest) = (28.0, 34.0, super::MIN_SIZE.y);

    fit(&mut app, large);
    resize(&mut app, smallest);
    assert_eq!(fit(&mut app, small), smallest, "the window cannot shrink");
    assert_eq!(fit(&mut app, large), smallest, "the row's way back leaves the window as it was");

    fit(&mut app, small);
    for height in [smallest + 140.0, smallest] {
        resize(&mut app, height);
        fit(&mut app, small);
    }
    assert_eq!(fit(&mut app, large), smallest + (large - small), "a window resized there and back owes nothing");

    resize(&mut app, smallest);
    let gone = fit(&mut app, 0.0);
    assert_eq!(fit(&mut app, large), gone + large, "a row that appears grows the window by its full height");
}
