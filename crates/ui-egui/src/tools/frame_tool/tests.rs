use super::*;
use crate::canvas::{ToolEvent, tool_event};
use egui_kittest::kittest::Queryable;
use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::{Document, LayerId, Size};

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2]) {
    let m = egui::Modifiers::NONE;
    // The frame's handles take presses from the pass that drew them: the state a test set is shown first.
    crate::canvas::testing::frame(app);
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, m);
}

fn click(app: &mut PhotocraftApp, at: [f64; 2]) {
    let m = egui::Modifiers::NONE;
    crate::canvas::testing::frame(app);
    tool_event(app, ToolEvent::Down { x: at[0], y: at[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Up { x: at[0], y: at[1] }, m);
}

/// Two clicks at one point inside the double-click time.
fn double_click(app: &mut PhotocraftApp, at: [f64; 2]) {
    click(app, at);
    click(app, at);
}

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width":400,"height":300})).unwrap();
    app.sync_views();
    app.ui.extras.snap = false;
    app.ui.tool = Tool::Frame;
    app
}

/// A Frame-tool app over a document in `mode`, for the mode refusals (#13886).
fn app_with_mode(mode: ColorMode) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.add_document(Document::with_background("mode", Size::new(400, 300), mode, SampleType::U8, Color::rgb(0.5, 0.5, 0.5)), None);
    app.sync_views();
    app.ui.extras.snap = false;
    app.ui.tool = Tool::Frame;
    app
}

/// Bitmap and Indexed Color documents make no frame: a pointer drag leaves no layer, History
/// step, preview or alert. Removing the press gate must fail this even with the engine guard.
#[test]
fn bitmap_and_indexed_drags_make_no_frame_preview_or_alert() {
    for mode in [ColorMode::Bitmap, ColorMode::Indexed] {
        let mut app = app_with_mode(mode);
        let (layers, steps) = {
            let st = app.session.active().unwrap();
            (st.doc.layers.len(), st.history.past_len())
        };
        let m = egui::Modifiers::NONE;
        crate::canvas::testing::frame(&mut app);
        tool_event(&mut app, ToolEvent::Down { x: 20., y: 30., pressure: 1. }, m);
        tool_event(&mut app, ToolEvent::Move { x: 120., y: 110., pressure: 1. }, m);
        assert!(!app.canvas_tools.frame.busy(), "{mode:?}: no drawing gesture");
        assert!(app.frame_preview.is_none(), "{mode:?}: no preview");
        tool_event(&mut app, ToolEvent::Up { x: 120., y: 110. }, m);
        let st = app.session.active().unwrap();
        assert_eq!(st.doc.layers.len(), layers, "{mode:?}: no layer");
        assert_eq!(st.history.past_len(), steps, "{mode:?}: no History step");
        assert!(!app.ui.status_error, "{mode:?}: no alert: {}", app.ui.status);
    }
}

/// Adds a red raster layer under the next frame's drawn rect and makes it the active layer.
fn add_photo(app: &mut PhotocraftApp, w: i32, h: i32) -> LayerId {
    app.session
        .edit("Photo", |doc, active| {
            let mut l = Layer::raster("Photo", doc.pixel_format());
            l.surface_mut().unwrap().fill_rect(Rect::new(0, 0, w, h), &[1., 0., 0., 1.]);
            let id = l.id;
            doc.layers.push(l);
            *active = Some(id);
            Ok(id)
        })
        .unwrap()
}

/// The document area on the app's own context, for tests that need the canvas body.
fn harness(app: Box<PhotocraftApp>) -> egui_kittest::Harness<'static, Box<PhotocraftApp>> {
    let ctx = app.ctx().clone();
    let mut h = egui_kittest::Harness::builder()
        .with_context(ctx)
        .with_step_dt(1.0 / 60.0)
        .with_size(egui::vec2(1000., 700.))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::canvas::testing::document_area(app, ui), app);

    h.run_steps(4);
    h
}

fn screen_at(h: &egui_kittest::Harness<'_, Box<PhotocraftApp>>, x: f64, y: f64) -> Pos2 {
    crate::canvas::document_display::active_view(h.state()).unwrap().to_screen(KPoint::new(x, y))
}

fn press_drag(h: &mut egui_kittest::Harness<'_, Box<PhotocraftApp>>, from: Pos2, to: Pos2) {
    let mods = egui::Modifiers::NONE;
    h.event(egui::Event::PointerMoved(from));
    h.step();
    h.event(egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: mods });
    h.step();
    h.event(egui::Event::PointerMoved(from.lerp(to, 0.5)));
    h.step();
    h.event(egui::Event::PointerMoved(to));
    h.step();
    h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: mods });
    h.run_steps(3);
}

/// The live outline painted in the theme's ghost ink, including the closing edge.
fn ghost_outline(h: &egui_kittest::Harness<'_, Box<PhotocraftApp>>) -> Vec<Pos2> {
    let ghost = craft::ui::style::StyleCx::with_root(&h.ctx, |cx| cx.color(cx.tokens.color.overlay.ghost).egui());
    fn collect(shape: &egui::Shape, ghost: egui::Color32, paths: &mut Vec<egui::epaint::PathShape>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, ghost, paths)),
            egui::Shape::PaintChunk(chunk) => chunk.iter().for_each(|clipped| collect(&clipped.shape, ghost, paths)),
            egui::Shape::Path(path) if path.stroke.color == egui::epaint::ColorMode::Solid(ghost) => paths.push(path.clone()),
            _ => {}
        }
    }
    let mut paths = Vec::new();
    h.output().shapes.iter().for_each(|clipped| collect(&clipped.shape, ghost, &mut paths));
    assert_eq!(paths.len(), 1, "one live outline");
    let path = paths.pop().unwrap();
    let mut points = path.points;
    assert!(points.len() >= 3);
    if path.closed {
        points.push(points[0]);
    }
    assert!(points[0].distance(*points.last().unwrap()) < 0.01, "the outline is closed");
    points
}

/// The samples of both closed outlines lie on one another in screen space, allowing the two
/// flatteners' subpixel tolerance and a different starting point on the perimeter.
fn same_outline(a: &[Pos2], b: &[Pos2]) -> bool {
    let on_outline = |point: Pos2, outline: &[Pos2]| {
        outline.windows(2).any(|segment| {
            let edge = segment[1] - segment[0];
            let fraction = if edge.length_sq() > 0.0 { (point - segment[0]).dot(edge) / edge.length_sq() } else { 0.0 };
            point.distance(segment[0] + edge * fraction.clamp(0.0, 1.0)) < 0.6
        })
    };
    let follows = |a: &[Pos2], b: &[Pos2]| a.windows(2).all(|edge| on_outline(edge[0], b) && on_outline(edge[0].lerp(edge[1], 0.5), b));
    follows(a, b) && follows(b, a)
}

fn polygon_preview_matches_frame(sides: u32, star_ratio: f32, radius: f32, smooth: bool) {
    let mut app = app();
    app.ui.frame_tool.shape = "polygon".into();
    app.ui.frame_tool.sides = sides;
    app.ui.frame_tool.star_ratio = star_ratio;
    app.ui.frame_tool.radius = radius;
    app.ui.frame_tool.smooth_indents = smooth;
    let mut h = harness(app);
    let (from, to) = (screen_at(&h, 40., 60.), screen_at(&h, 240., 180.));
    let mods = egui::Modifiers::NONE;
    h.event(egui::Event::PointerMoved(from));
    h.step();
    h.event(egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: mods });
    h.step();
    h.event(egui::Event::PointerMoved(to));
    h.step();
    assert!(h.state().canvas_tools.frame.busy(), "the frame is still being dragged");
    let preview = ghost_outline(&h);
    let view = crate::canvas::document_display::active_view(h.state()).unwrap();

    h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: mods });
    h.run_steps(3);
    let frame = selected(h.state()).unwrap().frame.as_ref().unwrap();
    let outline = photocraft_vector::flatten::flatten_path(&frame.outline(), view.doc_len(0.25));
    assert_eq!(outline.len(), 1);
    assert!(outline[0].closed);
    let mut built: Vec<_> = outline[0].pts.iter().map(|&(x, y)| view.to_screen(KPoint::new(x, y))).collect();
    built.push(built[0]);
    assert!(same_outline(&preview, &built), "{sides} sides, {star_ratio}% star, radius {radius}, smooth {smooth}: preview differs from the built frame");
}

#[test]
fn polygon_drag_previews_the_outline_it_commits() {
    for (sides, radius) in [(3, 0.), (4, 0.), (5, 0.), (7, 8.), (100, 0.)] {
        polygon_preview_matches_frame(sides, 100., radius, false);
    }
}

#[test]
fn star_drag_previews_the_outline_it_commits() {
    for (sides, ratio, radius, smooth) in [(5, 50., 0., false), (3, 25., 0., false), (7, 80., 8., false), (9, 1., 0., false), (5, 50., 8., true)] {
        polygon_preview_matches_frame(sides, ratio, radius, smooth);
    }
}

/// A click that slips by up to 3 screen pixels makes no frame, whether it ends with a release or Escape; the limit
/// is the pointer's way on screen (#33942).
#[test]
fn a_slipped_click_makes_no_frame() {
    let cases = [
        (1.0, 1.0, false, [3., 3.], false),
        (1.0, 1.0, false, [5., 4.], true),
        // Long one way only.
        (1.0, 1.0, false, [20., 2.], true),
        // 3 screen pixels, whose box rounds to 2 document pixels (4 on screen), and 8.
        (2.0, 1.0, false, [1.5, 1.5], false),
        (4.0, 1.0, false, [2., 2.], true),
        // 3 and 3.5 screen pixels.
        (0.5, 1.0, false, [6., 6.], false),
        (0.5, 1.0, false, [7., 7.], false),
        // A scaled display: the limit is in its own pixels, not in points.
        (1.0, 2.0, false, [3., 3.], false),
        (1.0, 2.0, false, [5., 4.], true),
        // Document pixels shown twice as wide: 6 x 2 screen pixels.
        (1.0, 1.0, true, [3., 2.], true),
    ];
    for (zoom, ppp, wide, [w, h], makes) in cases {
        for escape in [false, true] {
            let mut app = app();
            crate::canvas::testing::shown(&mut app);
            app.canvas_tools.frames.as_mut().unwrap().pixels_per_point(ppp);
            if wide {
                app.ui.view.pixel_aspect = "anamorphic2To1".into();
                app.ui.view.pixel_aspect_correction = true;
            }
            crate::canvas::testing::shown(&mut app);
            let v = &mut app.ui.views[0];
            v.zoom = zoom;
            v.center = [200., 150.];
            v.clear_pending();
            let steps = app.session.active().unwrap().history.past_len();
            crate::canvas::testing::shown(&mut app);
            assert_eq!((app.current_zoom(), app.canvas_ppp()), (zoom, ppp));
            let m = egui::Modifiers::NONE;
            tool_event(&mut app, ToolEvent::Down { x: 200., y: 150., pressure: 1. }, m);
            tool_event(&mut app, ToolEvent::Move { x: 200. + w, y: 150. + h, pressure: 1. }, m);
            if escape {
                crate::canvas::testing::key(&mut app, egui::Key::Escape, m);
            } else {
                tool_event(&mut app, ToolEvent::Up { x: 200. + w, y: 150. + h }, m);
            }
            let frame = selected(&app).map(|l| l.frame.as_ref().unwrap().transform.m);
            assert_eq!(frame, makes.then_some([w, 0., 0., h, 200., 150.]), "{w} x {h} at {zoom}, display {ppp}, wide: {wide}, Escape: {escape}");
            assert_eq!(app.session.active().unwrap().history.past_len(), steps + usize::from(makes), "{w} x {h} at {zoom}, display {ppp}, wide: {wide}");
        }
    }
}

/// A view that scrolls under a nearly still pointer draws the frame on: it is no slipped click.
#[test]
fn a_view_scrolled_under_the_held_pointer_draws_a_frame() {
    let mut app = app();
    crate::canvas::testing::shown(&mut app);
    let m = egui::Modifiers::NONE;
    tool_event(&mut app, ToolEvent::Down { x: 200., y: 150., pressure: 1. }, m);
    tool_event(&mut app, ToolEvent::Move { x: 203., y: 153., pressure: 1. }, m);
    let v = &mut app.ui.views[0];
    v.center = [v.center[0] + 40., v.center[1] + 30.];
    v.clear_pending();
    crate::canvas::testing::shown(&mut app);
    // The document point now under the pointer, which has not moved on screen.
    tool_event(&mut app, ToolEvent::Up { x: 243., y: 183. }, m);
    let size = selected(&app).map(|l| l.frame.as_ref().unwrap().transform.m[0]);
    assert!(size.is_some_and(|w| w > 20.), "{size:?}");
}

/// Dragging the Frame-target box's bottom-right corner resizes the frame as one step and creates no layer.
#[test]
fn markers_survive_release_and_handles_resize_the_frame_without_creating_another() {
    let mut app = app();
    drag(&mut app, [20., 30.], [120., 110.]);
    let id = selected(&app).unwrap().id;
    let count = app.session.active().unwrap().doc.layer_count();
    let mut h = harness(app);
    let (from, to) = (screen_at(&h, 120., 110.), screen_at(&h, 145., 130.));
    press_drag(&mut h, from, to);
    let app = h.state_mut();
    assert_eq!(app.session.active().unwrap().doc.layer_count(), count, "resizing does not create another frame");
    assert_eq!(selected(app).unwrap().id, id);
    assert_eq!(selected(app).unwrap().frame.as_ref().unwrap().transform.m, [125., 0., 0., 100., 20., 30.]);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(selected(app).unwrap().frame.as_ref().unwrap().transform.m, [100., 0., 0., 80., 20., 30.]);
}

/// One click selects Both (or Frame on the border), a double click Content, another Both; a border drag
/// selects Frame; an image-only drag leaves the mask alone.
#[test]
fn frame_content_and_both_selection_follow_clicks_and_double_clicks() {
    let mut app = app();
    let source = add_photo(&mut app, 200, 200);
    drag(&mut app, [20., 30.], [120., 110.]);
    let frame = selected(&app).unwrap().id;
    let original = selected(&app).unwrap().frame.clone();
    // This click cycle starts at the frame thumbnail, independently of creation.
    select(&mut app, frame, Target::Frame);
    click(&mut app, [65., 65.]);
    assert_eq!(app.ui.frame_tool.target, Target::Both);
    assert_eq!(app.session.active().unwrap().active_layer, Some(frame));
    // Every further click at the same point inside the double-click time counts as a double click.
    click(&mut app, [65., 65.]);
    assert_eq!(app.ui.frame_tool.target, Target::Content);
    assert_eq!(app.session.active().unwrap().active_layer, Some(source));
    click(&mut app, [65., 65.]);
    assert_eq!(app.ui.frame_tool.target, Target::Both);
    assert_eq!(app.session.active().unwrap().active_layer, Some(frame));
    drag(&mut app, [50., 30.], [65., 40.]);
    assert_eq!(app.ui.frame_tool.target, Target::Frame);
    assert_ne!(selected(&app).unwrap().frame, original);
    let source_before = app.session.active().unwrap().doc.layer(source).unwrap().clone();
    double_click(&mut app, [70., 75.]);
    let f = selected(&app).unwrap().frame.clone();
    // A new press sequence, beyond the double-click distance of the clicks above.
    drag(&mut app, [100., 100.], [115., 110.]);
    assert!(!app.ui.frame_tool.auto_transform);
    assert!(app.ui.transform.is_none());
    assert_eq!(selected(&app).unwrap().frame, f, "image-only transform leaves the mask");
    assert_ne!(app.session.active().unwrap().doc.layer(source).unwrap(), &source_before);
}

#[test]
fn free_transform_on_the_frame_thumbnail_previews_and_commits_only_the_clip() {
    let mut app = app();
    let source = add_photo(&mut app, 200, 200);
    drag(&mut app, [20., 30.], [120., 110.]);
    let frame = selected(&app).unwrap().id;
    select(&mut app, frame, Target::Frame);
    let original = app.session.active().unwrap().doc.layer(source).unwrap().clone();
    let ctx = app.ctx().clone();
    let set_box = |app: &mut PhotocraftApp, to: KRect| {
        let t = app.ui.transform.as_mut().unwrap();
        let before = *t.session.state();
        let edit = EditEvent::set(Mixed::Same(before), BoxState::from_rect(to), Arc::from("Transform"), None);
        let _ = t.session.apply(TransformEdit::Box(edit), 0.0);
    };
    crate::transform_tool::begin(&mut app, &ctx).unwrap();
    assert!(frame_transform(app.ui.transform.as_ref().unwrap()));
    set_box(&mut app, KRect::new(40., 40., 90., 80.));
    let (shown, _) = crate::canvas::display_doc(&mut app, 0);
    assert_eq!(shown.layer(frame).unwrap().frame.as_ref().unwrap().bounds(), Rect::new(40, 40, 90, 80));
    assert_eq!(shown.layer(source).unwrap(), &original);
    assert_eq!(selected(&app).unwrap().frame.as_ref().unwrap().bounds(), Rect::new(20, 30, 120, 110));
    crate::transform_tool::commit(&mut app);
    assert!(app.ui.transform.is_none());
    assert_eq!(selected(&app).unwrap().frame.as_ref().unwrap().bounds(), Rect::new(40, 40, 90, 80));
    assert_eq!(app.session.active().unwrap().doc.layer(source).unwrap(), &original);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(selected(&app).unwrap().frame.as_ref().unwrap().bounds(), Rect::new(20, 30, 120, 110));
    crate::transform_tool::begin(&mut app, &ctx).unwrap();
    set_box(&mut app, KRect::new(50., 50., 100., 90.));
    crate::transform_tool::cancel(&mut app);
    assert_eq!(selected(&app).unwrap().frame.as_ref().unwrap().bounds(), Rect::new(20, 30, 120, 110));
}

/// Arrows move the Frame target's transform, the Content target's child, the Both target's layer; Shift is ten.
#[test]
fn frame_keyboard_nudges_change_only_the_selected_thumbnail() {
    let mut app = app();
    add_photo(&mut app, 200, 200);
    drag(&mut app, [20., 30.], [120., 110.]);
    let frame = selected(&app).unwrap().id;
    select(&mut app, frame, Target::Frame);
    let child = selected(&app).unwrap().children().unwrap()[0].clone();
    // A unit test cannot build a `ToolContext`, so the test calls the function `FramePass::key` runs.
    let shift = Mods { shift: true, ..Mods::default() };
    assert!(nudge(&mut app, 1., 0., Mods::default(), 0.0));
    assert!(nudge(&mut app, 0., 1., shift, 5.0));
    assert_eq!(selected(&app).unwrap().frame.as_ref().unwrap().bounds(), Rect::new(21, 40, 121, 120));
    assert_eq!(app.session.active().unwrap().doc.layer(child.id).unwrap(), &child);
    select(&mut app, frame, Target::Content);
    let f = selected(&app).unwrap().frame.clone();
    assert!(nudge(&mut app, 1., 0., Mods::default(), 10.0));
    assert_eq!(selected(&app).unwrap().frame, f);
    assert_ne!(app.session.active().unwrap().doc.layer(child.id).unwrap(), &child);
    assert!(!nudge(&mut app, 1., 0., Mods { alt: true, ..Mods::default() }, 11.0), "Alt arrows are not the tool's");
}

#[test]
fn placing_frame_content_updates_the_tool_target_and_undo_restores_the_frame() {
    let mut app = app();
    drag(&mut app, [20., 30.], [120., 110.]);
    let id = selected(&app).unwrap().id;
    let frame = selected(&app).unwrap().frame.clone();
    select(&mut app, id, Target::Frame);
    assert_eq!(target(&app, selected(&app).unwrap()), Target::Frame);

    let image = Document::with_background("Import", Size::new(60, 40), ColorMode::Rgb, SampleType::U8, Color::rgb(0.0, 0.0, 1.0));
    let png = photocraft_io::export(&image, "png", &Default::default()).unwrap().bytes;
    let placed = app.place_bytes("import.png", png, None).unwrap();
    assert_eq!(placed["frame"], id.0);
    assert_eq!(placed["scale"], 100.0);
    let bounds: [f64; 4] = serde_json::from_value(placed["bounds"].clone()).unwrap();
    assert!(bounds.into_iter().zip([40.0, 50.0, 100.0, 90.0]).all(|(got, expected)| (got - expected).abs() < 1e-9), "{bounds:?}");
    let child = LayerId(placed["layer"].as_u64().unwrap());
    assert_eq!(app.session.active().unwrap().active_layer, Some(child));
    assert_eq!(target(&app, selected(&app).unwrap()), Target::Content);

    let original_child = app.session.active().unwrap().doc.layer(child).unwrap().clone();
    assert!(nudge(&mut app, 1.0, 0.0, Mods::default(), 0.0));
    assert_eq!(selected(&app).unwrap().frame, frame);
    assert_ne!(app.session.active().unwrap().doc.layer(child).unwrap(), &original_child);
    app.run("edit.undo", json!({})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().active_layer, Some(id));
    assert!(selected(&app).unwrap().children().unwrap().is_empty());
    assert_eq!(target(&app, selected(&app).unwrap()), Target::Frame);

    app.run("edit.redo", json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().active_layer, Some(child));
    select(&mut app, id, Target::Both);
    assert_eq!(app.session.active().unwrap().active_layer, Some(id));
    assert_eq!(target(&app, selected(&app).unwrap()), Target::Both);
}

/// A frame under a hidden group is not found, and the canvas body builds no box for it.
#[test]
fn hidden_frame_ancestors_hide_placeholders_and_handles() {
    let mut app = app();
    drag(&mut app, [20., 30.], [120., 110.]);
    let id = selected(&app).unwrap().id;
    let mut h = harness(app);
    assert!(h.query_all_by_label("Frame").next().is_some(), "a visible selected frame shows its box");
    h.state_mut()
        .session
        .edit("Hide group", |doc, _| {
            let frame = doc.remove(id).unwrap();
            let mut parent = Layer::group("Hidden", vec![frame]);
            parent.visible = false;
            doc.layers.push(parent);
            Ok(())
        })
        .unwrap();
    h.run_steps(3);
    assert_eq!(frame_at(h.state(), [50., 50.]), None);
    assert!(h.query_all_by_label("Frame").next().is_none(), "no box for a hidden frame");
}

/// The bottom right handle of the image in `frame`: a press there opens its transform box.
fn image_corner(app: &PhotocraftApp, frame: LayerId) -> [f64; 2] {
    let corner = child_box(app, frame).expect("an image").quad[2];
    [corner.x, corner.y]
}

/// Esc during a frame's content drag ends its automatic transform: a Free Transform started
/// afterwards waits for Enter instead of committing on its first pointer release.
#[test]
fn cancelling_a_frame_content_drag_clears_its_auto_commit() {
    let mut app = app();
    add_photo(&mut app, 200, 200);
    drag(&mut app, [20., 30.], [120., 110.]);
    let frame = selected(&app).unwrap().id;
    select(&mut app, frame, Target::Frame);
    double_click(&mut app, [65., 65.]);
    let corner = image_corner(&app, frame);
    tool_event(&mut app, ToolEvent::Down { x: corner[0], y: corner[1], pressure: 1.0 }, egui::Modifiers::NONE);
    assert!(app.ui.frame_tool.auto_transform, "a content drag transforms automatically");
    crate::transform_tool::cancel(&mut app);
    assert!(app.ui.transform.is_none());
    assert!(!app.ui.frame_tool.auto_transform);
}

fn filtered_frame_content_drag() -> (egui_kittest::Harness<'static, Box<PhotocraftApp>>, Pos2) {
    use crate::dialogs::alerts::{AlertOnce, prompt_tagged};

    let mut app = app();
    let child = add_photo(&mut app, 200, 200);
    drag(&mut app, [20., 30.], [120., 110.]);
    let frame = selected(&app).unwrap().id;
    select(&mut app, frame, Target::Content);
    app.run("filter.blur.gaussianBlur", json!({"radius": 2.0})).unwrap();
    let st = app.session.active().unwrap();
    assert_eq!(st.active_layer, Some(child));
    assert!(photocraft_engine::transform_cmds::smart_filtered_among(&st.doc, &[child]));
    let [x, y] = image_corner(&app, frame);
    let mut h = harness(app);
    let (from, to) = (screen_at(&h, x, y), screen_at(&h, x + 25., y + 15.));
    let modifiers = egui::Modifiers::NONE;
    h.event(egui::Event::PointerMoved(from));
    h.step();
    h.event(egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers });
    h.step();
    h.event(egui::Event::PointerMoved(to));
    h.step();
    assert!(h.state().ui.transform.is_some() && h.state().ui.frame_tool.auto_transform);
    assert!(h.state().held_notice.is_some(), "the notice waits for the release commit");
    assert!(prompt_tagged::<AlertOnce>(h.state()).is_none(), "no notice interrupts the press");
    (h, to)
}

#[test]
fn filtered_frame_content_drag_commits_without_a_late_notice() {
    use crate::dialogs::alerts::{AlertOnce, prompt_tagged};

    let (mut h, to) = filtered_frame_content_drag();
    let before = h.state().session.active().unwrap().history.past_len();
    let mask = selected(h.state()).unwrap().frame.clone();
    h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(3);
    let app = h.state();
    assert!(app.ui.transform.is_none() && !app.ui.frame_tool.auto_transform);
    assert_eq!(app.session.active().unwrap().history.past_len(), before + 1, "the release commits exactly once");
    assert_eq!(selected(app).unwrap().frame, mask, "the Frame mask remains in place");
    assert!(app.held_notice.is_none());
    assert!(prompt_tagged::<AlertOnce>(app).is_none(), "there is no notice for a transform that already committed");
}

#[test]
fn refused_frame_content_commit_shows_the_deferred_notice() {
    use crate::dialogs::alerts::{AlertOnce, prompt_tagged};
    use craft::behavior::geometry::BoxState;
    use craft::behavior::{EditEvent, GestureId, Mixed};
    use craft::draw::ui::transform::TransformEdit;

    let (mut h, to) = filtered_frame_content_drag();
    let app = h.state_mut();
    let steps = app.session.active().unwrap().history.past_len();
    let transform = app.ui.transform.as_mut().unwrap();
    let before = *transform.session.state();
    let collapsed = BoxState::new([before.pivot; 4], before.pivot);
    transform.edit_box(|state| *state = collapsed);
    let release = TransformEdit::Box(EditEvent::commit(GestureId::new(1), Mixed::Same(before), collapsed));
    assert!(crate::transform_tool::auto_commit(app, &[release]));
    assert!(app.ui.transform.is_some() && !app.ui.frame_tool.auto_transform, "the refused box stays open");
    assert_eq!(app.session.active().unwrap().history.past_len(), steps);
    assert!(app.held_notice.is_some());

    h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(3);
    assert!(h.state().ui.transform.is_some());
    assert!(prompt_tagged::<AlertOnce>(h.state()).is_some(), "the open box still needs an explicit commit");
    let app = h.state();
    let shown = app.framework.dialogs.get::<craft::ui::dialog::StandardPrompt>().unwrap().shown_message(app.framework.host());
    assert_eq!(shown, crate::transform_tool::SMART_FILTERS_KEPT, "this preview still shows the filters, so the notice does not say they are off");
}

#[test]
fn filled_frame_closing_border_selects_frame() {
    let mut app = app();
    add_photo(&mut app, 200, 200);
    drag(&mut app, [20., 30.], [120., 110.]);
    let frame = selected(&app).unwrap().id;
    select(&mut app, frame, Target::Frame);
    double_click(&mut app, [65., 65.]);
    tool_event(&mut app, ToolEvent::Down { x: 20., y: 50., pressure: 1. }, egui::Modifiers::NONE);
    assert_eq!(app.ui.frame_tool.target, Target::Frame);
    // The tool's reference is `app.canvas_tools`, which the pass hands back after the event.
    assert!(app.canvas_tools.frame.busy());
}

#[test]
fn overhanging_content_handles_start_transform_and_cancel() {
    let mut app = app();
    add_photo(&mut app, 200, 100);
    drag(&mut app, [20., 30.], [120., 110.]);
    let frame = selected(&app).unwrap().id;
    select(&mut app, frame, Target::Frame);
    double_click(&mut app, [65., 65.]);
    let st = app.session.active().unwrap();
    let frame = selected(&app).unwrap();
    let child = frame.children().unwrap().first().unwrap();
    let b = photocraft_engine::transform_cmds::transform_frame(&st.doc, child);
    assert!(b.x0 < 20, "image must overhang the frame: {b:?}");
    let entries = st.history.entries();
    for (x, y) in [(f64::from(b.x0), f64::from(b.y0)), (f64::from(b.x0), f64::from(b.y0 + b.y1) / 2.)] {
        crate::canvas::testing::frame(&mut app);
        tool_event(&mut app, ToolEvent::Down { x, y, pressure: 1. }, egui::Modifiers::NONE);
        // The transform box begins its edit when the drag starts, not at the press.
        tool_event(&mut app, ToolEvent::Move { x: x - 15., y: y - 15., pressure: 1. }, egui::Modifiers::NONE);
        assert!(app.ui.transform.is_some());
        assert!(app.ui.frame_tool.auto_transform);
        crate::transform_tool::cancel(&mut app);
        assert!(app.ui.transform.is_none());
        tool_event(&mut app, ToolEvent::Up { x: x - 15., y: y - 15. }, egui::Modifiers::NONE);
    }
    assert_eq!(app.session.active().unwrap().history.entries(), entries);
}

/// #14291: of two custom shapes named "TriS", a custom frame takes the outline of the one the picker chose.
#[test]
fn a_custom_frame_takes_the_chosen_shape_of_a_shared_name() {
    let mut app = app();
    for knots in [json!([[10, 10], [90, 10], [50, 80]]), json!([[100, 100], [200, 100], [200, 200], [100, 200]])] {
        app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
        app.run("edit.defineCustomShape", json!({"name": "TriS"})).unwrap();
    }
    let groups = photocraft_engine::presets::shapes::all_groups(&app.session);
    let keys = crate::panels::preset_browser::shape_keys(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session)).pop().unwrap();
    app.ui.frame_tool.shape = "custom".into();
    for (key, knots) in keys.into_iter().zip([3, 4]) {
        app.ui.presets_ui.custom_shape = key;
        let p = shape_params(&app, [0, 0, 100, 100]);
        let path = &p["path"]["subpaths"][0]["knots"];
        assert_eq!(path.as_array().map(Vec::len), Some(knots), "{p}");
    }
}

/// #13864 + #13883: draw through the real canvas, then hover the new frame's handle.
#[test]
fn drawn_filled_and_empty_frames_keep_their_target_and_current_main_hover_cursor() {
    for filled in [true, false] {
        let mut app = app();
        let photo = filled.then(|| add_photo(&mut app, 200, 200));
        let mut h = harness(app);
        let (from, to) = (screen_at(&h, 20., 30.), screen_at(&h, 120., 110.));
        press_drag(&mut h, from, to);
        let frame = selected(h.state()).unwrap().id;
        let expected_target = if filled { Target::Content } else { Target::Frame };
        let expected_active = photo.unwrap_or(frame);
        assert_eq!(h.state().ui.frame_tool.target, expected_target);
        assert_eq!(h.state().session.active().unwrap().active_layer, Some(expected_active));
        assert_eq!(h.state().session.active().unwrap().selected_layers(), vec![expected_active]);
        let corner = screen_at(&h, 120., 110.);
        h.event(egui::Event::PointerMoved(corner));
        h.run_steps(3);
        assert_eq!(h.state().ui.frame_tool.target, expected_target, "hover preserves the creation target");
        assert_eq!(h.state().session.active().unwrap().active_layer, Some(expected_active));
        assert_eq!(
            h.output().platform_output.cursor_icon,
            if filled { egui::CursorIcon::Default } else { egui::CursorIcon::ResizeNwSe },
            "filled={filled}: the actual canvas output at the frame corner"
        );
        if filled {
            assert_eq!(selected(h.state()).unwrap().children().unwrap()[0].id, photo.unwrap());
        } else {
            assert!(selected(h.state()).unwrap().children().unwrap().is_empty());
            let count = h.state().session.active().unwrap().doc.layer_count();
            let resized_corner = screen_at(&h, 145., 130.);
            press_drag(&mut h, corner, resized_corner);
            assert_eq!(selected(h.state()).unwrap().id, frame);
            assert_eq!(h.state().session.active().unwrap().doc.layer_count(), count);
            let transform = selected(h.state()).unwrap().frame.as_ref().unwrap().transform.m;
            assert_eq!(transform, [125., 0., 0., 100., 20., 30.]);
            assert_eq!(h.state().ui.frame_tool.target, Target::Frame, "the frame handles remain functional");
        }
    }
}

#[path = "channel_merge_tests.rs"]
mod channel_merge_tests;
