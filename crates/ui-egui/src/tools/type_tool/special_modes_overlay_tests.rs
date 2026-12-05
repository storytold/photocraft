//! Ordinary horizontal point Type uses the mask presentation only in the measured document modes.

use craft::layers::ui::tree::LayerTree;
use egui::Modifiers;
use photocraft_doc::{ColorMode, LayerId};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{ToolEvent, tool_event};
use crate::panels::layers_tree;
use crate::state::Tool;

use super::host::type_text;
use super::mask_replace_selection_tests::{click, selection};

fn app(mode: ColorMode, tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 400, "height": 240, "background": "white"})).unwrap();
    match mode {
        ColorMode::Indexed => {
            app.run("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "forced": "none"})).unwrap();
        }
        ColorMode::Bitmap => {
            app.run("image.mode.grayscale", json!({})).unwrap();
            app.run("image.mode.bitmap", json!({"method": "threshold", "frequency": 12, "shape": "diamond"})).unwrap();
        }
        ColorMode::Multichannel => {
            app.run("image.mode.multichannel", json!({})).unwrap();
        }
        _ => assert_eq!(mode, ColorMode::Rgb, "the fixture creates RGB directly"),
    }
    assert_eq!(app.session.active().unwrap().doc.mode, mode);
    app.run("select.rect", json!({"x": 270, "y": 150, "width": 40, "height": 30})).unwrap();
    app.sync_views();
    app.ui.extras.snap = false;
    app.ui.tool_options.type_size = 48.0;
    app.ui.tool = tool;
    app
}

fn visible_rows(app: &PhotocraftApp) -> Vec<LayerId> {
    let st = app.session.active_tracked().unwrap();
    let model = layers_tree::model(app, st, &app.ui.layer_filter, false, None);
    model.as_ref().as_ref().unwrap().children(None)
}

#[test]
fn point_type_mask_preview_keeps_the_selection_and_hides_only_the_working_row() {
    for mode in [ColorMode::Indexed, ColorMode::Bitmap, ColorMode::Multichannel] {
        let mut app = app(mode, Tool::Type);
        let rows = visible_rows(&app);
        let before = selection(&app);
        let foreground = app.session.tools.foreground;
        click(&mut app, 80.0, 120.0, Modifiers::NONE);
        type_text(&mut app, "Hi");

        let ed = app.ui.text_edit.as_ref().unwrap();
        let id = LayerId(ed.layer);
        assert!(!ed.mask, "ordinary Type keeps its own commit path");
        assert_eq!(super::special_mode_mask_layer(&app, 0), Some(id), "{mode:?}");
        let doc = &app.session.active().unwrap().doc;
        assert!(doc.layer(id).unwrap().visible, "preview does not change document visibility");
        assert!(super::text_layer(doc, id).unwrap().cache.as_ref().is_some_and(|s| !s.content_bounds().is_empty()));
        let (shown, key) = crate::canvas::display_doc(&mut app, 0);
        assert_ne!(key, 0);
        assert!(!shown.layer(id).unwrap().visible);
        assert_eq!(visible_rows(&app), rows, "{mode:?}: the working row stays out of the Layers model");
        assert!(selection(&app) == before, "{mode:?}: the existing selection stays present");
        assert_eq!(app.session.tools.foreground, foreground);

        super::commit(&mut app);
        let (after, key) = crate::canvas::display_doc(&mut app, 0);
        assert_eq!(key, 0);
        if mode == ColorMode::Multichannel {
            assert!(after.layer(id).unwrap().visible, "the retained Type layer keeps its visibility");
        } else {
            assert!(after.layer(id).is_none(), "the existing selection commit removes the working type layer");
        }
    }
}

#[test]
fn rgb_vertical_type_and_paragraph_type_keep_their_editing_display() {
    for (mode, tool, paragraph) in
        [(ColorMode::Rgb, Tool::Type, false), (ColorMode::Indexed, Tool::VerticalType, false), (ColorMode::Indexed, Tool::Type, true)]
    {
        let mut app = app(mode, tool);
        if paragraph {
            tool_event(&mut app, ToolEvent::Down { x: 80.0, y: 120.0, pressure: 1.0 }, Modifiers::NONE);
            tool_event(&mut app, ToolEvent::Move { x: 250.0, y: 200.0, pressure: 1.0 }, Modifiers::NONE);
            tool_event(&mut app, ToolEvent::Up { x: 250.0, y: 200.0 }, Modifiers::NONE);
        } else {
            click(&mut app, 80.0, 120.0, Modifiers::NONE);
        }
        let id = LayerId(app.ui.text_edit.as_ref().unwrap().layer);
        assert_eq!(super::special_mode_mask_layer(&app, 0), None);
        let (shown, key) = crate::canvas::display_doc(&mut app, 0);
        assert_eq!(key, 0);
        assert!(shown.layer(id).unwrap().visible);
        assert!(visible_rows(&app).contains(&id));
    }
}

/// #20797: the mask preview hides the working layer, and the tint reads the shown document's glyphs. A transform
/// drag's preview reaches that document, so the cutout follows the drag before it is applied.
#[test]
fn point_type_mask_preview_follows_a_transform_drag_before_it_is_applied() {
    for mode in [ColorMode::Indexed, ColorMode::Bitmap, ColorMode::Multichannel] {
        let mut app = app(mode, Tool::Type);
        click(&mut app, 80.0, 120.0, Modifiers::NONE);
        type_text(&mut app, "Hi");
        let id = LayerId(app.ui.text_edit.as_ref().unwrap().layer);
        let glyphs = |doc: &photocraft_doc::Document| super::text_layer(doc, id).unwrap().cache.as_ref().unwrap().content_bounds();
        let before = glyphs(&app.session.active().unwrap().doc);

        let quad = crate::type_transform::frame(&mut app).unwrap().state.quad;
        let (x, y) = ((quad[0].x + quad[2].x) / 2.0, (quad[0].y + quad[2].y) / 2.0);
        let command = Modifiers { command: true, ctrl: true, ..Modifiers::NONE };
        tool_event(&mut app, ToolEvent::Down { x, y, pressure: 1.0 }, command);
        tool_event(&mut app, ToolEvent::Move { x: x + 160.0, y: y + 60.0, pressure: 1.0 }, command);

        let (shown, key) = crate::canvas::display_doc(&mut app, 0);
        assert_ne!(key, 0);
        assert!(!shown.layer(id).unwrap().visible, "{mode:?}: the working layer stays hidden under the preview");
        assert_eq!(glyphs(&app.session.active().unwrap().doc), before, "{mode:?}: the drag is not applied yet");
        let moved = glyphs(&shown);
        assert!(moved.x0 > before.x0 && moved.y0 > before.y0, "{mode:?}: the cutout moved with the preview: {before:?} -> {moved:?}");
    }
}

/// The mask preview tags each transform step's key; damage between steps, and from the untransformed mask
/// preview, still resolves to the text's area instead of forcing a full canvas read.
#[test]
fn point_type_mask_preview_transform_steps_keep_bounded_damage() {
    let mut app = app(ColorMode::Indexed, Tool::Type);
    click(&mut app, 80.0, 120.0, Modifiers::NONE);
    type_text(&mut app, "Hi");
    let (_, base) = crate::canvas::display_doc(&mut app, 0);
    let quad = crate::type_transform::frame(&mut app).unwrap().state.quad;
    let (x, y) = ((quad[0].x + quad[2].x) / 2.0, (quad[0].y + quad[2].y) / 2.0);
    let command = Modifiers { command: true, ctrl: true, ..Modifiers::NONE };
    tool_event(&mut app, ToolEvent::Down { x, y, pressure: 1.0 }, command);
    tool_event(&mut app, ToolEvent::Move { x: x + 40.0, y, pressure: 1.0 }, command);
    let (_, first) = crate::canvas::display_doc(&mut app, 0);
    tool_event(&mut app, ToolEvent::Move { x: x + 80.0, y, pressure: 1.0 }, command);
    let (_, second) = crate::canvas::display_doc(&mut app, 0);
    assert!(base != first && first != second);

    let st = &app.session.documents()[0];
    let (doc, revision, canvas) = (st.doc.id, st.revision, photocraft_geom::Rect::from_size(st.doc.size));
    for (before, after) in [(base, first), (first, second)] {
        let damage = crate::type_transform::damage(&app, doc, revision, before, after).expect("the step's damage resolves");
        let area = |r: photocraft_geom::Rect| u64::from(r.width()) * u64::from(r.height());
        assert!(!damage.is_empty() && area(damage) < area(canvas), "{damage:?} of {canvas:?}");
    }
}

/// Hovered fonts under the mask preview: their tagged keys, and the untransformed mask preview's key, still resolve
/// to the text's area, so each hover does not force a full canvas read.
#[test]
fn point_type_mask_preview_font_hovers_keep_bounded_damage() {
    let mut app = app(ColorMode::Indexed, Tool::Type);
    click(&mut app, 80.0, 120.0, Modifiers::NONE);
    type_text(&mut app, "Hi");
    if let Some(ed) = app.ui.text_edit.as_mut() {
        (ed.anchor, ed.caret) = (0, 2);
    }
    let (_, base) = crate::canvas::display_doc(&mut app, 0);
    crate::type_font_preview::set(&mut app, "JetBrains Mono".into());
    let (_, first) = crate::canvas::display_doc(&mut app, 0);
    crate::type_font_preview::set(&mut app, "Inter".into());
    let (_, second) = crate::canvas::display_doc(&mut app, 0);
    assert!(base != first && first != second);

    let st = &app.session.documents()[0];
    let (doc, revision, canvas) = (st.doc.id, st.revision, photocraft_geom::Rect::from_size(st.doc.size));
    for (before, after) in [(base, first), (first, second)] {
        let damage = crate::type_font_preview::damage(&app, doc, revision, before, after).expect("the hover's damage resolves");
        let area = |r: photocraft_geom::Rect| u64::from(r.width()) * u64::from(r.height());
        assert!(!damage.is_empty() && area(damage) < area(canvas), "{damage:?} of {canvas:?}");
    }
}
