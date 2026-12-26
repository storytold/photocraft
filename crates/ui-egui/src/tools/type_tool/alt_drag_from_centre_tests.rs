//! #29444: the outline an Alt+drag shows is the box the Paragraph Text Size dialog opens with and OK makes: from the
//! press point as centre while ⌥ is held, a square with ⇧, and from the corner once ⌥ is let go.

use egui::{Modifiers, Shape};
use photocraft_doc::text::TextShape;
use serde_json::json;

use crate::canvas::{ToolEvent, testing, tool_event};
use crate::{PhotocraftApp, Tool};

/// Whether `shape` paints a closed outline with these bounds, wherever it starts.
fn paints_box(shape: &Shape, expected: egui::Rect) -> bool {
    match shape {
        Shape::Path(path) => {
            let bounds = egui::Rect::from_points(&path.points);
            path.closed && path.points.len() == 4 && bounds.min.distance(expected.min) < 0.01 && bounds.max.distance(expected.max) < 0.01
        }
        Shape::Vec(shapes) => shapes.iter().any(|shape| paints_box(shape, expected)),
        Shape::PaintChunk(chunk) => chunk.iter().any(|shape| paints_box(&shape.shape, expected)),
        _ => false,
    }
}

#[test]
fn the_outline_the_dialog_and_the_box_are_the_same_rectangle() {
    let shift_alt = Modifiers { shift: true, ..Modifiers::ALT };
    let press = [200.0, 100.0];
    for (what, down, held, to, [x, y, w, h]) in [
        ("⇧⌥ makes a square of twice the shorter axis", shift_alt, shift_alt, [280.0, 130.0], [170.0, 70.0, 60.0, 60.0]),
        ("⌥ let go during the drag draws from the corner", Modifiers::ALT, Modifiers::NONE, [250.0, 150.0], [200.0, 100.0, 50.0, 50.0]),
        ("up and left is not measured and keeps the corner", Modifiers::ALT, Modifiers::ALT, [150.0, 70.0], [150.0, 70.0, 50.0, 30.0]),
    ] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        app.sync_views();
        app.ui.tool = Tool::Type;
        tool_event(&mut app, ToolEvent::Down { x: press[0], y: press[1], pressure: 1.0 }, down);
        tool_event(&mut app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, held);

        app.canvas_tools.frames.as_mut().unwrap().record_paint();
        testing::frame(&mut app);
        let mut paint = app.canvas_tools.frames.as_mut().unwrap().take_paint().unwrap();
        paint.textures_delta.clear();
        let drawn = egui::Rect::from_two_pos(testing::to_screen(&app, [x, y]), testing::to_screen(&app, [x + w, y + h]));
        assert!(paint.shapes.iter().any(|shape| paints_box(&shape.shape, drawn)), "{what}: the outline during the drag");

        tool_event(&mut app, ToolEvent::Up { x: to[0], y: to[1] }, held);
        let (id, fields) = {
            let open = app.framework.dialogs.open_dialogs();
            assert_eq!(open.len(), 1, "{what}: the size dialog opens");
            (open[0].id, open[0].fields.clone().unwrap())
        };
        assert_eq!([fields["width"].as_f64(), fields["height"].as_f64()], [Some(w), Some(h)], "{what}: the dialog");

        let ctx = app.ctx().clone();
        crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
        let layer = photocraft_doc::LayerId(app.ui.text_edit.as_ref().expect("OK starts the edit").layer);
        let text = super::text_layer(&app.session.active().unwrap().doc, layer).expect("a type layer");
        let TextShape::Box { width, height, .. } = text.shape else { panic!("{what}: a paragraph box was expected") };
        assert_eq!([text.transform.m[4], text.transform.m[5], f64::from(width), f64::from(height)], [x, y, w, h], "{what}: the box");
    }
}
