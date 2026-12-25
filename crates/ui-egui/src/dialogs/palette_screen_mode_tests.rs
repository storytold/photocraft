//! Full Screen Mode picked in Edit › Search (the docked panel) goes full screen (#24298).

use craft::ui::runtime::commands::CommandRef;
use craft::ui::shell::{ScreenMode, ScreenModeCommands};
use serde_json::json;

use crate::PhotocraftApp;

fn app(doc: bool) -> (Box<PhotocraftApp>, egui::Context) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    // Enter takes the best match (#26540).
    app.session.edit_prefs(|prefs| prefs.search.quick_select = true);
    if doc {
        app.run("file.new", json!({"width": 100, "height": 80})).unwrap();
        app.sync_views();
    }
    let ctx = app.ctx().clone();
    (app, ctx)
}

/// One frame of the whole app, as the platform runs it: the runtime's output of the last pass first, then `events`.
fn frame(app: &mut PhotocraftApp, ctx: &egui::Context, events: Vec<egui::Event>) -> Option<egui::accesskit::TreeUpdate> {
    app.framework_before_input(ctx);
    let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0)));
    let mut output = ctx.run_ui(egui::RawInput { events, screen_rect, ..Default::default() }, |ui| {
        let mut frame = eframe::Frame::_new_kittest();
        app.logic_frame(ui.ctx(), &mut frame);
        app.ui_frame(ui, &mut frame);
    });
    output.textures_delta.clear();
    output.platform_output.accesskit_update.take()
}

/// The middle of the Search panel's field, from the accessibility tree.
fn search_field(app: &mut PhotocraftApp, ctx: &egui::Context) -> egui::Pos2 {
    ctx.enable_accesskit();
    let _ = frame(app, ctx, vec![]);
    let tree = frame(app, ctx, vec![]).expect("the accessibility tree");
    let (_, node) = tree.nodes.iter().find(|(_, n)| n.label() == Some("Search commands")).expect("the search field");
    let at = node.bounds().expect("the field's bounds");
    egui::pos2(((at.x0 + at.x1) / 2.0) as f32, ((at.y0 + at.y1) / 2.0) as f32)
}

fn enter(pressed: bool) -> egui::Event {
    egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE }
}

/// Opens Edit › Search, types `query` and presses Enter on the first result, then lets a pick run.
fn search_and_enter(app: &mut PhotocraftApp, ctx: &egui::Context, query: &str) {
    for _ in 0..2 {
        frame(app, ctx, vec![]);
    }
    // The panel keeps its query, so a second search would be typed behind the first.
    app.ui.palette.search = Default::default();
    crate::menus::invoke(app, ctx, "edit.search", json!({})).unwrap();
    frame(app, ctx, vec![]);
    frame(app, ctx, vec![]);
    assert!(app.ui.palette.open, "Edit › Search opens the palette");
    // The panel leaves the keyboard with the app until its field is clicked (#26535).
    let field = search_field(app, ctx);
    let press = |pressed| egui::Event::PointerButton { pos: field, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    frame(app, ctx, vec![egui::Event::PointerMoved(field), press(true)]);
    frame(app, ctx, vec![press(false)]);
    frame(app, ctx, vec![egui::Event::Text(query.into())]);
    frame(app, ctx, vec![]);
    frame(app, ctx, vec![]);
    frame(app, ctx, vec![enter(true), enter(false)]);
    for _ in 0..3 {
        frame(app, ctx, vec![]);
    }
}

/// [`search_and_enter`] on an enabled result: the pick closes the palette.
fn search_and_pick(app: &mut PhotocraftApp, ctx: &egui::Context, query: &str) {
    search_and_enter(app, ctx, query);
    assert!(!app.ui.palette.open, "the pick closes the palette");
}

#[test]
fn full_screen_mode_picked_in_search_goes_full_screen() {
    let (mut app, ctx) = app(true);
    search_and_pick(&mut app, &ctx, "Full Screen Mode");
    assert!(!app.ui.status_error, "no refusal: {}", app.ui.status);
    assert_eq!(app.ui.view.screen_mode, ScreenMode::FullScreen);
    // Standard Screen Mode found the same way returns.
    search_and_pick(&mut app, &ctx, "Standard Screen Mode");
    assert!(!app.ui.status_error, "no refusal: {}", app.ui.status);
    assert_eq!(app.ui.view.screen_mode, ScreenMode::Standard);
}

/// Without a document the menu row is greyed (#9349): the palette lists it disabled, Enter runs nothing and the window
/// stays as it is.
#[test]
fn full_screen_mode_without_a_document_does_not_run() {
    let (mut app, ctx) = app(false);
    search_and_enter(&mut app, &ctx, "Full Screen Mode");
    assert!(app.ui.palette.open, "a disabled result does not run, so the palette stays open");
    assert_eq!(app.ui.view.screen_mode, ScreenMode::Standard);
}

/// The palette lists each screen mode as the shell's own command, still found by the row's id, and a screen mode run
/// from the menu comes back in its recents as that same entry.
#[test]
fn screen_mode_entries_are_the_shells_commands() {
    let (mut app, ctx) = app(true);
    let entries = super::entries(&mut app, &ctx);
    for (id, command) in [
        ("view.screenMode.standard", ScreenModeCommands::Standard),
        ("view.screenMode.fullScreenWithMenuBar", ScreenModeCommands::FullScreenWithMenuBar),
        ("view.screenMode.fullScreen", ScreenModeCommands::FullScreen),
    ] {
        let entry = entries.iter().find(|e| e.ids().iter().any(|i| i == id)).unwrap_or_else(|| panic!("{id} is listed"));
        assert_eq!(*entry.command(), CommandRef::from(command), "{id}");
        assert!(!entry.path().is_empty(), "{id} keeps its menu path");
    }
    assert!(entries.iter().all(|e| !crate::shortcut_dispatch::is_screen_mode(&e.command().id)), "no entry fires a PhotoCraft screen-mode row");
    super::note_recent(&mut app, "view.screenMode.fullScreen");
    assert_eq!(app.ui.palette.recents.first(), Some(&CommandRef::from(ScreenModeCommands::FullScreen)));
}
