use egui::Modifiers;

use super::tests::{open_here, pick};
use super::*;
use crate::canvas::{ToolEvent, tool_event};

const ANTIALIAS: [&str; 7] = [
    "type.antiAlias.none",
    "type.antiAlias.sharp",
    "type.antiAlias.crisp",
    "type.antiAlias.strong",
    "type.antiAlias.smooth",
    "type.antiAlias.windowsLcd",
    "type.antiAlias.windows",
];

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100, "background": "transparent"})).unwrap();
    app.ui.tool = Tool::Type;
    app.ui.tool_options.type_aa = "smooth".into();
    app
}

fn begin_typing(app: &mut PhotocraftApp) {
    app.sync_views();
    tool_event(app, ToolEvent::Down { x: 20.0, y: 50.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: 20.0, y: 50.0 }, Modifiers::NONE);
    let layer = app.ui.text_edit.as_ref().expect("the Type tool opened a working text layer").layer;
    app.run("type.insertText", json!({"layer": layer, "text": "Hello"})).unwrap();
    assert_eq!(aa(app), "smooth");
}

fn aa(app: &PhotocraftApp) -> &str {
    photocraft_engine::type_extra_cmds::aa_name(crate::type_tool::target_text(app).expect("type target").antialias)
}

fn live_menu(app: &mut PhotocraftApp) -> CanvasToolMenu {
    assert!(open_here(app, Tool::Type, [80.0, 50.0]));
    let menu = app.ui.canvas_tool_menu.clone().unwrap();
    assert!(matches!(menu.kind, MenuKind::TypeEdit { .. }));
    menu
}

fn expect_antialias(app: &PhotocraftApp, menu: &CanvasToolMenu, checked: Option<&str>) {
    let entries = entries(app, menu);
    for id in ANTIALIAS {
        let item = entries.iter().find(|entry| entry.value().is_some_and(|value| value == id)).unwrap_or_else(|| panic!("missing {id}"));
        assert_eq!(item.is_enabled(), checked.is_some(), "{id} availability");
        assert_eq!(item.is_checked(), checked == Some(id), "{id} checkmark");
    }
}

#[test]
fn indexed_live_type_keeps_all_seven_antialias_rows_disabled_and_unchecked() {
    let mut app = app();
    app.run("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "forced": "none"})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.mode, ColorMode::Indexed);
    begin_typing(&mut app);
    let menu = live_menu(&mut app);
    expect_antialias(&app, &menu, None);
    assert!(available(&app, &menu, FAUX_BOLD));
    assert!(!mode_checked(&app, &menu, FAUX_BOLD));
    let revision = app.session.active().unwrap().revision;
    pick(&mut app, "type.antiAlias.crisp");
    assert_eq!(aa(&app), "smooth");
    assert_eq!(app.ui.tool_options.type_aa, "smooth");
    assert_eq!(app.session.active().unwrap().revision, revision);
    assert!(app.ui.text_edit.is_some());

    live_menu(&mut app);
    pick(&mut app, FAUX_BOLD);
    let menu = live_menu(&mut app);
    assert!(mode_checked(&app, &menu, FAUX_BOLD), "an unrelated live type row still works");
    let text = crate::type_tool::target_text(&app).expect("type target");
    assert!(text.char_runs().iter().any(|run| run.style.faux_bold), "Faux Bold applies to the live text");
    expect_antialias(&app, &menu, None);
}

/// Indexed alone greys the rows: Bitmap stands for the other modes and depths.
#[test]
fn live_type_antialias_stays_available_in_bitmap() {
    let mut app = app();
    app.run("image.mode.grayscale", json!({})).unwrap();
    app.run("image.mode.bitmap", json!({"method": "threshold", "frequency": 12, "shape": "diamond"})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.mode, ColorMode::Bitmap);
    begin_typing(&mut app);
    let menu = live_menu(&mut app);
    expect_antialias(&app, &menu, Some("type.antiAlias.smooth"));
    pick(&mut app, "type.antiAlias.crisp");
    assert_eq!(aa(&app), "crisp");
    let menu = live_menu(&mut app);
    expect_antialias(&app, &menu, Some("type.antiAlias.crisp"));
}

#[test]
fn committed_type_context_keeps_its_antialias_controls() {
    let mut app = app();
    let layer = app.run("type.create", json!({"text": "Hello", "size": 14, "x": 1, "y": 22})).unwrap()["layer"].clone();
    app.run("type.antiAlias.smooth", json!({"layer": layer})).unwrap();
    assert!(app.ui.text_edit.is_none());
    assert!(open_here(&mut app, Tool::Type, [16.0, 16.0]));
    let menu = app.ui.canvas_tool_menu.clone().unwrap();
    assert!(matches!(menu.kind, MenuKind::TypeLayer { .. }));
    expect_antialias(&app, &menu, Some("type.antiAlias.smooth"));
    pick(&mut app, "type.antiAlias.crisp");
    assert_eq!(aa(&app), "crisp");
}
