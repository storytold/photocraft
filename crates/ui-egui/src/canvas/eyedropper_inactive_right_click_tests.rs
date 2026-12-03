//! #17720: a secondary click samples an inactive tile without moving focus or opening a context menu.

use craft::behavior::{PointerButton, kurbo::Point};
use craft::color_ui::ui::SampleSource;
use craft::keymap::Mods;
use craft::ui::canvas::ToolHost;
use craft::ui::runtime::windows::WindowHost;
use egui::{Pos2, ViewportId};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{document_display::CanvasHost, testing};
use crate::canvas_tool_menu::MenuKind;
use crate::state::Tool;

fn click(app: &mut PhotocraftApp, at: Pos2, button: PointerButton) {
    let host = WindowHost::of(app.ctx());
    host.inject_click(ViewportId::ROOT, at, button, 1, Mods::NONE, false);
    for _ in 0..8 {
        testing::frame(app);
        if host.injected_idle() {
            return;
        }
    }
    panic!("the tile click was not delivered");
}

#[test]
fn right_click_samples_the_inactive_tile_and_keeps_the_active_tiles_menus() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 800, "height": 600, "name": "A", "background": "white"})).unwrap();
    app.run("file.new", json!({"width": 400, "height": 300, "name": "B", "background": "#14b4c8"})).unwrap();
    let current = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.new.layer", json!({"name": "Orange"})).unwrap();
    app.session
        .edit("Orange patch", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            surface.fill_rect(photocraft_geom::Rect::new(100, 0, 300, 300), &[250.0 / 255.0, 120.0 / 255.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    app.run("layer.select", json!({"layer": current.0})).unwrap();
    app.run("document.activate", json!({"document": 0})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Eyedropper;
    app.ui.extras.rulers = false;
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "window.arrange.tileAllVertically", json!({})).unwrap();
    app.ui.views[0].zoom = 0.25;
    app.ui.views[1].zoom = 0.5;
    testing::shown(&mut app);

    let left = ToolHost::shown_space(&ctx, CanvasHost::main(0).canvas_id()).expect("A is shown").view;
    let right = ToolHost::shown_space(&ctx, CanvasHost::main(1).canvas_id()).expect("B is shown").view;
    let in_a = left.to_screen(Point::new(400.0, 300.0));
    let in_b = right.to_screen(Point::new(150.0, 150.0));
    let pasteboard = left.to_screen(Point::new(-20.0, 300.0));
    let b_pasteboard = right.to_screen(Point::new(-20.0, 150.0));
    assert!(left.rect.contains(in_a) && left.rect.contains(pasteboard));
    assert!(right.rect.contains(in_b) && !left.rect.contains(in_b));
    assert!(right.rect.contains(b_pasteboard) && !left.rect.contains(b_pasteboard));

    click(&mut app, in_a, PointerButton::Primary);
    let active = app.session.active().unwrap().doc.id;
    let focus = ctx.memory(|memory| memory.focused());
    assert!(focus.is_some(), "the active tile owns keyboard focus before the secondary click");
    for (source, expected) in [(SampleSource::All, [250.0, 120.0, 0.0]), (SampleSource::Current, [20.0, 180.0, 200.0])] {
        app.ui.tool_options.eyedropper.source = source;
        click(&mut app, in_b, PointerButton::Secondary);
        for (actual, expected) in app.session.tools.foreground.into_iter().zip(expected) {
            assert!((actual * 255.0 - expected).abs() <= 1.0, "{source:?}: {actual}");
        }
        assert_eq!(app.session.active().unwrap().doc.id, active);
        assert_eq!(ctx.memory(|memory| memory.focused()), focus);
        assert!(app.ui.canvas_tool_menu.is_none(), "B opens neither the tool menu nor A's pasteboard menu");
    }

    let swatches = (app.session.tools.foreground, app.session.tools.background);
    let revisions: Vec<_> = app.session.documents().iter().map(|st| st.revision).collect();
    click(&mut app, b_pasteboard, PointerButton::Secondary);
    assert!(app.ui.canvas_tool_menu.is_none(), "B's pasteboard must not open a menu for A");
    assert_eq!((app.session.tools.foreground, app.session.tools.background), swatches);
    assert!(app.session.documents().iter().map(|st| st.revision).eq(revisions));
    assert_eq!(app.session.active().unwrap().doc.id, active);
    assert_eq!(ctx.memory(|memory| memory.focused()), focus);

    click(&mut app, in_a, PointerButton::Secondary);
    let menu = app.ui.canvas_tool_menu.take().expect("A keeps its Eyedropper menu");
    assert_eq!(menu.kind, MenuKind::Tool);
    assert_eq!(menu.tool, Tool::Eyedropper);

    click(&mut app, pasteboard, PointerButton::Secondary);
    assert_eq!(app.ui.canvas_tool_menu.as_ref().unwrap().kind, MenuKind::Pasteboard);
}
