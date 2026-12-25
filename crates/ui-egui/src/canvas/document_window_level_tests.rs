//! #10893: a floating document window, Float in Window's and New Window for Document's alike, stays in front of the
//! main window, so a click on the toolbar, the options bar or a panel no longer sends it behind. #27049: it also stays
//! there under a dialog of the main window, which shows above both. While another app is active it stays there on
//! Windows, and on X11 once the window is marked as owned; on Wayland it goes behind the main window.

use std::cell::RefCell;
use std::rc::Rc;

use egui::{Context, Pos2, Rect, ViewportId, ViewportIdMap, ViewportInfo, WindowLevel};
use serde_json::json;

use crate::PhotocraftApp;

/// How a window was last built: its title, its level, the window that owns it and its place. Two views of one document
/// share a title.
#[derive(Clone, Debug)]
struct Built {
    title: String,
    level: Option<WindowLevel>,
    owner: Option<ViewportId>,
    place: Rect,
    /// Whether the last frame showed it.
    open: bool,
}

impl Built {
    /// Whether it stands in front of the main window: Windows keeps an ordinary window in front of its owner.
    fn in_front_of_main(&self) -> bool {
        let owned = cfg!(windows) && self.owner == Some(ViewportId::ROOT) && self.level == Some(WindowLevel::Normal);
        owned || self.level == Some(WindowLevel::AlwaysOnTop)
    }

    /// Whether it shows a layer of the main window above the document windows, which the framework titles so.
    fn is_layer(&self) -> bool {
        self.title.starts_with("layer ")
    }
}

/// Every OS window with a title, as it was last built.
type Levels = Rc<RefCell<Vec<(ViewportId, Built)>>>;

/// The OS windows (other than the main one) the app sent a command to hide.
type Hidden = Rc<RefCell<Vec<ViewportId>>>;

/// Notes the windows that `output` hides.
fn note_hidden(hidden: &Hidden, output: &egui::FullOutput) {
    for (id, out) in &output.viewport_output {
        if *id != ViewportId::ROOT && out.commands.iter().any(|c| matches!(c, egui::ViewportCommand::Visible(false))) {
            hidden.borrow_mut().push(*id);
        }
    }
}

/// One pass in the order eframe runs them, with the main window focused, as when the user just clicked it, or with the
/// focus in another app. The main window's input lists every window the frame before showed, as eframe's does: the
/// framework lifts a dialog only over windows listed there.
fn pass(app: &mut PhotocraftApp, ctx: &Context, levels: &Levels, hidden: &Hidden, focused: bool) {
    use eframe::App as _;
    let window = Rect::from_min_size(Pos2::new(200.0, 100.0), egui::vec2(1000.0, 720.0));
    let mut viewports = ViewportIdMap::default();
    viewports.insert(
        ViewportId::ROOT,
        ViewportInfo {
            inner_rect: Some(window),
            outer_rect: Some(window),
            focused: Some(focused),
            minimized: Some(false),
            native_pixels_per_point: Some(1.0),
            ..Default::default()
        },
    );
    for (id, built) in levels.borrow_mut().iter_mut() {
        if std::mem::take(&mut built.open) {
            viewports.insert(*id, child_info(built.place));
        }
    }
    let local = Rect::from_min_size(Pos2::ZERO, window.size());
    let mut input = egui::RawInput { viewport_id: ViewportId::ROOT, screen_rect: Some(local), viewports, focused, ..Default::default() };
    app.raw_input_hook(ctx, &mut input);
    let mut frame = eframe::Frame::_new_kittest();
    let mut output = ctx.run_ui(input, |ui| {
        app.logic(ui.ctx(), &mut frame);
        app.ui(ui, &mut frame);
    });
    note_hidden(hidden, &output);
    output.textures_delta.clear();
}

/// What an unfocused OS window at `place` reports.
fn child_info(place: Rect) -> ViewportInfo {
    ViewportInfo { inner_rect: Some(place), outer_rect: Some(place), focused: Some(false), native_pixels_per_point: Some(1.0), ..Default::default() }
}

/// Runs each OS window's pass as the desktop does, unfocused, and records how every titled one (a document window, or a
/// window that shows a layer of the main window) was built.
fn native_windows() -> (Levels, Hidden) {
    let levels = Levels::default();
    let seen = Rc::clone(&levels);
    let hidden = Hidden::default();
    let hid = Rc::clone(&hidden);
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
        let id = viewport.ids.this;
        let (level, owner) = (viewport.builder.window_level, viewport.builder.owner);
        // The builder names the place of an open window only when the app moves it.
        let before = seen.borrow().iter().find(|(known, _)| *known == id).map(|(_, built)| built.place);
        let place = before.unwrap_or(Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 300.0)));
        let rect = Rect::from_min_size(viewport.builder.position.unwrap_or(place.min), viewport.builder.inner_size.unwrap_or(place.size()));
        if let Some(title) = viewport.builder.title.clone().filter(|title| !title.is_empty()) {
            let mut seen = seen.borrow_mut();
            match seen.iter_mut().find(|(known, _)| *known == id) {
                Some((_, built)) => {
                    *built = Built { title, level: level.or(built.level), owner: owner.or(built.owner), place: rect, open: true };
                }
                None => seen.push((id, Built { title, level, owner, place: rect, open: true })),
            }
        }
        let mut viewports = ViewportIdMap::default();
        viewports.insert(id, child_info(rect));
        viewports.insert(ViewportId::ROOT, ctx.input(|input| input.viewport().clone()));
        let input = egui::RawInput {
            viewport_id: id,
            viewports,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, rect.size())),
            focused: false,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui));
        note_hidden(&hid, &output);
        output.textures_delta.clear();
    });
    (levels, hidden)
}

/// What stands beside the main window at one moment.
struct Stand {
    /// The two document windows.
    documents: Vec<Built>,
    /// The windows that show a layer of the main window above them.
    layers: Vec<Built>,
}

/// The app with one document's two views (the second from New Window for Document) floated, each in an OS window of
/// its own as on the desktop.
struct Floated {
    app: Box<PhotocraftApp>,
    ctx: Context,
    levels: Levels,
    hidden: Hidden,
}

impl Floated {
    fn new() -> Self {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("file.new", json!({ "width": 300, "height": 220, "name": "doc" })).unwrap();
        app.sync_views();
        let ctx = app.ctx().clone();
        PhotocraftApp::setup_context(&ctx, Default::default());
        ctx.set_embed_viewports(false);
        let (levels, hidden) = native_windows();
        let mut floated = Floated { app, ctx, levels, hidden };
        floated.passes(3, true);
        crate::menus::invoke(&mut floated.app, &floated.ctx, "window.arrange.newWindowForDocument", json!({})).expect("a second view opens");
        let document = floated.app.session.documents()[0].doc.id;
        for key in super::document_windows::views_of(&floated.app, document) {
            let view = json!({"document": document.0, "view": key.view});
            crate::menus::invoke(&mut floated.app, &floated.ctx, "window.arrange.floatInWindow", view).expect("the view floats");
        }
        floated.passes(4, true);
        assert_eq!(floated.app.ui.document_windows.floating.len(), 2, "two floating document windows");
        floated
    }

    fn passes(&mut self, count: usize, focused: bool) {
        for _ in 0..count {
            pass(&mut self.app, &self.ctx, &self.levels, &self.hidden, focused);
        }
    }

    fn stand(&self) -> Stand {
        let (layers, documents): (Vec<_>, Vec<_>) = self.levels.borrow().iter().map(|(_, built)| built.clone()).partition(Built::is_layer);
        assert_eq!(documents.len(), 2, "both are OS windows of their own: {documents:?}");
        Stand { documents, layers }
    }
}

#[test]
fn floating_document_windows_stay_in_front_of_the_focused_main_window() {
    for built in Floated::new().stand().documents {
        assert!(built.in_front_of_main(), "it stays above the main window the user clicked: {built:?}");
    }
}

#[test]
fn a_dialog_shows_above_the_floating_document_windows_which_stay_in_front_of_the_main_window() {
    let mut floated = Floated::new();
    let _dialog = crate::filter_dialog::open(&mut floated.app, "image.rotation.arbitrary");
    assert!(floated.app.dialog_open(), "the dialog is open in the main window");
    floated.passes(40, true);
    let Stand { documents, layers } = floated.stand();
    for built in &documents {
        assert!(built.in_front_of_main(), "a dialog previews on the document, which stays above the main window: {built:?}");
    }
    assert!(
        layers.iter().any(|layer| layer.open && layer.in_front_of_main()),
        "the dialog has a window of its own in front of the main window (its order against the documents is tested in craft-libs): {layers:?}"
    );
    let ids: Vec<_> = floated.app.framework.dialogs.stack().ids().collect();
    for id in ids {
        floated.app.framework.dialogs.cancel_by_id(&floated.ctx, id);
    }
    floated.passes(4, true);
    assert!(floated.hidden.borrow().is_empty(), "the document windows stay shown under the dialog, also as it closes");
}

/// Windows keeps an owned window in front of its owner and behind the app the user switched to.
#[cfg(windows)]
#[test]
fn floating_document_windows_stay_in_front_of_the_main_window_while_another_app_is_active() {
    let mut floated = Floated::new();
    floated.passes(4, false);
    for built in floated.stand().documents {
        assert!(built.in_front_of_main(), "the document window goes with the main window: {built:?}");
        assert_ne!(built.level, Some(WindowLevel::AlwaysOnTop), "it does not cover the other app: {built:?}");
    }
    assert!(floated.hidden.borrow().is_empty(), "the document windows stay shown while the other app is active");
}

/// The options bar's workspace switcher, a button that opens a menu in the main window.
const SWITCHER: &str = "Choose a Workspace";

#[test]
fn floating_document_windows_stay_shown_under_a_menu_of_the_main_window() {
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    let (levels, hidden) = native_windows();
    let mut h = Harness::builder().with_size(egui::vec2(1000.0, 720.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        cc.egui_ctx.set_embed_viewports(false);
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("file.new", json!({ "width": 300, "height": 220, "name": "doc" })).unwrap();
        app.sync_views();
        let document = app.session.documents()[0].doc.id;
        let rect = Rect::from_min_size(Pos2::new(300.0, 200.0), egui::vec2(500.0, 400.0));
        assert!(app.ui.document_windows.float(&crate::state::ViewKey::first(document), rect).is_some(), "the document floats");
        app
    });
    h.run_steps(8);
    assert_eq!(levels.borrow().len(), 1, "the document is an OS window of its own");
    assert!(hidden.borrow().is_empty(), "nothing hides it before the menu opens");
    h.get_by_role_and_label(Role::Button, SWITCHER).click();
    h.run_steps(8);
    assert!(!craft::ui::runtime::overlay::open_popups(&h.ctx).is_empty(), "the switcher's menu is open in the main window");
    let hidden = hidden.borrow().clone();
    assert!(hidden.is_empty(), "a menu of the main window does not hide the document window: {hidden:?}");
    for (_, built) in levels.borrow().iter() {
        assert!(built.in_front_of_main(), "it stays in front of the main window while the menu is open: {built:?}");
    }
}
