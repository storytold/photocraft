//! #28572: leaving the Pencil, or closing the document, while the target refuses a stored Behind or Clear commits the
//! shown Normal; the pixel layer, a held tool letter and a target change without a tool switch keep the stored mode.

use egui::{Key, Modifiers, vec2};
use photocraft_doc::BlendMode;
use serde_json::json;

use super::{Item, stored};
use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

/// A pixel layer in an RGB document with Behind or Clear stored for the Pencil.
fn app(mode: Item) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    crate::tool_memory::select(&mut app, Tool::Pencil);
    crate::paint_mouse::sync_tool_brush(&mut app);
    super::choose(&mut app, mode);
    assert_eq!(stored(&app, Tool::Pencil), Some(mode));
    app
}

/// A second document whose only layer refuses the modes.
fn open(app: &mut PhotocraftApp, convert: &str) {
    app.run("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    let bitmap = convert == "image.mode.bitmap";
    if bitmap {
        app.run("image.mode.grayscale", json!({})).unwrap();
    }
    app.run(convert, if bitmap { json!({"method": "threshold"}) } else { json!({}) }).unwrap();
}

/// The mode the Pencil has once it is picked again.
fn back_on_the_pencil(app: &mut PhotocraftApp) -> Option<Item> {
    crate::tool_memory::select(app, Tool::Pencil);
    crate::paint_mouse::sync_tool_brush(app);
    stored(app, Tool::Pencil)
}

#[test]
fn a_tool_switch_on_a_refusing_target_commits_normal() {
    for mode in [Item::Behind, Item::Clear] {
        for target in ["pixels", "image.mode.indexedColor", "image.mode.bitmap", "alpha", "quick mask"] {
            let mut app = app(mode);
            match target {
                "pixels" => {}
                "alpha" => {
                    app.run("channel.new", json!({})).unwrap();
                    assert!(crate::panels::color::alpha_target(&app));
                }
                "quick mask" => drop(app.run(crate::panels::QUICK_MASK, json!({})).unwrap()),
                convert => open(&mut app, convert),
            }
            assert_eq!(stored(&app, Tool::Pencil), Some(mode), "{target}: the target alone keeps the mode");
            crate::tool_memory::select(&mut app, Tool::Brush);
            let wanted = if target == "pixels" { mode } else { Item::Blend(BlendMode::Normal) };
            assert_eq!(back_on_the_pencil(&mut app), Some(wanted), "{target}");
        }
    }
}

#[test]
fn a_tapped_letter_commits_normal_and_a_held_one_keeps_the_mode() {
    for (letter, hold) in [(Key::V, false), (Key::B, false), (Key::V, true)] {
        let mut app = app(Item::Behind);
        // With no time left for a tap, every press of a letter is a hold that springs back.
        app.session.edit_prefs(|p| {
            p.tools.use_shift_key_for_tool_switch = false;
            p.tools.spring_loaded_timing_ms = if hold { 0 } else { 10_000 };
        });
        open(&mut app, "image.mode.indexedColor");
        testing::window(&mut app, vec2(900.0, 650.0));
        testing::key(&mut app, letter, Modifiers::NONE);
        assert_eq!(app.ui.tool == Tool::Pencil, hold, "{letter:?}");
        let wanted = if hold { Item::Behind } else { Item::Blend(BlendMode::Normal) };
        assert_eq!(back_on_the_pencil(&mut app), Some(wanted), "{letter:?}, hold {hold}");
    }
}

/// The committed Normal changes the session brush, which the Move tool leaves with the Pencil: the saved last brush
/// has to follow, or Behind comes back after a restart.
#[test]
fn the_committed_normal_is_saved_as_the_last_brush() {
    let ctx = egui::Context::default();
    let mut app = app(Item::Behind);
    crate::last_brush::persist(&mut app, &ctx);
    assert_eq!(app.session.prefs().last_brush["brush"]["behind"], json!(true));
    open(&mut app, "image.mode.indexedColor");
    crate::tool_memory::select(&mut app, Tool::Move);
    assert_eq!(app.ui.brush_tool, Tool::Pencil, "the Move tool has no brush, so the Pencil keeps the session brush");
    assert!(!app.session.tools.brush.behind);
    crate::last_brush::persist(&mut app, &ctx);
    assert_ne!(app.session.prefs().last_brush["brush"]["behind"], json!(true));
}

#[test]
fn closing_the_active_indexed_document_commits_normal() {
    for (active, convert) in [(1, "image.mode.indexedColor"), (0, "image.mode.indexedColor"), (1, "image.mode.bitmap")] {
        let mut app = app(Item::Clear);
        open(&mut app, convert);
        app.run("document.activate", json!({"document": active})).unwrap();
        app.run("file.close", json!({"document": 1, "save": "discard"})).unwrap();
        assert_eq!(app.session.documents().len(), 1);
        let commits = active == 1 && convert == "image.mode.indexedColor";
        let wanted = if commits { Item::Blend(BlendMode::Normal) } else { Item::Clear };
        assert_eq!(stored(&app, Tool::Pencil), Some(wanted), "document {active} active, {convert}");
    }
}
