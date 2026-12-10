use super::*;
use egui::epaint::ColorMode;
use egui::{Pos2, RawInput, Rect, Shape, vec2};

#[derive(Default)]
struct Marks {
    numbers: Vec<String>,
    dashes: usize,
    solid: usize,
}

fn marks(app: &mut PhotocraftApp) -> Marks {
    let ctx = app.ctx().clone();
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0));
    let view = app.ui.views[0].clone();
    let mut output = ctx.run_ui(RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
        crate::canvas::canvas_view(app, ui, CanvasHost::main(0), rect, view.clone(), true);
    });
    // This fixture inspects paint shapes without rendering their textures.
    output.textures_delta.clear();
    let mut marks = Marks::default();
    let mut shapes: Vec<_> = output.shapes.iter().map(|item| &item.shape).collect();
    while let Some(shape) = shapes.pop() {
        match shape {
            Shape::Vec(children) => shapes.extend(children),
            Shape::PaintChunk(children) => shapes.extend(children.iter().map(|item| &item.shape)),
            Shape::Text(text) if text.galley.text().len() == 2 && text.galley.text().bytes().all(|c| c.is_ascii_digit()) => {
                marks.numbers.push(text.galley.text().to_owned());
            }
            Shape::Path(path) if matches!(&path.stroke.color, ColorMode::Solid(c) if c.r() > 0 && c.r() == c.b() && c.g() == 0) => {
                if path.closed {
                    marks.solid += 1;
                } else {
                    marks.dashes += 1;
                }
            }
            _ => {}
        }
    }
    marks
}

#[test]
fn show_slices_draws_the_whole_canvas_auto_slice_when_no_slices_exist() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    app.session.prefs.edit(|prefs| prefs.guides_grid_and_slices.slice_color = "#ff00ff".into());
    app.ui.tool = Tool::Move;
    app.ui.extras.rulers = false;
    app.ui.view.extras = true;
    app.ui.view.show.slices = false;
    app.sync_views();
    let view = &mut app.ui.views[0];
    view.zoom = 1.0;
    view.center = [200.0, 150.0];
    view.clear_pending();
    let ctx = app.ctx().clone();

    let hidden = marks(&mut app);
    assert!(hidden.numbers.is_empty() && hidden.dashes == 0);

    crate::menus::invoke(&mut app, &ctx, "view.show.slices", json!({"on": true})).unwrap();
    let shown = marks(&mut app);
    assert_eq!(shown.numbers, ["01"]);
    assert!(shown.dashes > 4 && shown.solid == 0, "the slice uses a dashed border in the preferred color");
    assert!(app.session.active().unwrap().doc.slices.is_empty(), "the view must not create a stored slice");

    crate::menus::invoke(&mut app, &ctx, "view.extras", json!({"on": false})).unwrap();
    let extras_off = marks(&mut app);
    assert!(extras_off.numbers.is_empty() && extras_off.dashes == 0);

    crate::menus::invoke(&mut app, &ctx, "view.extras", json!({"on": true})).unwrap();
    app.run("slice.new", json!({"rect": [80, 80, 120, 80]})).unwrap();
    let stored = marks(&mut app);
    assert_eq!(stored.numbers.len(), 1, "only the stored slice has a badge with the Move tool");
    assert_eq!(stored.solid, 1);
    assert_eq!(stored.dashes, 0);
}
