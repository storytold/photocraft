use super::*;
use egui::epaint::ColorMode;
use egui::{Pos2, RawInput, Rect, Shape, vec2};

#[derive(Debug, Default)]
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

/// The marks of document `idx`'s pane: its own slices, not the active document's (#23875).
fn marks_for(app: &mut PhotocraftApp, idx: usize) -> Marks {
    let ctx = app.ctx().clone();
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0));
    let view = app.ui.views[idx].clone();
    let mut output = ctx.run_ui(RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
        crate::canvas::canvas_view(app, ui, CanvasHost::main(idx), rect, view.clone(), true);
    });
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

/// #23875: with Slices on and documents tiled, each pane draws its own document's slices: the
/// pane whose document stored a slice shows that slice, not the active document's auto slice.
#[test]
fn each_tiled_pane_draws_its_own_documents_slices() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    app.run("slice.new", json!({"rect": [80, 80, 120, 80]})).unwrap();
    app.run("file.new", json!({"width": 200, "height": 150, "background": "white"})).unwrap();
    assert_eq!(app.session.active_index(), Some(1), "the second document is active");
    app.session.prefs.edit(|prefs| prefs.guides_grid_and_slices.slice_color = "#ff00ff".into());
    app.ui.tool = Tool::Move;
    app.ui.extras.rulers = false;
    app.ui.view.extras = true;
    app.ui.view.show.slices = true;
    app.sync_views();
    for (idx, centre) in [(0, [200.0, 150.0]), (1, [100.0, 75.0])] {
        let view = &mut app.ui.views[idx];
        view.zoom = 1.0;
        view.center = centre;
        view.clear_pending();
    }

    let first = marks_for(&mut app, 0);
    assert_eq!(first.numbers.len(), 1, "the first pane shows its stored slice's badge: {first:?}");
    assert_eq!(first.solid, 1, "the first pane shows its stored slice, not the active document's auto slice: {first:?}");
    assert_eq!(first.dashes, 0, "the first pane hides the auto slice behind its stored slice: {first:?}");

    let second = marks_for(&mut app, 1);
    assert_eq!(second.numbers, ["01"], "the active pane shows its own whole-canvas auto slice: {second:?}");
    assert!(second.dashes > 4 && second.solid == 0, "the active pane's auto slice is dashed: {second:?}");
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
