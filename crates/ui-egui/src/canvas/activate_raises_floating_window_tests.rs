use std::{cell::RefCell, rc::Rc};

use craft::window::policy::{Decision, Desktop, DesktopKind, Frame};
use egui::{Context, FullOutput, Pos2, RawInput, Rect, ViewportCommand, ViewportId, ViewportIdMap, ViewportInfo, pos2, vec2};
use serde_json::json;

use super::*;

fn window_info(rect: Rect, focused: bool) -> ViewportInfo {
    ViewportInfo { inner_rect: Some(rect), outer_rect: Some(rect), focused: Some(focused), native_pixels_per_point: Some(1.0), ..Default::default() }
}

fn frame(app: &mut PhotocraftApp, viewports: &RefCell<ViewportIdMap<ViewportInfo>>) -> FullOutput {
    use eframe::App as _;

    let ctx = app.ctx().clone();
    let mut input =
        RawInput { viewports: viewports.borrow().clone(), screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0))), ..Default::default() };
    app.raw_input_hook(&ctx, &mut input);
    let mut output = ctx.run_ui(input, |ui| super::extra_windows(app, ui));
    output.textures_delta.clear();
    output
}

fn invoke(app: &mut PhotocraftApp, id: &str) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, json!({})).unwrap();
}

fn focus_commands(output: &FullOutput) -> Vec<(ViewportId, &ViewportCommand)> {
    output
        .viewport_output
        .iter()
        .flat_map(|(&id, viewport)| {
            viewport.commands.iter().filter(|command| matches!(command, ViewportCommand::Focus | ViewportCommand::Minimized(false))).map(move |c| (id, c))
        })
        .collect()
}

#[test]
fn window_list_restores_and_keyboard_cycles_visible_floating_documents() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let ctx = app.ctx().clone();
    let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
    PhotocraftApp::setup_window(&ctx, crate::theme::AppTheme::pro(), Decision { frame: Frame::Native, overridden: None, desktop }, None);
    ctx.set_embed_viewports(false);
    let viewports = Rc::new(RefCell::new(ViewportIdMap::default()));
    viewports.borrow_mut().insert(ViewportId::ROOT, window_info(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0)), true));
    let windows = viewports.clone();
    Context::set_immediate_viewport_renderer(move |ctx, mut window| {
        let id = window.ids.this;
        let rect = Rect::from_min_size(window.builder.position.unwrap_or(Pos2::ZERO), window.builder.inner_size.unwrap_or(vec2(360.0, 260.0)));
        windows.borrow_mut().entry(id).or_insert_with(|| window_info(rect, false));
        let input = RawInput {
            viewport_id: id,
            viewports: windows.borrow().clone(),
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, rect.size())),
            focused: false,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| (window.viewport_ui_cb)(ui)).textures_delta.clear();
    });

    for name in ["First", "Second", "Docked"] {
        app.run("file.new", json!({"name": name, "width": 200, "height": 150})).unwrap();
    }
    app.sync_views();
    let first_rect = Rect::from_min_size(pos2(90.0, 70.0), vec2(360.0, 260.0));
    let second_rect = first_rect.translate(vec2(140.0, 70.0));
    for (index, rect) in [(0, first_rect), (1, second_rect)] {
        let doc = app.session.documents()[index].doc.id;
        assert!(app.ui.document_windows.float(&crate::state::ViewKey::first(doc), rect).is_some());
    }
    let output = frame(&mut app, &viewports);
    let viewport = |name: &str| {
        output.viewport_output.iter().find(|(_, v)| v.builder.title.as_ref().is_some_and(|title| title.contains(name))).map(|(&id, _)| id).unwrap()
    };
    let first = viewport("First");
    let second = viewport("Second");
    viewports.borrow_mut().get_mut(&first).unwrap().minimized = Some(true);
    frame(&mut app, &viewports);

    // The shortcut wraps in opening order but leaves a minimized target minimized.
    invoke(&mut app, "window.nextDocument");
    assert_eq!(app.session.active_index(), Some(0));
    assert!(focus_commands(&frame(&mut app, &viewports)).is_empty());

    // Selecting that same document in the Window menu restores it and moves focus to its viewport.
    invoke(&mut app, "window.document.0");
    assert_eq!(focus_commands(&frame(&mut app, &viewports)), [(first, &ViewportCommand::Minimized(false)), (first, &ViewportCommand::Focus)]);
    assert_eq!(app.ui.document_windows.floating[0].1, first_rect);
    viewports.borrow_mut().get_mut(&first).unwrap().minimized = Some(false);
    assert!(focus_commands(&frame(&mut app, &viewports)).is_empty(), "raising is a one-shot request");

    for (command, index, target) in [("window.nextDocument", 1, second), ("window.previousDocument", 0, first)] {
        invoke(&mut app, command);
        assert_eq!(app.session.active_index(), Some(index));
        assert!(focus_commands(&frame(&mut app, &viewports)).contains(&(target, &ViewportCommand::Focus)));
    }

    invoke(&mut app, "window.previousDocument");
    assert_eq!(app.session.active_index(), Some(2));
    assert!(focus_commands(&frame(&mut app, &viewports)).is_empty(), "a docked document needs no floating window focus");
}
