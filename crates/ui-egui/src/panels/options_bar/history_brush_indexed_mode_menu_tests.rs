use egui::{Modifiers, accesskit::Role};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{BlendMode, ColorMode};
use photocraft_engine::Session;
use serde_json::json;

use super::fill;
use super::paint::PaintMode;
use crate::canvas::{ToolEvent, paint_tool::stroking, tool_event};
use crate::options_bar_mode_wheel_tests::harness;
use crate::state::Tool;

fn convert(session: &mut Session, mode: ColorMode) {
    if mode == ColorMode::Bitmap {
        session.execute("image.mode.grayscale", json!({})).unwrap();
        session.execute("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    } else {
        session.execute("image.mode.indexedColor", json!({})).unwrap();
    }
}

#[test]
fn history_brush_mode_menu_switches_with_the_document_without_changing_the_brush() {
    for mode in [ColorMode::Indexed, ColorMode::Bitmap] {
        let mut h = harness(Tool::HistoryBrush);
        convert(&mut h.state_mut().session, mode);
        h.run_steps(3);
        let combo = h.get_by_role_and_label(Role::ComboBox, "Mode");
        assert_eq!(combo.accesskit_node().value().as_deref(), Some("Threshold"));
        combo.click();
        h.run_steps(2);
        assert!(h.get_by_label("Multiply").accesskit_node().is_disabled());
        assert!(h.get_by_label("Behind").accesskit_node().is_disabled());
        assert_eq!(h.get_by_label("Darken").accesskit_node().is_disabled(), mode == ColorMode::Indexed);
        assert!(!h.get_by_label("Dissolve").accesskit_node().is_disabled());
        h.get_by_label("Dissolve").click();
        h.run_steps(3);
        assert_eq!(h.state().session.tools.brush.mode, BlendMode::Dissolve);
        h.get_by_role_and_label(Role::ComboBox, "Mode").click();
        h.run_steps(2);
        h.get_by_label("Threshold").click();
        h.run_steps(3);
        assert_eq!(h.state().session.tools.brush.mode, BlendMode::Normal);

        h.state_mut().run("file.new", json!({"width": 16, "height": 16, "mode": "rgb"})).unwrap();
        h.run_steps(3);
        assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Mode").accesskit_node().value().as_deref(), Some("Normal"));
    }
}

#[test]
fn a_retained_history_brush_mode_is_refused_on_the_canvas_press() {
    for mode in [ColorMode::Indexed, ColorMode::Bitmap] {
        let mut h = harness(Tool::HistoryBrush);
        h.get_by_role_and_label(Role::ComboBox, "Mode").click();
        h.run_steps(2);
        h.get_by_label("Multiply").click();
        h.run_steps(3);
        assert_eq!(h.state().session.tools.brush.mode, BlendMode::Multiply);

        let app = h.state_mut();
        app.run("edit.fill", json!({"color": "#ffffff"})).unwrap();
        // Keep both colors in the indexed palette while the stroke area is still white.
        app.run("select.rect", json!({"x": 0, "y": 0, "width": 8, "height": 8})).unwrap();
        app.run("edit.fill", json!({"color": "#000000"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        convert(&mut app.session, mode);
        let source = app.session.active().unwrap().history.past_len();
        app.run("history.setSource", json!({"state": source})).unwrap();
        app.run("edit.fill", json!({"color": "#000000"})).unwrap();
        h.run_steps(3);

        let app = h.state_mut();
        let st = app.session.active().unwrap();
        let (doc, revision, steps) = (st.doc.clone(), st.revision, st.history.past_len());
        let (journal, endpoint) = (app.session.journal.len(), app.last_stroke_end);
        let down = ToolEvent::Down { x: 18.0, y: 24.0, pressure: 1.0 };
        let drag = ToolEvent::Move { x: 40.0, y: 24.0, pressure: 1.0 };
        let up = ToolEvent::Up { x: 40.0, y: 24.0 };
        tool_event(app, down, Modifiers::NONE);
        assert!(app.ui.status_error, "{mode:?}: the press explains the refusal");
        assert_eq!(app.ui.status, "invalid parameters for `paint.historyBrush`: Multiply is unavailable for the History Brush in this color mode");
        assert!(app.framework.dialogs.open_dialogs().is_empty());
        assert!(stroking(app).is_none() && app.live_stroke.is_none(), "{mode:?}: the press starts no stroke");
        tool_event(app, drag, Modifiers::NONE);
        tool_event(app, up, Modifiers::NONE);
        let st = app.session.active().unwrap();
        assert_eq!(st.doc, doc, "{mode:?}: the refused gesture leaves all pixels intact");
        assert_eq!((st.revision, st.history.past_len()), (revision, steps));
        assert_eq!((app.session.journal.len(), app.last_stroke_end), (journal, endpoint));
        assert_eq!(app.session.tools.brush.mode, BlendMode::Multiply);

        h.get_by_role_and_label(Role::ComboBox, "Mode").click();
        h.run_steps(2);
        h.get_by_label("Threshold").click();
        h.run_steps(3);
        let app = h.state_mut();
        assert_eq!(app.session.tools.brush.mode, BlendMode::Normal);
        tool_event(app, down, Modifiers::NONE);
        assert!(stroking(app).is_some() && app.live_stroke.is_some(), "{mode:?}: Threshold starts the normal live stroke");
        tool_event(app, drag, Modifiers::NONE);
        tool_event(app, up, Modifiers::NONE);
        let st = app.session.active().unwrap();
        let before = doc.layers[0].surface().unwrap().rgba(28, 24)[0];
        let after = st.doc.layers[0].surface().unwrap().rgba(28, 24)[0];
        assert!(after > before, "{mode:?}: Threshold paints from the lighter History source");
        assert_eq!(st.history.past_len(), steps + 1);
    }
}

#[test]
fn restricted_lists_keep_the_other_blend_groups_and_disable_unavailable_entries() {
    let rgb = fill::history_brush_mode_entries(Some(ColorMode::Rgb));
    let order: Vec<_> = rgb.iter().map(|e| e.value().copied()).filter(|v| *v != Some(PaintMode::Behind)).collect();
    for mode in [ColorMode::Indexed, ColorMode::Bitmap] {
        let entries = fill::history_brush_mode_entries(Some(mode));
        let common: Vec<_> = entries.iter().map(|e| e.value().copied()).filter(|v| *v != Some(PaintMode::Behind)).collect();
        assert_eq!(common, order, "blend modes and group separators");
        let behind = entries.iter().position(|e| e.value() == Some(&PaintMode::Behind)).unwrap();
        assert_eq!(entries[behind - 1].value(), Some(&PaintMode::Blend(BlendMode::Dissolve)));
        for e in entries {
            let enabled = match e.value() {
                Some(PaintMode::Blend(BlendMode::Normal | BlendMode::Dissolve)) => true,
                Some(PaintMode::Blend(BlendMode::Darken | BlendMode::Lighten)) => mode == ColorMode::Bitmap,
                _ => false,
            };
            assert_eq!(e.is_enabled(), enabled, "{mode:?} {:?}", e.value());
        }
    }
}

#[test]
fn history_brush_refuses_disabled_modes_for_commands_and_live_strokes_without_an_edit() {
    for mode in [ColorMode::Indexed, ColorMode::Bitmap] {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 24, "height": 16, "background": "white"})).unwrap();
        convert(&mut s, mode);
        let source = s.active().unwrap().history.entries().len() - 1;
        s.execute("edit.fill", json!({"color": "#000000"})).unwrap();
        let stroke = |blend: &str| json!({"points":[[4,8],[20,8]],"size":6,"hardness":100,"state":source,"mode":blend});
        for blend in ["multiply", "lighten"] {
            if mode == ColorMode::Bitmap && blend == "lighten" {
                continue;
            }
            let st = s.active().unwrap();
            let (doc, steps) = (st.doc.clone(), st.history.past_len());
            let p = stroke(blend);
            assert!(photocraft_engine::retouch_cmds::LiveRetouch::begin(&s, "paint.historyBrush", &p).is_err());
            let error = s.execute("paint.historyBrush", p).unwrap_err();
            assert!(error.to_string().contains("unavailable"), "{error}");
            let st = s.active().unwrap();
            assert!(doc == st.doc);
            assert_eq!(steps, st.history.past_len());
        }
        let mut eraser = stroke("multiply");
        eraser["eraseToHistory"] = json!(true);
        assert!(photocraft_engine::retouch_cmds::LiveRetouch::begin(&s, "paint.historyBrush", &eraser).is_ok());
        s.execute("paint.historyBrush", eraser).unwrap();
        for blend in ["normal", "dissolve", "darken", "lighten"] {
            if mode == ColorMode::Indexed && matches!(blend, "darken" | "lighten") {
                continue;
            }
            s.execute("paint.historyBrush", stroke(blend)).unwrap();
        }
    }
}
