//! #13335: Rectangle press modifiers choose path operations; live geometry still follows drag modifiers.
//! #25591: press additions use Rectangle Tool; options-bar additions keep Add Shape.

use craft::behavior::{PointerButton, kurbo::Rect};
use craft::draw::{
    geometry::shape::ShapeGeometry,
    ui::{ShapeKind, VectorMode},
};
use craft::keymap::Mods;
use craft::ui::runtime::windows::{Released, WindowHost};
use egui::Modifiers;
use photocraft_doc::{
    LayerContent, ShapeLayer,
    vector::{PathOp, Subpath},
};
use serde_json::json;

use crate::{
    PhotocraftApp,
    canvas::{ToolEvent, testing, tool_event},
    state::Tool,
};

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.sync_views();
    app.ui.extras.snap = false;
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].center = [400.0, 300.0];
    app.ui.views[0].clear_pending();
    // The shape's contextual task bar (#29033) would take presses meant for the canvas.
    app.ui.panels.context_task_bar = false;
    app.ui.tool = Tool::Rectangle;
    drag(&mut app, [400.0, 300.0], [600.0, 400.0], Modifiers::NONE, Modifiers::NONE);
    assert_eq!(active(&app).0, "Rectangle 1");
    app
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], press: Modifiers, rest: Modifiers) {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, press);
    tool_event(app, ToolEvent::Move { x: (from[0] + to[0]) / 2.0, y: (from[1] + to[1]) / 2.0, pressure: 1.0 }, rest);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, rest);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, rest);
}

fn active(app: &PhotocraftApp) -> (String, ShapeLayer) {
    let state = app.session.active().unwrap();
    let layer = state.doc.layer(state.active_layer.unwrap()).unwrap();
    let LayerContent::Shape(shape) = &layer.content else { panic!("active layer is not a shape") };
    (layer.name.clone(), shape.clone())
}

fn counts(app: &PhotocraftApp) -> (usize, usize) {
    let state = app.session.active().unwrap();
    (state.doc.layer_count(), state.history.past_len())
}

fn bounds(sub: &Subpath) -> [f64; 4] {
    sub.knots.iter().fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |b, k| {
        [b[0].min(k.anchor.x), b[1].min(k.anchor.y), b[2].max(k.anchor.x), b[3].max(k.anchor.y)]
    })
}

fn assert_box(got: [f64; 4], expected: [f64; 4]) {
    assert!(got.into_iter().zip(expected).all(|(g, e)| (g - e).abs() < 0.01), "{got:?} != {expected:?}");
}

fn alpha(app: &PhotocraftApp, x: i32, y: i32) -> f32 {
    active(app).1.cache.unwrap().pixel(x, y).last().copied().unwrap()
}

fn operation(press: Modifiers, op: PathOp, from: [f64; 2], to: [f64; 2], expected: [f64; 4]) -> Box<PhotocraftApp> {
    let mut app = app();
    let (layers, history) = counts(&app);
    let foreground = app.session.tools.foreground;
    let journal_start = app.session.journal.len();
    let initial = active(&app).1.path;
    let envelope = testing::view(&app).unwrap();
    let screen_points = [testing::to_screen(&app, from), testing::to_screen(&app, to)];
    assert!(screen_points.iter().all(|point| envelope.rect.contains(*point)), "gesture stays on the canvas: {screen_points:?}");
    // Cached bounds are optional at this fixture boundary. Check them when the framework
    // supplies them; the actual command below proves where the press landed.
    if let Some(bar) = crate::shape_task_bar::shown_rect(&app, app.ctx()) {
        let bar = egui::Rect::from_min_max(egui::pos2(bar[0], bar[1]), egui::pos2(bar[2], bar[3]));
        assert!(screen_points.iter().all(|point| !bar.contains(*point)), "canvas gesture must avoid the real task bar: {screen_points:?}, {bar:?}");
    }
    drag(&mut app, from, to, press, press);
    let commands = app.session.journal.get(journal_start..).unwrap();
    assert_eq!(
        commands.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(),
        ["shape.create"],
        "the actual gesture must create a component, not edit a task-bar field: {commands:?}"
    );
    assert_eq!(counts(&app), (layers, history + 1));
    let (name, shape) = active(&app);
    assert_eq!(name, "Rectangle 1");
    assert_eq!(
        shape.path.subpaths.len(),
        2,
        "press={press:?} latched={:?} from={from:?} to={to:?} screen={screen_points:?} observed={:?} view={envelope:?} initial={initial:?} final={:?} history={:?} commands={:?} status={:?}",
        app.canvas_tools.vector.press_mods,
        app.ctx().input(|input| input.pointer.latest_pos()),
        shape.path,
        app.session.active().unwrap().history.undo_label(),
        app.session.journal.get(journal_start..),
        (app.ui.status_error, &app.ui.status)
    );
    assert_eq!(shape.path.subpaths[1].op, op);
    assert_box(bounds(&shape.path.subpaths[1]), expected);
    assert_eq!(app.session.tools.foreground, foreground, "Alt must not sample the foreground with a shape active");
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Rectangle Tool"));
    app
}

#[test]
fn shift_press_combines_rectangle_into_active_shape_in_one_step() {
    // A disjoint square above the original shape: the original lower drag crossed its floating stroke control.
    let app = operation(Modifiers::SHIFT, PathOp::Combine, [450.0, 100.0], [550.0, 200.0], [450.0, 100.0, 550.0, 200.0]);
    assert_eq!(alpha(&app, 500, 150), 1.0);
    assert_eq!(alpha(&app, 575, 375), 1.0);
}

#[test]
fn press_addition_keeps_the_layers_align_edges_instead_of_the_tool_default() {
    let aligned = false;
    let mut app = app();
    let target = app.session.active().unwrap().active_layer.unwrap();
    app.run("shape.edit", json!({"layer": target.0, "useAlignedRendering": aligned})).unwrap();
    assert_eq!(active(&app).1.use_aligned_rendering, aligned);
    app.ui.tool_options.align_edges = !aligned;
    let (layers, history) = counts(&app);

    drag(&mut app, [450.0, 100.0], [550.0, 200.0], Modifiers::SHIFT, Modifiers::SHIFT);

    let shape = active(&app).1;
    assert_eq!(counts(&app), (layers, history + 1));
    assert_eq!(shape.path.subpaths.len(), 2);
    assert_eq!(shape.path.subpaths[1].op, PathOp::Combine);
    assert_eq!(shape.use_aligned_rendering, aligned, "a press addition keeps the layer's Align Edges");

    app.ui.tool_options.shape_path_op = "exclude".into();
    drag(&mut app, [450.0, 450.0], [550.0, 550.0], Modifiers::NONE, Modifiers::NONE);
    let shape = active(&app).1;
    assert_eq!(shape.path.subpaths.len(), 3);
    assert_eq!(shape.path.subpaths[2].op, PathOp::Exclude);
    assert_eq!(shape.use_aligned_rendering, !aligned, "options-bar additions retain their current behavior");
}

#[test]
fn late_modifiers_keep_new_layer_and_live_shape_constraints() {
    let (rest, expected) = (Modifiers::SHIFT | Modifiers::ALT, [370.0, 170.0, 530.0, 330.0]);
    let mut app = app();
    let before = active(&app).1.path;
    let (layers, history) = counts(&app);
    drag(&mut app, [450.0, 250.0], [550.0, 330.0], Modifiers::NONE, rest);
    assert_eq!(counts(&app), (layers + 1, history + 1));
    let (name, shape) = active(&app);
    assert_eq!(name, "Rectangle 2");
    assert_eq!(shape.path.subpaths.len(), 1);
    assert!(shape.live.is_some(), "a new rectangle retains its live geometry");
    assert_box(bounds(&shape.path.subpaths[0]), expected);
    let state = app.session.active().unwrap();
    let original = state.doc.layers.iter().find(|layer| layer.name == "Rectangle 1").unwrap();
    let LayerContent::Shape(original) = &original.content else { panic!("original shape") };
    assert_eq!(original.path, before);
}

/// WindowHost serializes queued control inputs one pass per event; the press snapshot survives later modifier release.
#[test]
fn queued_window_host_events_keep_the_press_operation() {
    let (press, op) = (Mods { shift: true, alt: true, ..Mods::NONE }, PathOp::Intersect);
    let mut app = app();
    testing::shown(&mut app);
    let (layers, history) = counts(&app);
    let from = testing::to_screen(&app, [450.0, 250.0]);
    let to = testing::to_screen(&app, [550.0, 350.0]);
    let host = WindowHost::of(app.ctx());
    host.inject_click(egui::ViewportId::ROOT, from, PointerButton::Primary, 1, press, true);
    host.inject_move(egui::ViewportId::ROOT, to, press, 0.0);
    host.inject_move(egui::ViewportId::ROOT, to, Mods::NONE, 0.0);
    host.inject_release(egui::ViewportId::ROOT, Some(to), Released::Button(PointerButton::Primary));
    for _ in 0..32 {
        testing::shown(&mut app);
        if host.injected_idle() {
            break;
        }
    }
    assert!(host.injected_idle(), "queued control inputs delivered");
    assert_eq!(counts(&app), (layers, history + 1));
    assert_eq!(active(&app).1.path.subpaths[1].op, op);
}

#[test]
fn shift_without_active_shape_still_makes_a_square() {
    let mut app = app();
    app.run("layer.new.layer", json!({})).unwrap();
    let (layers, history) = counts(&app);
    drag(&mut app, [100.0, 100.0], [200.0, 180.0], Modifiers::SHIFT, Modifiers::SHIFT);
    assert_eq!(counts(&app), (layers + 1, history + 1));
    let shape = active(&app).1;
    assert_eq!(shape.path.subpaths.len(), 1);
    assert_box(bounds(&shape.path.subpaths[0]), [100.0, 100.0, 180.0, 180.0]);
}

#[test]
fn operation_override_is_per_drag_and_undo_redo_restore_the_component() {
    let mut app = app();
    app.ui.tool_options.shape_path_op = "exclude".into();
    drag(&mut app, [450.0, 250.0], [550.0, 350.0], Modifiers::ALT, Modifiers::NONE);
    assert_eq!(active(&app).1.path.subpaths[1].op, PathOp::Subtract, "press wins even when released during the drag");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(active(&app).1.path.subpaths.len(), 1);
    app.run("edit.redo", json!({})).unwrap();
    assert_eq!(active(&app).1.path.subpaths[1].op, PathOp::Subtract);
    drag(&mut app, [450.0, 450.0], [550.0, 550.0], Modifiers::NONE, Modifiers::NONE);
    assert_eq!(active(&app).1.path.subpaths[2].op, PathOp::Exclude, "next plain drag returns to the options bar");
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Add Shape"));
}

/// The rule is one per kind (`press_path_op`, `ellipse_press_op`, `triangle_press_op`), so every kind is asked:
/// ⌘ or Ctrl at the press, two selected shape layers, a pixel layer, Pixels mode and Path mode are not measured, nor is
/// the Star.
#[test]
fn unmeasured_presses_keep_the_options_bar_rule_for_every_shape() {
    let rect = Rect::new(450.0, 250.0, 550.0, 350.0);
    let mut app = app();
    let layer = app.session.active().unwrap().active_layer.unwrap().0;
    let shift = Mods { shift: true, ..Mods::NONE };
    let new_layer = |app: &mut PhotocraftApp, kind, geometry: &ShapeGeometry, press, what: &str| {
        let layers = counts(app).0;
        super::shapes::finish_drag_pressed(app, kind, geometry, Mods::NONE, press);
        assert_eq!(counts(app).0, layers + 1, "{kind:?}: {what}");
    };
    let kinds = [
        (ShapeKind::Rectangle, ShapeGeometry::Rect { rect, radii: [0.0; 4] }),
        (ShapeKind::Ellipse, ShapeGeometry::Ellipse { rect }),
        (ShapeKind::Triangle, ShapeGeometry::Triangle { rect, corner_radius: 0.0 }),
        (ShapeKind::Polygon, ShapeGeometry::Polygon { rect, sides: 5, star_ratio: 1.0 }),
    ];
    for (kind, geometry) in &kinds {
        new_layer(&mut app, *kind, geometry, Mods { cmd: true, ..shift }, "the command key");
        new_layer(&mut app, *kind, geometry, Mods { ctrl: true, alt: true, ..Mods::NONE }, "the Control key");
        // The layer the last press made and the first one.
        app.run("layer.select", json!({"layer": layer, "mode": "add"})).unwrap();
        assert_eq!(app.session.active().unwrap().selected_layers().len(), 2);
        new_layer(&mut app, *kind, geometry, shift, "two shape layers selected");
        app.run("layer.new.layer", json!({})).unwrap();
        new_layer(&mut app, *kind, geometry, shift, "a pixel layer active");
    }
    let star = ShapeGeometry::Polygon { rect, sides: 5, star_ratio: 0.5 };
    new_layer(&mut app, ShapeKind::Star, &star, shift, "not measured");

    // Pixels mode, with one shape layer active: a press adds with the options bar's operation.
    app.run("layer.select", json!({"layer": layer})).unwrap();
    app.ui.tool_options.shape_mode = VectorMode::Pixels;
    app.ui.tool_options.shape_path_op = "exclude".into();
    for (kind, geometry) in &kinds {
        let (layers, components) = (counts(&app).0, active(&app).1.path.subpaths.len());
        super::shapes::finish_drag_pressed(&mut app, *kind, geometry, Mods::NONE, shift);
        assert_eq!(active(&app).1.path.subpaths.len(), components + 1, "{kind:?} in Pixels mode");
        assert_eq!(counts(&app).0, layers, "{kind:?} in Pixels mode");
        assert_eq!(active(&app).1.path.subpaths.last().map(|s| s.op), Some(PathOp::Exclude), "{kind:?} in Pixels mode");
    }

    // Path mode: the first component of a Work Path always combines, the later ones take the options bar's operation.
    app.ui.tool_options.shape_mode = VectorMode::Path;
    app.ui.tool_options.shape_path_op = "exclude".into();
    super::shapes::finish_drag_pressed(&mut app, ShapeKind::Rectangle, &kinds[0].1, Mods::NONE, Mods::NONE);
    // Shift alone is measured for the Ellipse in Path mode (#33961), so it presses Shift+Alt, which is not.
    for (kind, geometry) in &kinds {
        let press = if *kind == ShapeKind::Ellipse { Mods { alt: true, ..shift } } else { shift };
        super::shapes::finish_drag_pressed(&mut app, *kind, geometry, Mods::NONE, press);
        let work = app.session.active().unwrap().doc.work_path.clone().unwrap();
        assert_eq!(work.subpaths.last().map(|s| s.op), Some(PathOp::Exclude), "{kind:?} in Path mode");
    }
    assert_eq!(app.session.active().unwrap().doc.work_path.as_ref().unwrap().subpaths.len(), 5);
}

/// One native OS envelope, followed only by the framework's bounded deferred-delivery frames.
/// Observe every UI pass so an egui rerun cannot hide the actual tool's earlier phase.
fn raw_rectangle_batch(app: &mut PhotocraftApp, pressed: Modifiers) -> Vec<String> {
    use craft::behavior::GesturePhase;
    use craft::ui::testing::Frames;

    fn frame(app: &mut PhotocraftApp, frames: &mut Frames, events: Vec<egui::Event>, phases: &mut Vec<GesturePhase>, trace: &mut Vec<String>) {
        let ctx = app.ctx().clone();
        app.canvas_tools.last_response = None;
        app.framework_before_input(&ctx);
        frames.frame_without_input(events, |ui| {
            crate::shortcut_dispatch::record_view_commands(app);
            crate::shortcuts::handle(app, &ui.ctx().clone());
            egui::CentralPanel::default().show(ui, |ui| testing::document_area(app, ui));
            let phase = app.canvas_tools.last_response.as_ref().and_then(|response| response.gesture);
            if let Some(phase) = phase {
                phases.push(phase);
            }
            let pointer = craft::ui::runtime::pointer::frame(ui.ctx());
            trace.push(format!(
                "press={:?} press_mods={:?} release={:?} host={phase:?} latched={:?} preview={} counts={:?}",
                pointer.press,
                pointer.press_mods,
                pointer.release,
                app.canvas_tools.vector.press_mods,
                super::host::shape_preview(app).is_some(),
                counts(app)
            ));
            crate::dialogs::run(app, ui);
            crate::shortcuts::escape_keys(app, &ui.ctx().clone());
        });
    }

    testing::modifiers(app, Modifiers::NONE);
    testing::shown(app);
    let view = testing::view(app).unwrap();
    let (from, to) = (testing::to_screen(app, [450.0, 250.0]), testing::to_screen(app, [550.0, 350.0]));
    assert!(view.rect.contains(from) && view.rect.contains(to), "native points must reach the visible canvas");
    let mut frames = app.canvas_tools.frames.take().expect("existing native canvas fixture");
    let mut phases = Vec::new();
    let mut trace = Vec::new();
    // Keep all four original raw events in ONE frame. Release modifiers are none, so only the press snapshot can choose the operation.
    frame(
        app,
        &mut frames,
        vec![
            egui::Event::PointerMoved(from),
            egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: pressed },
            egui::Event::PointerMoved(to),
            egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE },
        ],
        &mut phases,
        &mut trace,
    );
    // H0 can defer the move/up, then the press machine can owe Release after DragStart.
    for _ in 0..8 {
        if phases.contains(&GesturePhase::Commit) {
            break;
        }
        frame(app, &mut frames, Vec::new(), &mut phases, &mut trace);
    }
    app.canvas_tools.frames = Some(frames);
    let begin = phases.iter().position(|phase| *phase == GesturePhase::Begin);
    let update = phases.iter().position(|phase| *phase == GesturePhase::Update);
    assert!(matches!((begin,update),(Some(begin),Some(update)) if begin < update), "native tool admission/drag: {phases:?}; {trace:#?}");
    assert_eq!(phases.last(), Some(&GesturePhase::Commit), "native terminal release: {trace:#?}");
    assert!(!testing::in_gesture(app), "native gesture must terminate: {trace:#?}");
    assert_eq!(testing::view(app).unwrap(), view, "native batch must not change the coordinate envelope");
    trace
}

#[test]
fn coalesced_native_batch_keeps_press_operation_geometry_and_one_history_step() {
    // Shift already checks the label in operation(). Exercise the other press labels
    // and the ordinary new-layer control with modifiers released before the move.
    for (press, op, label) in [
        (Modifiers::ALT, Some(PathOp::Subtract), "Rectangle Tool"),
        (Modifiers::SHIFT | Modifiers::ALT, Some(PathOp::Intersect), "Rectangle Tool"),
        (Modifiers::NONE, None, "New Shape Layer"),
    ] {
        let mut app = app();
        let before = active(&app).1.path;
        let (layers, history) = counts(&app);
        let trace = raw_rectangle_batch(&mut app, press);
        assert_eq!(app.session.active().unwrap().history.undo_label(), Some(label), "{press:?}: {trace:#?}");
        assert_eq!(counts(&app), (layers + usize::from(op.is_none()), history + 1), "{press:?}: {trace:#?}");
        let (name, shape) = active(&app);
        assert_eq!(name, if op.is_some() { "Rectangle 1" } else { "Rectangle 2" }, "{trace:#?}");
        let index = usize::from(op.is_some());
        assert_eq!(shape.path.subpaths.len(), index + 1, "{trace:#?}");
        assert_eq!(shape.path.subpaths[index].op, op.unwrap_or(PathOp::Combine), "{trace:#?}");
        // Live modifiers are off on the deferred move/release: this is the plain corner-to-corner box in every case.
        assert_box(bounds(&shape.path.subpaths[index]), [450.0, 250.0, 550.0, 350.0]);
        if op.is_none() {
            assert!(shape.live.is_some());
        } else {
            assert_eq!(shape.path.subpaths[0], before.subpaths[0], "the existing component is preserved");
            assert_eq!(alpha(&app, 500, 325), if op == Some(PathOp::Subtract) { 0.0 } else { 1.0 }, "rendered operation: {trace:#?}");
        }
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(active(&app).1.path, before, "one undo restores the original shape");
        app.run("edit.redo", json!({})).unwrap();
        assert_eq!(active(&app).1.path, shape.path, "one redo restores the whole operation");
        assert_eq!(app.session.active().unwrap().history.undo_label(), Some(label), "after redo: {press:?}");
    }
}
