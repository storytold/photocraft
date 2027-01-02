use super::*;
use egui::epaint::ColorMode;
use egui::{Pos2, RawInput, Rect, Shape, vec2};

#[derive(Default)]
struct Marks {
    numbers: Vec<String>,
    dashes: usize,
    solid: usize,
    /// Filled shapes in the slice colour: a stored slice's dotted border and badge.
    dots: usize,
}

fn marks(app: &mut PhotocraftApp) -> Marks {
    marks_of(app, 0)
}

#[test]
fn hidden_slice_marks_return_after_drawing_a_slice() {
    use crate::canvas::{ToolEvent, tool_event};
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("slice.new", json!({"rect": [40, 40, 80, 50]})).unwrap();
    app.session.prefs.edit(|prefs| prefs.guides_grid_and_slices.slice_color = "#ff00ff".into());
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].center = [200.0, 150.0];
    app.ui.views[0].clear_pending();
    app.ui.panels.context_task_bar = false;
    app.ui.view.extras = true;
    app.ui.view.show.slices = false;
    for tool in [Tool::Move, Tool::Slice, Tool::SliceSelect] {
        app.ui.tool = tool;
        let hidden = marks(&mut app);
        assert!(hidden.numbers.is_empty() && hidden.dashes == 0 && hidden.dots == 0 && hidden.solid == 0, "{tool:?}");
    }

    let m = egui::Modifiers::NONE;
    let first = app.session.active().unwrap().doc.slices.list[0].id;
    crate::canvas::testing::click(&mut app, [80.0, 65.0], m);
    assert_eq!(app.ui.slices.selected, Some(number_of(&app, first).unwrap()), "Slice Select still picks the hidden slice");
    assert_eq!(crate::view_cmds::checked(&app, "view.show.slices"), Some(false));

    app.ui.tool = Tool::Slice;
    tool_event(&mut app, ToolEvent::Down { x: 180.0, y: 130.0, pressure: 1.0 }, m);
    tool_event(&mut app, ToolEvent::Move { x: 220.0, y: 160.0, pressure: 1.0 }, m);
    tool_event(&mut app, ToolEvent::Up { x: 260.0, y: 190.0 }, m);
    assert_eq!(app.session.active().unwrap().doc.slices.list.len(), 2);
    assert_eq!(crate::view_cmds::checked(&app, "view.show.slices"), Some(true));
    let shown = marks(&mut app);
    assert!(shown.dots > 0);
    for slice in &app.session.active().unwrap().doc.slices.list {
        let number = number_of(&app, slice.id).unwrap();
        assert!(shown.numbers.contains(&format!("{number:02}")), "the badge for slice {number} returns");
    }
}

/// The slice marks drawn on document `idx`'s canvas.
fn marks_of(app: &mut PhotocraftApp, idx: usize) -> Marks {
    let ctx = app.ctx().clone();
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0));
    let view = app.ui.views[idx].clone();
    let focused = app.session.active_index() == Some(idx);
    let mut output = ctx.run_ui(RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
        crate::canvas::canvas_view(app, ui, CanvasHost::main(idx), rect, view.clone(), focused);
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
            Shape::Rect(rect) if rect.fill.r() > 0 && rect.fill.r() == rect.fill.b() && rect.fill.g() == 0 => marks.dots += 1,
            Shape::Mesh(mesh) if mesh.vertices.iter().any(|v| v.color.r() > 0 && v.color.r() == v.color.b() && v.color.g() == 0) => marks.dots += 4,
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
    // A stored slice's border is dotted, and its selected frame is drawn in the inverse colour.
    assert!(stored.dots > 4 && stored.solid == 0 && stored.dashes == 0, "the stored slice has a dotted border: {} dots", stored.dots);
}

/// Each canvas shows its own document's slices: a document tiled beside the active one keeps its
/// stored slice, without the active document's whole-canvas automatic slice.
#[test]
fn show_slices_draws_each_documents_own_slices() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let ctx = app.ctx().clone();
    // Show › Slices is kept per document and starts off in a new one (#18534, later): turn it on in each.
    let show_slices = |app: &mut PhotocraftApp| {
        app.sync_views();
        if !crate::view_cmds::checked(app, "view.show.slices").unwrap_or(false) {
            crate::menus::invoke(app, &ctx, "view.show.slices", json!({})).unwrap();
        }
    };
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white", "name": "sliced"})).unwrap();
    app.run("slice.new", json!({"rect": [80, 80, 120, 80]})).unwrap();
    show_slices(&mut app);
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white", "name": "plain"})).unwrap();
    show_slices(&mut app);
    app.session.prefs.edit(|prefs| prefs.guides_grid_and_slices.slice_color = "#ff00ff".into());
    app.ui.tool = Tool::Move;
    app.ui.extras.rulers = false;
    app.ui.view.extras = true;
    app.ui.view.show.slices = true;
    app.sync_views();
    assert_eq!(app.session.active_index(), Some(1));
    for view in &mut app.ui.views {
        view.zoom = 1.0;
        view.center = [200.0, 150.0];
        view.clear_pending();
    }

    let active = marks_of(&mut app, 1);
    assert_eq!(active.numbers, ["01"]);
    assert!(active.dashes > 4 && active.solid == 0, "the active document shows its automatic slice");

    let other = marks_of(&mut app, 0);
    assert_eq!(other.numbers.len(), 1, "the other document shows only its stored slice's badge");
    assert!(other.dots > 4 && other.solid == 0, "the other document shows its own stored slice, dotted: {} dots", other.dots);
    assert_eq!(other.dashes, 0, "the other document shows no automatic slice");
}
