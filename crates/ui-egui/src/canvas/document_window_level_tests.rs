//! #10893: a floating document window, Float in Window's and New Window for Document's alike, stays in front of the
//! main window while the app is in use, so a click on the toolbar, the options bar or a panel no longer sends it
//! behind: on Windows the main window owns it, elsewhere it is topmost. Under a dialog in the main window it is not
//! topmost and stays shown, as a filter dialog previews its result on the document; on Windows it stays owned, and
//! craft-libs shows a dialog it covers in a window above it.

use std::cell::RefCell;
use std::rc::Rc;

use egui::{Context, Pos2, Rect, ViewportId, ViewportIdMap, ViewportInfo, WindowLevel};
use serde_json::json;

use crate::PhotocraftApp;

/// The level a document window's OS window was last built with, and the OS window that owns it.
type Stand = (Option<WindowLevel>, Option<ViewportId>);

/// How each document window's OS window was last built, by OS window, with its title. Two views of one document share a
/// title.
type Levels = Rc<RefCell<Vec<(ViewportId, String, Stand)>>>;

/// Asserts that the document window `title` stands in front of the main window. Windows keeps an owned window above its
/// owner, so there the main window owns it at the ordinary level; elsewhere it is topmost.
fn assert_in_front(title: &str, (level, owner): Stand, when: &str) {
    if cfg!(windows) {
        assert_eq!((level, owner), (Some(WindowLevel::Normal), Some(ViewportId::ROOT)), "{title} stays in front {when}");
    } else {
        assert_eq!(level, Some(WindowLevel::AlwaysOnTop), "{title} stays in front {when}");
    }
}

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

/// One pass in the order eframe runs them, with the main window focused: the user just clicked it.
fn pass(app: &mut PhotocraftApp, ctx: &Context, hidden: &Hidden) {
    use eframe::App as _;
    let window = Rect::from_min_size(Pos2::new(200.0, 100.0), egui::vec2(1000.0, 720.0));
    let mut viewports = ViewportIdMap::default();
    viewports.insert(
        ViewportId::ROOT,
        ViewportInfo {
            inner_rect: Some(window),
            outer_rect: Some(window),
            focused: Some(true),
            minimized: Some(false),
            native_pixels_per_point: Some(1.0),
            ..Default::default()
        },
    );
    let local = Rect::from_min_size(Pos2::ZERO, window.size());
    let mut input = egui::RawInput { viewport_id: ViewportId::ROOT, screen_rect: Some(local), viewports, focused: true, ..Default::default() };
    app.raw_input_hook(ctx, &mut input);
    let mut frame = eframe::Frame::_new_kittest();
    let mut output = ctx.run_ui(input, |ui| {
        app.logic(ui.ctx(), &mut frame);
        app.ui(ui, &mut frame);
    });
    note_hidden(hidden, &output);
    output.textures_delta.clear();
}

/// Runs each OS window's pass as the desktop does, unfocused, and records the level every titled one (a document
/// window, not a popup window of its layers) was built with.
fn native_windows() -> (Levels, Hidden) {
    let levels = Levels::default();
    let seen = Rc::clone(&levels);
    let hidden = Hidden::default();
    let hid = Rc::clone(&hidden);
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
        let id = viewport.ids.this;
        if let Some(title) = viewport.builder.title.clone().filter(|title| !title.is_empty()) {
            let mut seen = seen.borrow_mut();
            let (level, owner) = (viewport.builder.window_level, viewport.builder.owner);
            match seen.iter_mut().find(|(known, _, _)| *known == id) {
                Some(entry) => entry.2 = (level.or(entry.2.0), owner.or(entry.2.1)),
                None => seen.push((id, title, (level, owner))),
            }
        }
        let rect = Rect::from_min_size(viewport.builder.position.unwrap_or_default(), viewport.builder.inner_size.unwrap_or(egui::vec2(400.0, 300.0)));
        let mut viewports = ViewportIdMap::default();
        viewports.insert(id, ViewportInfo { inner_rect: Some(rect), outer_rect: Some(rect), focused: Some(false), ..Default::default() });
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

/// The app with one document's two views (the second from New Window for Document) floated, each in an OS window of
/// its own as on the desktop; `dialog` opens a dialog in the main window first. Returns how
/// each document window last stood (under the dialog, when one opened), and the OS windows the app hid, also
/// while the dialog closed.
fn document_window_levels(dialog: bool) -> (Vec<(String, Stand)>, Vec<ViewportId>) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({ "width": 300, "height": 220, "name": "doc" })).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    PhotocraftApp::setup_context(&ctx, Default::default());
    ctx.set_embed_viewports(false);
    let (levels, hidden) = native_windows();
    for _ in 0..3 {
        pass(&mut app, &ctx, &hidden);
    }
    crate::menus::invoke(&mut app, &ctx, "window.arrange.newWindowForDocument", json!({})).expect("a second view opens");
    let document = app.session.documents()[0].doc.id;
    for key in super::document_windows::views_of(&app, document) {
        crate::menus::invoke(&mut app, &ctx, "window.arrange.floatInWindow", json!({"document": document.0, "view": key.view})).expect("the view floats");
    }
    if dialog {
        let _dialog = crate::filter_dialog::open(&mut app, "image.rotation.arbitrary");
        assert!(app.dialog_open(), "the dialog is open in the main window");
    }
    for _ in 0..4 {
        pass(&mut app, &ctx, &hidden);
    }
    assert_eq!(app.ui.document_windows.floating.len(), 2, "two floating document windows");
    let levels_then: Vec<(String, Stand)> = levels.borrow().iter().map(|(_, title, stand)| (title.clone(), *stand)).collect();
    assert_eq!(levels_then.len(), 2, "both are OS windows of their own: {levels_then:?}");
    if dialog {
        let ids: Vec<_> = app.framework.dialogs.stack().ids().collect();
        for id in ids {
            app.framework.dialogs.cancel_by_id(&ctx, id);
        }
        for _ in 0..4 {
            pass(&mut app, &ctx, &hidden);
        }
    }
    let hidden = hidden.borrow().clone();
    (levels_then, hidden)
}

#[test]
fn floating_document_windows_stay_in_front_of_the_focused_main_window() {
    for (title, stand) in document_window_levels(false).0 {
        assert_in_front(&title, stand, "of the main window the user clicked");
    }
}

#[test]
fn floating_document_windows_give_way_to_a_dialog_in_the_main_window() {
    let (levels, hidden) = document_window_levels(true);
    for (title, (level, _)) in levels {
        assert_ne!(level, Some(WindowLevel::AlwaysOnTop), "{title} must not cover the main window's dialog");
    }
    assert!(hidden.is_empty(), "a filter dialog previews on the document, so its window stays shown, also as it closes: {hidden:?}");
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
    for (_, title, stand) in levels.borrow().iter() {
        assert_in_front(title, *stand, "of the main window while the menu is open");
    }
}
