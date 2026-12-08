use egui::{Event, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};
use serde_json::json;

use super::*;

/// An app with one `w` × `h` document in 360° View, painting with `tool`.
fn app(w: u32, h: u32, tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": w, "height": h})).unwrap();
    app.sync_views();
    app.ui.views[0].clear_pending();
    app.ui.tool = tool;
    // The first-time look-around note would sit over the view.
    app.session.edit_prefs(|p| {
        p.dialogs.insert(super::LOOK_HINT.into(), json!({"skip": true}));
    });
    command(&mut app, &json!({"on": true})).unwrap();
    app
}

const RECT: Rect = Rect { min: Pos2::ZERO, max: pos2(400.0, 300.0) };

/// Runs one pass of the document's canvas with `events`.
fn pass(app: &mut PhotocraftApp, events: Vec<Event>) {
    pass_held(app, events, Modifiers::NONE);
}

/// [`pass`] with `modifiers` held.
fn pass_held(app: &mut PhotocraftApp, events: Vec<Event>, modifiers: Modifiers) {
    pass_at(app, RECT, events, modifiers);
}

/// One pass with the canvas laid out in `rect`.
fn pass_in(app: &mut PhotocraftApp, rect: Rect, events: Vec<Event>) {
    pass_at(app, rect, events, Modifiers::NONE);
}

fn pass_at(app: &mut PhotocraftApp, rect: Rect, mut events: Vec<Event>, modifiers: Modifiers) {
    let ctx = app.ctx().clone();
    events.insert(0, Event::ModifiersChanged(modifiers));
    let input = egui::RawInput { screen_rect: Some(rect), events, ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| {
        let view = app.ui.views[0].clone();
        crate::canvas::canvas_view(app, ui, CanvasHost::main(0), rect, view, true);
    });
    out.textures_delta.clear();
}

fn button(at: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
}

/// A primary drag along `points`, a pass per event.
fn drag(app: &mut PhotocraftApp, points: &[Pos2]) {
    pass(app, vec![Event::PointerMoved(points[0])]);
    pass(app, vec![button(points[0], true)]);
    for &p in &points[1..] {
        pass(app, vec![Event::PointerMoved(p)]);
    }
    pass(app, vec![button(points[points.len() - 1], false)]);
    pass(app, vec![]);
}

fn look(app: &PhotocraftApp) -> SphereView {
    app.ui.views[0].projection.expect("the view is in 360° View")
}

/// Dragging with the Hand tool turns the camera so the image follows the pointer: right turns it left, down turns it
/// up.
#[test]
fn a_hand_drag_turns_the_camera_against_the_drag() {
    let mut app = app(800, 400, Tool::Hand);
    let before = look(&app);
    let steps = app.session.documents()[0].history.past_len();
    let c = RECT.center();
    drag(&mut app, &[c, c + vec2(20.0, 10.0), c + vec2(60.0, 30.0)]);
    let after = look(&app);
    assert!(after.yaw < before.yaw, "yaw {} → {}", before.yaw, after.yaw);
    assert!(after.pitch > before.pitch, "pitch {} → {}", before.pitch, after.pitch);
    assert_eq!(app.session.documents()[0].history.past_len(), steps, "looking around edits nothing");
}

/// A Brush stroke in the view paints the latlong where the view looks: at the image's centre for the starting
/// camera, in one History step, over a small part of the image.
#[test]
fn a_brush_stroke_paints_where_the_view_looks() {
    let mut app = app(800, 400, Tool::Brush);
    app.session.tools.brush.size = 12.0;
    let before = app.session.documents()[0].history.past_len();
    let c = RECT.center();
    drag(&mut app, &[c, c + vec2(10.0, 0.0), c + vec2(20.0, 0.0), c + vec2(30.0, 0.0)]);
    let st = &app.session.documents()[0];
    assert_eq!(st.history.past_len(), before + 1, "the stroke is one History step");
    let damage = st.last_damage.expect("the stroke changed pixels");
    assert!(damage.contains(400, 200), "{damage:?} holds the image centre the view looks at");
    assert!(damage.width() < 200 && damage.height() < 100, "{damage:?} is a stroke, not the image");
}

/// The colour and size at the press are the stroke's: changing them under the drag changes neither the commit nor
/// what it was previewed as.
#[test]
fn a_stroke_keeps_the_brush_it_started_with() {
    let mut app = app(800, 400, Tool::Brush);
    app.session.tools.brush.size = 12.0;
    app.session.tools.foreground = [1.0, 0.0, 0.0, 1.0];
    let c = RECT.center();
    pass(&mut app, vec![Event::PointerMoved(c)]);
    pass(&mut app, vec![button(c, true)]);
    pass(&mut app, vec![Event::PointerMoved(c + vec2(10.0, 0.0))]);
    app.session.tools.foreground = [0.0, 0.0, 1.0, 1.0];
    app.session.tools.brush.size = 80.0;
    pass(&mut app, vec![Event::PointerMoved(c + vec2(20.0, 0.0))]);
    pass(&mut app, vec![button(c + vec2(20.0, 0.0), false)]);
    pass(&mut app, vec![]);
    let damage = app.session.documents()[0].last_damage.expect("the stroke changed pixels");
    assert!(damage.height() < 60, "{damage:?} is the 12 pixel brush, not the 80 pixel one");
    // The view looks at the image centre.
    let st = &app.session.documents()[0];
    let p = st.doc.layer(st.active_layer().unwrap()).unwrap().surface().unwrap().rgba(400, 200);
    assert!(p[0] > 0.5 && p[2] < 0.2, "the colour at the press, not the later one: {p:?}");
}

/// Escape during a stroke drops it: nothing is painted.
#[test]
fn escape_drops_a_stroke_being_drawn() {
    let mut app = app(800, 400, Tool::Brush);
    let before = app.session.documents()[0].history.past_len();
    let c = RECT.center();
    pass(&mut app, vec![Event::PointerMoved(c)]);
    pass(&mut app, vec![button(c, true)]);
    pass(&mut app, vec![Event::PointerMoved(c + vec2(20.0, 0.0))]);
    pass(&mut app, vec![Event::PointerMoved(c + vec2(40.0, 0.0))]);
    assert!(app.view360_stroke.is_some(), "the stroke is being drawn");
    let key = Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    pass(&mut app, vec![key]);
    assert!(app.view360_stroke.is_none(), "Escape dropped it");
    pass(&mut app, vec![button(c + vec2(40.0, 0.0), false)]);
    assert_eq!(app.session.documents()[0].history.past_len(), before);
}

fn key(key: egui::Key) -> Event {
    Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }
}

/// While a stroke is drawn the camera stays put: its points are in the view it began in. Afterwards the keys look
/// around again.
#[test]
fn a_stroke_holds_the_camera() {
    let mut app = app(800, 400, Tool::Brush);
    let c = RECT.center();
    pass(&mut app, vec![Event::PointerMoved(c)]);
    pass(&mut app, vec![button(c, true)]);
    pass(&mut app, vec![Event::PointerMoved(c + vec2(20.0, 0.0))]);
    let before = look(&app);
    pass(&mut app, vec![key(egui::Key::ArrowRight)]);
    app.ui.views[0].pending.push(ViewRequest::Command(ViewCommands::ZoomIn));
    pass(&mut app, vec![]);
    assert_eq!(look(&app), before, "the camera didn't move mid-stroke");
    pass(&mut app, vec![button(c + vec2(20.0, 0.0), false)]);
    pass(&mut app, vec![]);
    assert!(look(&app).fov < before.fov, "the zoom asked for mid-stroke runs once it ends");
    pass(&mut app, vec![key(egui::Key::ArrowRight)]);
    assert!(look(&app).yaw > before.yaw, "the keys turn the view again");
}

/// Space held when the button comes up still ends the stroke that was under way, rather than dropping it.
#[test]
fn a_stroke_released_with_space_held_is_still_committed() {
    let mut app = app(800, 400, Tool::Brush);
    let c = RECT.center();
    pass(&mut app, vec![Event::PointerMoved(c)]);
    pass(&mut app, vec![button(c, true)]);
    let steps = app.session.documents()[0].history.past_len();
    pass(&mut app, vec![Event::PointerMoved(c + vec2(20.0, 0.0))]);
    pass(&mut app, vec![Event::Key { key: egui::Key::Space, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    pass(&mut app, vec![Event::PointerMoved(c + vec2(30.0, 0.0))]);
    pass(&mut app, vec![button(c + vec2(30.0, 0.0), false)]);
    pass(&mut app, vec![]);
    assert_eq!(app.session.documents()[0].history.past_len(), steps + 1);
}

/// A pane that changes size mid-stroke ends the stroke: its points no longer match the projection it commits with.
#[test]
fn a_stroke_ends_when_the_pane_changes_size() {
    let mut app = app(800, 400, Tool::Brush);
    let steps = app.session.documents()[0].history.past_len();
    let c = RECT.center();
    pass(&mut app, vec![Event::PointerMoved(c)]);
    pass(&mut app, vec![button(c, true)]);
    pass(&mut app, vec![Event::PointerMoved(c + vec2(20.0, 0.0))]);
    assert!(app.view360_stroke.is_some(), "the stroke is live");
    pass_in(&mut app, Rect::from_min_max(Pos2::ZERO, pos2(300.0, 300.0)), vec![Event::PointerMoved(c + vec2(30.0, 0.0))]);
    assert!(app.view360_stroke.is_none(), "dropped by the resize");
    pass(&mut app, vec![button(c + vec2(30.0, 0.0), false)]);
    assert_eq!(app.session.documents()[0].history.past_len(), steps, "nothing committed");
}

/// `view.view360` leaves the camera alone while a stroke is drawn, and works again after it.
#[test]
fn the_command_waits_for_the_stroke_to_end() {
    let mut app = app(800, 400, Tool::Brush);
    let c = RECT.center();
    pass(&mut app, vec![Event::PointerMoved(c)]);
    pass(&mut app, vec![button(c, true)]);
    pass(&mut app, vec![Event::PointerMoved(c + vec2(20.0, 0.0))]);
    let before = look(&app);
    assert!(command(&mut app, &json!({"yaw": 40.0})).is_err(), "refused mid-stroke");
    assert_eq!(look(&app), before);
    pass(&mut app, vec![button(c + vec2(20.0, 0.0), false)]);
    pass(&mut app, vec![]);
    command(&mut app, &json!({"yaw": 40.0})).unwrap();
    assert!((look(&app).yaw - 40.0).abs() < 1e-3);
}

/// The Navigator redraws when only the pane's size changes, since its outline follows that size.
#[test]
fn a_resize_alone_changes_the_navigator_version() {
    let mut app = app(800, 400, Tool::Hand);
    pass(&mut app, vec![]);
    let before = crate::panels::region_versions::panel(&app, "navigator");
    pass_in(&mut app, Rect::from_min_max(Pos2::ZERO, pos2(300.0, 300.0)), vec![]);
    assert_ne!(crate::panels::region_versions::panel(&app, "navigator"), before);
}

/// A stroke commits to the layer it started on, even when another layer is picked while it is drawn.
#[test]
fn a_stroke_paints_the_layer_it_started_on() {
    let mut app = app(800, 400, Tool::Brush);
    app.session.tools.brush.size = 12.0;
    let first = app.session.active().and_then(|st| st.active_layer).expect("a layer");
    app.run("layer.new.layer", json!({})).unwrap();
    let second = app.session.active().and_then(|st| st.active_layer).expect("a new layer");
    app.run("layer.select", json!({"layer": first.0})).unwrap();
    let c = RECT.center();
    pass(&mut app, vec![Event::PointerMoved(c)]);
    pass(&mut app, vec![button(c, true)]);
    pass(&mut app, vec![Event::PointerMoved(c + vec2(20.0, 0.0))]);
    app.run("layer.select", json!({"layer": second.0})).unwrap();
    pass(&mut app, vec![button(c + vec2(20.0, 0.0), false)]);
    pass(&mut app, vec![]);
    let doc = &app.session.documents()[0].doc;
    let px = |id| doc.layer(id).and_then(|l| l.surface()).map(|s| s.read_region(photocraft_geom::Rect::new(400, 200, 401, 201)));
    assert!(px(second).is_none_or(|p| p[3] == 0.0), "the layer picked mid-stroke is untouched");
    // The white Background turned the foreground colour, black, under the stroke.
    assert!(px(first).is_some_and(|p| p[0] < 0.5), "the stroke landed on its own layer: {:?}", px(first));
}

/// The zoom commands change the field of view, and a placement waits for the flat view.
#[test]
fn view_commands_narrow_and_widen_the_field_of_view() {
    let mut view = View::default();
    view.clear_pending();
    let mut l = SphereView::default();
    view.request(ViewCommands::ZoomIn);
    take_view_commands(&mut view, &mut l, 8192.0, 1000.0);
    assert!(l.fov < DEFAULT_FOV);
    let narrow = l.fov;
    view.request(ViewCommands::ZoomOut);
    view.request(ViewCommands::ZoomOut);
    view.place(ViewCommands::FitOnScreen);
    take_view_commands(&mut view, &mut l, 8192.0, 1000.0);
    assert!(l.fov > narrow);
    assert_eq!(view.pending, vec![ViewRequest::Place(ViewCommands::FitOnScreen)], "the placement stays for the flat view");
    view.clear_pending();
    view.request(ViewCommands::ActualPixels);
    take_view_commands(&mut view, &mut l, 8192.0, 1000.0);
    // One 8192 wide latlong pixel per device pixel is a narrower view than the default.
    assert!(l.fov < DEFAULT_FOV && l.fov >= MIN_FOV as f32, "{}", l.fov);
}

/// `view.view360` sets the camera, keeps it in range, and turns the view off.
#[test]
fn the_command_sets_the_camera_and_turns_the_view_off() {
    let mut app = app(800, 400, Tool::Hand);
    let on = command(&mut app, &json!({"yaw": 270.0, "pitch": 120.0, "fov": 1.0})).unwrap();
    assert_eq!(on["on"], true);
    let l = look(&app);
    assert!((l.yaw + 90.0).abs() < 1e-3 && (f64::from(l.pitch) - MAX_PITCH).abs() < 1e-3 && (f64::from(l.fov) - MIN_FOV).abs() < 1e-3, "{l:?}");
    assert!(command(&mut app, &json!({"yaw": "east"})).is_err());
    let off = command(&mut app, &json!({})).unwrap();
    assert_eq!(off["on"], false);
    assert!(!is_on(&app, 0));
}

/// A document that isn't 2:1 still opens in the view, with a note in the status bar.
#[test]
fn a_document_that_isnt_two_to_one_gets_a_note() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 600, "height": 400})).unwrap();
    app.sync_views();
    command(&mut app, &json!({"on": true})).unwrap();
    assert!(is_on(&app, 0));
    assert!(app.ui.status.contains("2:1"), "{}", app.ui.status);
}

/// The Navigator's outline surrounds the spot the view looks at, and splits where it crosses the image's left and
/// right edges.
#[test]
fn the_navigator_outline_surrounds_the_look_and_splits_at_the_seam() {
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(200.0, 100.0));
    let ahead = outline(&SphereView::default(), [1200.0, 800.0], [8192.0, 4096.0], rect);
    assert_eq!(ahead.len(), 1, "looking at the centre the outline is one closed line");
    let points: Vec<Pos2> = ahead.concat();
    let bounds = Rect::from_points(&points);
    assert!(bounds.contains(rect.center()) && bounds.width() < rect.width(), "{bounds:?}");
    let behind = outline(&SphereView { yaw: 180.0, ..SphereView::default() }, [1200.0, 800.0], [8192.0, 4096.0], rect);
    assert!(behind.len() >= 2, "looking at the seam the outline is broken there: {} lines", behind.len());
}

/// The direction a camera shows at view pixel `at` of `RECT` (device pixels at scale 1).
fn dir_at(l: &SphereView, at: Pos2) -> [f64; 3] {
    ViewProjection::new(l.camera(), f64::from(RECT.width()), f64::from(RECT.height())).view_to_dir(f64::from(at.x), f64::from(at.y))
}

fn angle(a: [f64; 3], b: [f64; 3]) -> f64 {
    (a[0] * b[0] + a[1] * b[1] + a[2] * b[2]).clamp(-1.0, 1.0).acos().to_degrees()
}

/// Holding a direction at a view pixel turns the camera so that pixel shows it, wherever both are.
#[test]
fn hold_puts_the_direction_under_the_pixel() {
    let size = [f64::from(RECT.width()), f64::from(RECT.height())];
    for (start, dir_look, at) in [
        (SphereView::default(), SphereView { yaw: 40.0, pitch: 20.0, fov: 90.0, ..SphereView::default() }, pos2(320.0, 60.0)),
        (
            SphereView { yaw: 170.0, pitch: -30.0, fov: 120.0, ..SphereView::default() },
            SphereView { yaw: -170.0, pitch: -10.0, fov: 120.0, ..SphereView::default() },
            pos2(20.0, 250.0),
        ),
        (
            SphereView { yaw: 0.0, pitch: 0.0, fov: 30.0, ..SphereView::default() },
            SphereView { yaw: 5.0, pitch: 3.0, fov: 30.0, ..SphereView::default() },
            pos2(200.0, 150.0),
        ),
    ] {
        let dir = dir_at(&dir_look, RECT.center());
        let mut l = start;
        l.hold(dir, [f64::from(at.x), f64::from(at.y)], size);
        assert!(angle(dir_at(&l, at), dir) < 0.01, "{start:?} → {l:?}: {}°", angle(dir_at(&l, at), dir));
    }
}

/// Grab Image keeps the pressed spot under the pointer; Turn Camera turns the view the way the pointer goes.
#[test]
fn the_drag_preference_grabs_or_steers() {
    let c = RECT.center();
    let path = [c, c + vec2(20.0, 10.0), c + vec2(90.0, 40.0)];
    let mut grab = app(800, 400, Tool::Hand);
    let pressed = dir_at(&look(&grab), c);
    drag(&mut grab, &path);
    assert!(angle(dir_at(&look(&grab), path[2]), pressed) < 0.05, "the pressed spot stays under the pointer");
    assert!(look(&grab).yaw < 0.0);

    let mut turn = app(800, 400, Tool::Hand);
    turn.run("prefs.set", json!({"path": "tools.sphereDrag", "value": "turnCamera"})).unwrap();
    drag(&mut turn, &path);
    assert!(look(&turn).yaw > 0.0 && look(&turn).pitch < 0.0, "{:?}", look(&turn));
}

/// The wheel narrows the field of view about the pointer: the spot under it stays put.
#[test]
fn the_wheel_zooms_about_the_pointer() {
    let mut app = app(800, 400, Tool::Hand);
    // Below the top of the view, where this GPU-less test shows the view's notice (whose text takes the pointer).
    let at = pos2(330.0, 210.0);
    let before = dir_at(&look(&app), at);
    let fov = look(&app).fov;
    pass(&mut app, vec![Event::PointerMoved(at)]);
    pass(
        &mut app,
        vec![Event::MouseWheel {
            source: egui::MouseWheelSource::Unknown,
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, 120.0),
            modifiers: Modifiers::NONE,
            phase: egui::TouchPhase::Move,
        }],
    );
    for _ in 0..10 {
        pass(&mut app, vec![]);
    }
    assert!(look(&app).fov < fov);
    assert!(angle(dir_at(&look(&app), at), before) < 0.1, "{}°", angle(dir_at(&look(&app), at), before));
}

/// Showing the Navigator leaves a camera it wasn't asked to change alone, even between its fields' rounding: writing
/// what the fields show back every pass would make the view jump while it is dragged.
#[test]
fn the_navigator_leaves_an_untouched_camera_alone() {
    let mut app = app(800, 400, Tool::Hand);
    command(&mut app, &json!({"yaw": 12.37, "pitch": -3.81, "fov": 63.3})).unwrap();
    let before = look(&app);
    let ctx = app.ctx().clone();
    for _ in 0..3 {
        let input = egui::RawInput { screen_rect: Some(RECT), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| navigator(&mut app, ui, 0));
        out.textures_delta.clear();
    }
    assert_eq!(look(&app), before);
}

/// Grab Image never flips the camera over: a long drag downward from a view looking well up stops at the pitch limit
/// and keeps the image upright, rather than jumping to the other solution.
#[test]
fn a_grab_drag_stays_on_the_near_pitch() {
    let size = [f64::from(RECT.width()), f64::from(RECT.height())];
    let mut l = SphereView { pitch: 60.0, ..SphereView::default() };
    let dir = dir_at(&l, pos2(200.0, 100.0));
    let mut last = l.pitch;
    for y in (100..=290).step_by(10) {
        l.hold(dir, [200.0, f64::from(y)], size);
        assert!((l.pitch - last).abs() < 15.0, "pitch jumped {last} → {}", l.pitch);
        last = l.pitch;
    }
    assert!((f64::from(l.pitch) - MAX_PITCH).abs() < 1.0, "the drag reached the limit: {}", l.pitch);
}

/// Turning the view off in one document leaves another document's stroke alone, and turning off its own cancels it.
#[test]
fn turning_off_another_documents_view_keeps_the_stroke() {
    let mut app = app(800, 400, Tool::Brush);
    let c = RECT.center();
    pass(&mut app, vec![Event::PointerMoved(c)]);
    pass(&mut app, vec![button(c, true)]);
    pass(&mut app, vec![Event::PointerMoved(c + vec2(20.0, 0.0))]);
    assert!(app.view360_stroke.is_some());
    app.run("file.new", json!({"width": 800, "height": 400})).unwrap();
    app.sync_views();
    command(&mut app, &json!({"on": false})).unwrap();
    assert!(app.view360_stroke.is_some(), "the other document's stroke stays");
    app.session.set_active(0);
    command(&mut app, &json!({"on": false})).unwrap();
    assert!(app.view360_stroke.is_none(), "its own view going off ends it");
}

/// 100% in a very wide panorama asks for less than the narrowest field of view; a Zoom Out in the same pass widens
/// from the clamped value, as it would a pass later.
#[test]
fn actual_pixels_and_zoom_out_in_one_pass_match_separate_passes() {
    // A canvas so short that one image pixel per device pixel is far below the narrowest field of view.
    let small = Rect::from_min_size(Pos2::ZERO, vec2(100.0, 40.0));
    // 100% here would need about 0.9°; the view's limit holds it at MIN_FOV, which is what the passes must agree on.
    assert!(SphereView::actual_pixels_fov(16384.0, 40.0) <= MIN_FOV as f32 + 1e-3, "the request is at the limit");
    let mut app = app(16384, 150, Tool::Hand);
    app.ui.views[0].pending.push(ViewRequest::Command(ViewCommands::ActualPixels));
    app.ui.views[0].pending.push(ViewRequest::Command(ViewCommands::ZoomOut));
    pass_in(&mut app, small, vec![]);
    let batched = look(&app).fov;
    let mut app = self::app(16384, 150, Tool::Hand);
    app.ui.views[0].pending.push(ViewRequest::Command(ViewCommands::ActualPixels));
    pass_in(&mut app, small, vec![]);
    app.ui.views[0].pending.push(ViewRequest::Command(ViewCommands::ZoomOut));
    pass_in(&mut app, small, vec![]);
    assert!((batched - look(&app).fov).abs() < 1e-3, "{batched} vs {}", look(&app).fov);
}

/// The active layer's pixel at latlong `(u, v)`.
fn pixel(app: &PhotocraftApp, u: f64, v: f64) -> [f32; 4] {
    let st = &app.session.documents()[0];
    st.doc.layer(st.active_layer().unwrap()).unwrap().surface().unwrap().rgba(u as i32, v as i32)
}

/// The latlong pixel the starting camera shows at view point `at`.
fn latlong_at(at: Pos2) -> [f64; 2] {
    ViewProjection::new(SphereView::default().camera(), f64::from(RECT.width()), f64::from(RECT.height())).view_to_equirect(
        f64::from(at.x),
        f64::from(at.y),
        800.0,
        400.0,
    )
}

/// Fills a 24 px square of the latlong around `(u, v)` with `color`.
fn spot(app: &mut PhotocraftApp, [u, v]: [f64; 2], color: &str) {
    app.run("select.rect", json!({"x": u - 12.0, "y": v - 12.0, "width": 24, "height": 24})).unwrap();
    app.run("edit.fill", json!({"color": color})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
}

/// The Clone Stamp paints from the source Alt-click set: the red under the source lands under the stroke.
#[test]
fn the_clone_stamp_paints_from_the_alt_click_source() {
    let mut app = app(800, 400, Tool::CloneStamp);
    app.session.tools.brush.size = 16.0;
    let (source, dest) = (pos2(300.0, 150.0), pos2(110.0, 150.0));
    spot(&mut app, latlong_at(source), "#ff0000");
    let [u, v] = latlong_at(dest);
    assert!(pixel(&app, u, v)[1] > 0.9, "white before");
    pass(&mut app, vec![Event::PointerMoved(source)]);
    pass_held(&mut app, vec![button_held(source, true, Modifiers::ALT)], Modifiers::ALT);
    pass_held(&mut app, vec![button_held(source, false, Modifiers::ALT)], Modifiers::ALT);
    assert!(look(&app).clone_source.is_some(), "the source is set");
    drag(&mut app, &[dest, dest + vec2(4.0, 0.0), dest + vec2(8.0, 0.0)]);
    let c = pixel(&app, u, v);
    assert!(c[0] > 0.9 && c[1] < 0.2, "cloned red: {c:?}");
}

/// Alt pressed partway through a Clone Stamp stroke doesn't take the gesture from it: the stroke still commits on
/// release, and the source stays where it was set.
#[test]
fn alt_during_a_clone_stroke_still_commits_it() {
    let mut app = app(800, 400, Tool::CloneStamp);
    app.session.tools.brush.size = 16.0;
    let (source, dest) = (pos2(300.0, 150.0), pos2(110.0, 150.0));
    spot(&mut app, latlong_at(source), "#ff0000");
    pass(&mut app, vec![Event::PointerMoved(source)]);
    pass_held(&mut app, vec![button_held(source, true, Modifiers::ALT)], Modifiers::ALT);
    pass_held(&mut app, vec![button_held(source, false, Modifiers::ALT)], Modifiers::ALT);
    let set = look(&app).clone_source;
    let steps = app.session.documents()[0].history.past_len();
    pass(&mut app, vec![Event::PointerMoved(dest)]);
    pass(&mut app, vec![button(dest, true)]);
    pass(&mut app, vec![Event::PointerMoved(dest + vec2(8.0, 0.0))]);
    pass(&mut app, vec![Event::PointerMoved(dest + vec2(16.0, 0.0))]);
    assert!(app.view360_stroke.is_some(), "the stroke is being drawn");
    pass_held(&mut app, vec![Event::PointerMoved(dest + vec2(20.0, 0.0))], Modifiers::ALT);
    pass_held(&mut app, vec![button_held(dest + vec2(20.0, 0.0), false, Modifiers::ALT)], Modifiers::ALT);
    pass(&mut app, vec![]);
    assert_eq!(app.session.documents()[0].history.past_len(), steps + 1, "the stroke committed");
    assert_eq!(look(&app).clone_source, set, "the source didn't move");
}

/// An Alt-click that lets go of Alt before the button sets the source and paints nothing.
#[test]
fn releasing_alt_before_the_button_sets_the_source_without_a_dab() {
    let mut app = app(800, 400, Tool::CloneStamp);
    app.session.tools.brush.size = 16.0;
    let at = pos2(300.0, 150.0);
    let steps = app.session.documents()[0].history.past_len();
    pass(&mut app, vec![Event::PointerMoved(at)]);
    pass_held(&mut app, vec![button_held(at, true, Modifiers::ALT)], Modifiers::ALT);
    pass(&mut app, vec![button(at, false)]);
    pass(&mut app, vec![]);
    assert!(look(&app).clone_source.is_some(), "the source is set");
    assert_eq!(app.session.documents()[0].history.past_len(), steps, "no dab from the old source");
}

/// The Healing Brush without a source says so and paints nothing.
#[test]
fn healing_without_a_source_says_so() {
    let mut app = app(800, 400, Tool::Healing);
    let steps = app.session.documents()[0].history.past_len();
    let c = RECT.center();
    drag(&mut app, &[c, c + vec2(10.0, 0.0), c + vec2(20.0, 0.0)]);
    assert_eq!(app.session.documents()[0].history.past_len(), steps);
    assert!(app.ui.status_error && app.ui.status.contains("source"), "{}", app.ui.status);
}

/// The Spot Healing Brush in the view takes out a dark spot on the latlong.
#[test]
fn spot_healing_takes_out_a_spot() {
    let mut app = app(800, 400, Tool::SpotHealing);
    app.session.tools.brush.size = 60.0;
    let c = RECT.center();
    let at = latlong_at(c);
    spot(&mut app, at, "#000000");
    assert!(pixel(&app, at[0], at[1])[0] < 0.1);
    drag(&mut app, &[c, c + vec2(2.0, 0.0), c + vec2(4.0, 0.0)]);
    assert!(pixel(&app, at[0], at[1])[0] > 0.5, "healed: {:?}", pixel(&app, at[0], at[1]));
}

fn button_held(at: Pos2, pressed: bool, modifiers: Modifiers) -> Event {
    Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers }
}

/// Whether the latlong pixel `(u, v)` is selected.
fn selected(app: &PhotocraftApp, [u, v]: [f64; 2]) -> bool {
    let st = &app.session.documents()[0];
    st.doc.selection.as_ref().is_some_and(|m| {
        let mut px = vec![0f32; m.channels()];
        m.read_pixel(u as i32, v as i32, &mut px);
        px[0] >= 0.5
    })
}

/// A marquee drawn in the view selects the latlong pixels it covers there, in one History step, and its ants show.
#[test]
fn a_marquee_in_the_view_selects_what_it_covers() {
    let mut app = app(800, 400, Tool::RectMarquee);
    let steps = app.session.documents()[0].history.past_len();
    let (a, b) = (pos2(150.0, 100.0), pos2(250.0, 200.0));
    drag(&mut app, &[a, a + vec2(30.0, 30.0), b]);
    assert_eq!(app.session.documents()[0].history.past_len(), steps + 1);
    assert!(selected(&app, latlong_at(RECT.center())), "the middle of the marquee is selected");
    assert!(!selected(&app, latlong_at(pos2(50.0, 150.0))), "outside it is not");
    assert!(app.view360_ants.values().any(|a| a.shows()), "the ants show");
}

/// Shift adds a second marquee to the first, as on the flat canvas.
#[test]
fn shift_adds_a_second_marquee() {
    let mut app = app(800, 400, Tool::RectMarquee);
    drag(&mut app, &[pos2(60.0, 120.0), pos2(80.0, 140.0), pos2(100.0, 180.0)]);
    let shift = |app: &mut PhotocraftApp, events: Vec<Event>| pass_held(app, events, Modifiers::SHIFT);
    let (a, b) = (pos2(300.0, 120.0), pos2(340.0, 180.0));
    shift(&mut app, vec![Event::PointerMoved(a)]);
    shift(&mut app, vec![button_held(a, true, Modifiers::SHIFT)]);
    shift(&mut app, vec![Event::PointerMoved(a + vec2(20.0, 20.0))]);
    shift(&mut app, vec![Event::PointerMoved(b)]);
    shift(&mut app, vec![button_held(b, false, Modifiers::SHIFT)]);
    assert!(selected(&app, latlong_at(pos2(80.0, 150.0))) && selected(&app, latlong_at(pos2(320.0, 150.0))));
}

/// Shift held at the press adds, even when it is let go before the drag gets far enough to start.
#[test]
fn shift_at_the_press_decides_the_mode() {
    let mut app = app(800, 400, Tool::RectMarquee);
    drag(&mut app, &[pos2(60.0, 120.0), pos2(80.0, 140.0), pos2(100.0, 180.0)]);
    let (a, b) = (pos2(300.0, 120.0), pos2(340.0, 180.0));
    pass(&mut app, vec![Event::PointerMoved(a)]);
    pass_held(&mut app, vec![button_held(a, true, Modifiers::SHIFT)], Modifiers::SHIFT);
    pass(&mut app, vec![Event::PointerMoved(a + vec2(20.0, 20.0))]);
    pass(&mut app, vec![Event::PointerMoved(b)]);
    pass(&mut app, vec![button(b, false)]);
    assert!(selected(&app, latlong_at(pos2(80.0, 150.0))) && selected(&app, latlong_at(pos2(320.0, 150.0))), "both marquees");
}

/// A marquee drag ends without a selection when the tool is switched or the pane is resized under it: its points are
/// in the view and the tool it began with.
#[test]
fn a_marquee_drag_ends_when_its_tool_or_pane_changes() {
    let (a, b) = (pos2(150.0, 100.0), pos2(250.0, 200.0));
    let mid = pos2(300.0, 150.0);
    let mut app = app(800, 400, Tool::RectMarquee);
    pass(&mut app, vec![Event::PointerMoved(a)]);
    pass(&mut app, vec![button(a, true)]);
    pass(&mut app, vec![Event::PointerMoved(a + vec2(30.0, 30.0))]);
    assert!(crate::canvas::view360_select::holds_camera(app.ctx()), "the drag is live and holds the camera");
    app.ui.tool = Tool::EllipseMarquee;
    pass(&mut app, vec![Event::PointerMoved(b)]);
    assert!(!crate::canvas::view360_select::holds_camera(app.ctx()), "a tool switch lets the camera go at once");
    pass(&mut app, vec![button(b, false)]);
    pass(&mut app, vec![]);
    assert!(app.session.documents()[0].doc.selection.is_none(), "a tool switch made no selection");

    let mut app = self::app(800, 400, Tool::RectMarquee);
    pass(&mut app, vec![Event::PointerMoved(a)]);
    pass(&mut app, vec![button(a, true)]);
    pass(&mut app, vec![Event::PointerMoved(a + vec2(30.0, 30.0))]);
    assert!(crate::canvas::view360_select::holds_camera(app.ctx()), "the drag is live before the resize");
    pass_in(&mut app, Rect::from_min_max(Pos2::ZERO, pos2(300.0, 300.0)), vec![Event::PointerMoved(mid)]);
    assert!(!crate::canvas::view360_select::holds_camera(app.ctx()), "the resize ended it before the release");
    pass(&mut app, vec![button(mid, false)]);
    pass(&mut app, vec![]);
    assert!(app.session.documents()[0].doc.selection.is_none(), "a resize made no selection");
}

/// A marquee being drawn holds the camera, as a stroke does: it is committed in the view it was drawn in.
#[test]
fn a_marquee_being_drawn_holds_the_camera() {
    let mut app = app(800, 400, Tool::RectMarquee);
    let (a, b) = (pos2(150.0, 100.0), pos2(250.0, 200.0));
    pass(&mut app, vec![Event::PointerMoved(a)]);
    pass(&mut app, vec![button(a, true)]);
    pass(&mut app, vec![Event::PointerMoved(a + vec2(30.0, 30.0))]);
    let before = look(&app);
    app.ui.views[0].pending.push(ViewRequest::Command(ViewCommands::ZoomIn));
    pass(&mut app, vec![Event::PointerMoved(b)]);
    assert_eq!(look(&app), before, "the camera waits");
    pass(&mut app, vec![button(b, false)]);
    pass(&mut app, vec![]);
    assert!(look(&app).fov < before.fov, "then zooms");
}

/// Select All has no edge on the sphere, so the ants draw no frame around the view.
#[test]
fn select_all_shows_no_ants() {
    let mut app = app(800, 400, Tool::RectMarquee);
    app.run("select.all", json!({})).unwrap();
    pass(&mut app, vec![]);
    assert!(app.view360_ants.values().all(|a| !a.shows()), "no edge shows");
}

/// The Magic Wand selects the colour clicked in the view.
#[test]
fn the_magic_wand_selects_the_spot_clicked() {
    let mut app = app(800, 400, Tool::MagicWand);
    let c = RECT.center();
    spot(&mut app, latlong_at(c), "#ff0000");
    pass(&mut app, vec![Event::PointerMoved(c)]);
    pass(&mut app, vec![button(c, true)]);
    pass(&mut app, vec![button(c, false)]);
    assert!(selected(&app, latlong_at(c)) && !selected(&app, latlong_at(pos2(40.0, 40.0))));
}

/// The Patch tool: a drag inside the selection patches it from where it is dropped.
#[test]
fn the_patch_tool_patches_from_where_the_selection_is_dropped() {
    let mut app = app(800, 400, Tool::Patch);
    let c = RECT.center();
    let at = latlong_at(c);
    spot(&mut app, at, "#000000");
    app.run("select.rect", json!({"x": at[0] - 14.0, "y": at[1] - 14.0, "width": 28, "height": 28})).unwrap();
    drag(&mut app, &[c, c + vec2(20.0, 0.0), c + vec2(80.0, 0.0)]);
    assert!(pixel(&app, at[0], at[1])[0] > 0.5, "patched from the white: {:?}", pixel(&app, at[0], at[1]));
}

/// A selection being drawn holds the camera like a stroke: its points are in the view it began in.
#[test]
fn a_selection_drag_holds_the_camera() {
    let mut app = app(800, 400, Tool::RectMarquee);
    let c = RECT.center();
    pass(&mut app, vec![Event::PointerMoved(c)]);
    pass(&mut app, vec![button(c, true)]);
    pass(&mut app, vec![Event::PointerMoved(c + vec2(30.0, 20.0))]);
    pass(&mut app, vec![Event::PointerMoved(c + vec2(60.0, 40.0))]);
    let before = look(&app);
    assert!(command(&mut app, &json!({"yaw": before.yaw + 20.0})).is_err(), "the camera waits for the release");
    assert_eq!(look(&app).yaw, before.yaw);
    pass(&mut app, vec![button(c + vec2(60.0, 40.0), false)]);
    pass(&mut app, vec![]);
    command(&mut app, &json!({"yaw": before.yaw + 20.0})).unwrap();
    assert_ne!(look(&app).yaw, before.yaw, "after the release it turns");
}

/// The Move tool drags the layer across the sphere: the spot pressed ends up under the release.
#[test]
fn the_move_tool_turns_the_layer_under_the_pointer() {
    let mut app = app(800, 400, Tool::Move);
    let (from, to) = (pos2(150.0, 150.0), pos2(260.0, 120.0));
    spot(&mut app, latlong_at(from), "#ff0000");
    let steps = app.session.documents()[0].history.past_len();
    drag(&mut app, &[from, from + vec2(20.0, -5.0), to]);
    assert_eq!(app.session.documents()[0].history.past_len(), steps + 1);
    let [u, v] = latlong_at(to);
    assert!(pixel(&app, u, v)[1] < 0.2, "the red moved here: {:?}", pixel(&app, u, v));
    let [u, v] = latlong_at(from);
    assert!(pixel(&app, u, v)[1] > 0.5, "and left here");
}

/// Space pressed during a Move drag doesn't drop it: the release still commits the move.
#[test]
fn space_during_a_move_drag_keeps_the_move() {
    let mut app = app(800, 400, Tool::Move);
    let (from, to) = (pos2(150.0, 150.0), pos2(260.0, 120.0));
    spot(&mut app, latlong_at(from), "#ff0000");
    let steps = app.session.documents()[0].history.past_len();
    pass(&mut app, vec![Event::PointerMoved(from)]);
    pass(&mut app, vec![button(from, true)]);
    pass(&mut app, vec![Event::PointerMoved(from + vec2(20.0, -5.0))]);
    pass(&mut app, vec![key(egui::Key::Space)]);
    pass(&mut app, vec![Event::PointerMoved(to)]);
    pass(&mut app, vec![button(to, false)]);
    pass(&mut app, vec![]);
    assert_eq!(app.session.documents()[0].history.past_len(), steps + 1, "the move was committed");
    let [u, v] = latlong_at(to);
    assert!(pixel(&app, u, v)[1] < 0.2 && pixel(&app, u, v)[0] > 0.5, "the red moved here: {:?}", pixel(&app, u, v));
}

/// Free Transform in the view: a drag inside its box moves the selected pixels, Enter applies, and the view holds
/// still while it is up.
#[test]
fn free_transform_moves_the_selection_and_holds_the_view() {
    let mut app = app(800, 400, Tool::Hand);
    app.last_canvas_rect = RECT;
    let c = RECT.center();
    let at = latlong_at(c);
    spot(&mut app, at, "#ff0000");
    app.run("select.rect", json!({"x": at[0] - 12.0, "y": at[1] - 12.0, "width": 24, "height": 24})).unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.freeTransform", json!({})).unwrap();
    let before = look(&app);
    let to = c + vec2(60.0, 0.0);
    drag(&mut app, &[c, c + vec2(20.0, 0.0), to]);
    assert_eq!(look(&app).yaw, before.yaw, "the view held still");
    let enter = Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    pass(&mut app, vec![enter]);
    let [u, v] = latlong_at(to);
    assert!(pixel(&app, u, v)[1] < 0.2, "moved: {:?}", pixel(&app, u, v));
}

/// While Free Transform is up the keys and the zoom commands don't move the camera either; the zoom waits.
#[test]
fn free_transform_holds_the_camera_against_keys() {
    let mut app = app(800, 400, Tool::Hand);
    let c = RECT.center();
    let at = latlong_at(c);
    spot(&mut app, at, "#ff0000");
    app.run("select.rect", json!({"x": at[0] - 12.0, "y": at[1] - 12.0, "width": 24, "height": 24})).unwrap();
    pass(&mut app, vec![]);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.freeTransform", json!({})).unwrap();
    let before = look(&app);
    pass(&mut app, vec![Event::PointerMoved(c), button(c, true)]);
    pass(&mut app, vec![button(c, false), key(egui::Key::ArrowRight)]);
    app.ui.views[0].pending.push(ViewRequest::Command(ViewCommands::ZoomIn));
    pass(&mut app, vec![]);
    assert_eq!(look(&app), before, "the camera held");
    pass(&mut app, vec![key(egui::Key::Escape)]);
    pass(&mut app, vec![]);
    assert!(look(&app).fov < before.fov, "the zoom ran once the transform ended");
}

/// A Move commits to the layer it started on, even when another is picked during the drag.
#[test]
fn a_move_turns_the_layer_it_started_on() {
    let mut app = app(800, 400, Tool::Move);
    let (from, to) = (pos2(150.0, 150.0), pos2(260.0, 120.0));
    spot(&mut app, latlong_at(from), "#ff0000");
    let first = app.session.active().and_then(|st| st.active_layer).expect("a layer");
    app.run("layer.new.layer", json!({})).unwrap();
    let second = app.session.active().and_then(|st| st.active_layer).expect("a new layer");
    app.run("layer.select", json!({"layer": first.0})).unwrap();
    pass(&mut app, vec![Event::PointerMoved(from)]);
    pass(&mut app, vec![button(from, true)]);
    pass(&mut app, vec![Event::PointerMoved(from + vec2(20.0, -5.0))]);
    pass(&mut app, vec![Event::PointerMoved(to)]);
    app.run("layer.select", json!({"layer": second.0})).unwrap();
    pass(&mut app, vec![button(to, false)]);
    pass(&mut app, vec![]);
    app.run("layer.select", json!({"layer": first.0})).unwrap();
    let [u, v] = latlong_at(to);
    assert!(pixel(&app, u, v)[1] < 0.2, "the first layer's red moved: {:?}", pixel(&app, u, v));
}

/// Paste in the view lands the clipboard as a new layer in the middle of the view.
#[test]
fn paste_lands_where_the_view_looks() {
    let mut app = app(800, 400, Tool::Hand);
    app.last_canvas_rect = RECT;
    let side = latlong_at(pos2(60.0, 150.0));
    spot(&mut app, side, "#ff0000");
    app.run("select.rect", json!({"x": side[0] - 10.0, "y": side[1] - 10.0, "width": 20, "height": 20})).unwrap();
    app.run("edit.copy", json!({})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    let layers = app.session.documents()[0].doc.layers.len();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.paste", json!({})).unwrap();
    assert_eq!(app.session.documents()[0].doc.layers.len(), layers + 1);
    let [u, v] = latlong_at(RECT.center());
    assert!(pixel(&app, u, v)[0] > 0.9 && pixel(&app, u, v)[1] < 0.2, "{:?}", pixel(&app, u, v));
}

/// Escape during a selection drag drops it: the release selects nothing.
#[test]
fn escape_drops_a_selection_drag() {
    let mut app = app(800, 400, Tool::RectMarquee);
    let (a, b) = (pos2(150.0, 100.0), pos2(250.0, 200.0));
    pass(&mut app, vec![Event::PointerMoved(a)]);
    pass(&mut app, vec![button(a, true)]);
    pass(&mut app, vec![Event::PointerMoved(a + vec2(30.0, 30.0))]);
    assert!(crate::canvas::view360_select::holds_camera(app.ctx()), "the drag is under way");
    pass(&mut app, vec![key(egui::Key::Escape)]);
    assert!(!crate::canvas::view360_select::holds_camera(app.ctx()), "Escape dropped it");
    pass(&mut app, vec![Event::PointerMoved(b)]);
    pass(&mut app, vec![button(b, false)]);
    pass(&mut app, vec![]);
    assert!(app.session.documents()[0].doc.selection.is_none(), "nothing was selected");
}

/// Turning the 360° View off ends a selection drag: it was drawn in a camera the next view won't have.
#[test]
fn turning_the_view_off_ends_a_selection_drag() {
    let mut app = app(800, 400, Tool::RectMarquee);
    let (a, b) = (pos2(150.0, 100.0), pos2(250.0, 200.0));
    pass(&mut app, vec![Event::PointerMoved(a)]);
    pass(&mut app, vec![button(a, true)]);
    pass(&mut app, vec![Event::PointerMoved(a + vec2(30.0, 30.0))]);
    assert!(crate::canvas::view360_select::holds_camera(app.ctx()));
    command(&mut app, &json!({"on": false})).unwrap();
    assert!(!crate::canvas::view360_select::holds_camera(app.ctx()), "the drag went with the view");
    command(&mut app, &json!({"on": true})).unwrap();
    pass(&mut app, vec![Event::PointerMoved(b)]);
    pass(&mut app, vec![button(b, false)]);
    pass(&mut app, vec![]);
    assert!(app.session.documents()[0].doc.selection.is_none(), "nothing was selected at another camera");
}

/// A pane that changes size while Free Transform is up ends it: its box is in the pixels of the old size.
#[test]
fn free_transform_ends_when_the_pane_resizes() {
    let mut app = app(800, 400, Tool::Hand);
    app.last_canvas_rect = RECT;
    let c = RECT.center();
    let at = latlong_at(c);
    spot(&mut app, at, "#ff0000");
    app.run("select.rect", json!({"x": at[0] - 12.0, "y": at[1] - 12.0, "width": 24, "height": 24})).unwrap();
    pass(&mut app, vec![]);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.freeTransform", json!({})).unwrap();
    assert!(app.view360_xform.is_some(), "the transform is up");
    pass(&mut app, vec![]);
    assert!(app.view360_xform.is_some(), "it stays up at the same size");
    pass_in(&mut app, Rect::from_min_max(Pos2::ZERO, pos2(300.0, 200.0)), vec![]);
    assert!(app.view360_xform.is_none(), "the resize ended it");
}

/// A paste that fails (an empty clipboard) must not leave the app believing the clipboard was read for a paste.
#[test]
fn a_failed_paste_leaves_the_clipboard_flag_alone() {
    let mut app = app(800, 400, Tool::Hand);
    app.last_canvas_rect = RECT;
    *app.session.clipboard = None;
    app.clip_read_for_paste = false;
    let ctx = app.ctx().clone();
    let r = crate::menus::invoke(&mut app, &ctx, "edit.paste", json!({}));
    assert!(format!("{r:?}").contains("the clipboard is empty"), "the empty clipboard is what failed: {r:?}");
    assert!(!app.clip_read_for_paste, "nothing was pasted");
}

/// A scripted camera change waits out an open Free Transform, turning the view off ends it, and an edit under it
/// cancels the commit.
#[test]
fn free_transform_is_tied_to_its_view_and_document() {
    let mut app = app(800, 400, Tool::Hand);
    let at = latlong_at(RECT.center());
    spot(&mut app, at, "#ff0000");
    app.run("select.rect", json!({"x": at[0] - 12.0, "y": at[1] - 12.0, "width": 24, "height": 24})).unwrap();
    pass(&mut app, vec![]);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.freeTransform", json!({})).unwrap();
    let before = look(&app);
    assert!(command(&mut app, &json!({"yaw": before.yaw + 15.0})).is_err(), "the camera waits for the transform");
    assert_eq!(look(&app), before);
    command(&mut app, &json!({"on": false})).unwrap();
    assert!(app.view360_xform.is_none(), "the transform went with the view");

    command(&mut app, &json!({"on": true})).unwrap();
    pass(&mut app, vec![]);
    crate::menus::invoke(&mut app, &ctx, "edit.freeTransform", json!({})).unwrap();
    pass(&mut app, vec![]);
    let steps = app.session.documents()[0].history.past_len();
    app.run("select.deselect", json!({})).unwrap();
    pass(&mut app, vec![key(egui::Key::ArrowRight), key(egui::Key::Enter)]);
    pass(&mut app, vec![]);
    assert!(app.view360_xform.is_none(), "it ended");
    assert_eq!(app.session.documents()[0].history.past_len(), steps + 1, "only the deselect is in History");
}

/// The preview's quaternion turns a direction the same way as the rotation it came from: a wrong one would preview a
/// different turn from the one OK applies.
#[test]
fn the_preview_quaternion_matches_its_rotation() {
    for [y, p, r] in [[30.0, 0.0, 0.0], [-120.0, 40.0, 10.0], [179.0, -80.0, -45.0], [0.0, 0.0, 170.0]] {
        let m = photocraft_engine::projected_transform::panorama_rotation(y, p, r);
        let q = quaternion(&m).map(f64::from);
        for d in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.36, -0.48, 0.8]] {
            // v + 2·q × (q × v + w·v)
            let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
            let v = [q[0], q[1], q[2]];
            let t = cross(v, d);
            let t = [t[0] + q[3] * d[0], t[1] + q[3] * d[1], t[2] + q[3] * d[2]];
            let t = cross(v, t);
            let turned = [d[0] + 2.0 * t[0], d[1] + 2.0 * t[1], d[2] + 2.0 * t[2]];
            assert!(angle(turned, rot(&m, d)) < 0.05, "{y} {p} {r}: {turned:?} vs {:?}", rot(&m, d));
        }
    }
}

/// Image › Rotate Panorama with no turn opens the dialog, whose fields the 360° View previews; with one it applies.
#[test]
fn rotate_panorama_opens_previews_and_applies() {
    let mut app = app(800, 400, Tool::Hand);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "image.rotatePanorama", json!({})).unwrap();
    assert!(crate::dialogs::rotate_panorama::preview(&app, app.session.documents()[0].doc.id).is_some_and(|q| q == photocraft_engine::equirect::IDENTITY));
    let c = RECT.center();
    let at = latlong_at(c);
    spot(&mut app, at, "#ff0000");
    let steps = app.session.documents()[0].history.past_len();
    crate::menus::invoke(&mut app, &ctx, "image.rotatePanorama", json!({"yaw": 90})).unwrap();
    assert_eq!(app.session.documents()[0].history.past_len(), steps + 1);
    assert!(pixel(&app, at[0], at[1])[1] > 0.5, "the red turned away from the front");
    assert!(pixel(&app, at[0] + 200.0, at[1])[1] < 0.2, "a quarter turn to the right: {:?}", pixel(&app, at[0] + 200.0, at[1]));
}

/// A drag with `button` along `points`, a pass per event, holding Space when `space`.
fn drag_with(app: &mut PhotocraftApp, button: PointerButton, space: bool, points: &[Pos2]) {
    let key = |pressed| Event::Key { key: egui::Key::Space, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    let press = |at, pressed| Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE };
    let mut first = vec![Event::PointerMoved(points[0])];
    if space {
        first.push(key(true));
    }
    pass(app, first);
    pass(app, vec![press(points[0], true)]);
    for &p in &points[1..] {
        pass(app, vec![Event::PointerMoved(p)]);
    }
    pass(app, vec![press(points[points.len() - 1], false)]);
    pass(app, if space { vec![key(false)] } else { vec![] });
}

/// The left button looks around only with the Hand tool or with Space held; the middle button always does. A tool
/// the view can't use yet says so and leaves the camera alone.
#[test]
fn the_left_button_looks_around_only_with_the_hand_or_space() {
    let mut app = app(800, 400, Tool::Crop);
    let c = RECT.center();
    let path = [c, c + vec2(20.0, 0.0), c + vec2(60.0, 0.0)];
    let before = look(&app);
    drag_with(&mut app, PointerButton::Primary, false, &path);
    assert_eq!(look(&app).yaw, before.yaw, "a left drag with the Crop tool doesn't look around");
    assert!(app.ui.status.contains("360° View"), "{}", app.ui.status);
    drag_with(&mut app, PointerButton::Middle, false, &path);
    let middle = look(&app);
    assert!(middle.yaw != before.yaw, "the middle button looks around");
    drag_with(&mut app, PointerButton::Primary, true, &path);
    assert!(look(&app).yaw != middle.yaw, "Space and the left button look around");
}

/// The Eyedropper picks the colour under the click, and the Color Sampler and Count tools mark the latlong pixel
/// under it, without turning the view.
#[test]
fn point_tools_act_at_the_latlong_pixel_under_the_click() {
    let mut app = app(800, 400, Tool::Eyedropper);
    let at = pos2(300.0, 120.0);
    let [u, v] = latlong_at(at);
    spot(&mut app, [u, v], "#ff0000");
    let before = look(&app);
    drag(&mut app, &[at]);
    let fg = app.session.tools.foreground;
    assert!(fg[0] > 0.9 && fg[1] < 0.1, "picked red: {fg:?}");
    assert_eq!(look(&app).yaw, before.yaw);
    app.ui.tool = Tool::ColorSampler;
    drag(&mut app, &[at]);
    let samplers = &app.session.documents()[0].color_samplers;
    assert!(samplers.iter().any(|q| (q[0] - u).abs() < 2.0 && (q[1] - v).abs() < 2.0), "{samplers:?} near ({u}, {v})");
    app.ui.tool = Tool::Count;
    drag(&mut app, &[at]);
    let counted = app.session.documents()[0].doc.measurement.count_groups.iter().flat_map(|g| g.points.clone()).collect::<Vec<_>>();
    assert!(counted.iter().any(|q| (q[0] - u).abs() < 2.0 && (q[1] - v).abs() < 2.0), "{counted:?} near ({u}, {v})");
}

/// The Pencil paints in the view through its flat command, where the view looks, in one History step.
#[test]
fn the_pencil_paints_in_the_view() {
    let mut app = app(800, 400, Tool::Pencil);
    app.session.tools.brush.size = 8.0;
    let c = RECT.center();
    let [u, v] = latlong_at(c);
    assert!(pixel(&app, u, v)[0] > 0.9, "white before");
    let steps = app.session.documents()[0].history.past_len();
    drag(&mut app, &[c, c + vec2(6.0, 0.0), c + vec2(12.0, 0.0)]);
    assert_eq!(app.session.documents()[0].history.past_len(), steps + 1);
    assert!(pixel(&app, u, v)[0] < 0.1, "the foreground black: {:?}", pixel(&app, u, v));
}

/// Quick Selection selects in the view where its brush is dragged.
#[test]
fn quick_selection_selects_where_it_is_dragged() {
    let mut app = app(800, 400, Tool::QuickSelection);
    app.session.tools.brush.size = 10.0;
    let c = RECT.center();
    spot(&mut app, latlong_at(c), "#000000");
    drag(&mut app, &[c, c + vec2(2.0, 0.0), c + vec2(4.0, 0.0)]);
    assert!(selected(&app, latlong_at(c)), "the dark spot is selected");
    assert!(!selected(&app, latlong_at(pos2(40.0, 40.0))), "the far white isn't");
}

/// The Gradient dragged in the view covers the whole sphere, behind the camera too, in one History step.
#[test]
fn the_gradient_covers_the_whole_sphere() {
    let mut app = app(800, 400, Tool::Gradient);
    let steps = app.session.documents()[0].history.past_len();
    let c = RECT.center();
    drag(&mut app, &[c - vec2(40.0, 0.0), c, c + vec2(40.0, 0.0)]);
    assert_eq!(app.session.documents()[0].history.past_len(), steps + 1);
    // Well past the view on either side (120° left and right, out of the 90° view): the two ends of the default
    // foreground to background gradient, so the paint reached there.
    let (left, right) = (pixel(&app, 133.0, 200.0), pixel(&app, 667.0, 200.0));
    assert!((left[0] - right[0]).abs() > 0.8, "the ends on either side behind the view: {left:?} and {right:?}");
}

/// A pass that gives back the partial texture updates it made, each as whether it is entirely clear.
fn partial_updates(app: &mut PhotocraftApp, events: Vec<Event>, time: f64) -> Vec<bool> {
    let ctx = app.ctx().clone();
    let input = egui::RawInput { screen_rect: Some(RECT), events, time: Some(time), ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| {
        let view = app.ui.views[0].clone();
        crate::canvas::canvas_view(app, ui, CanvasHost::main(0), RECT, view, true);
    });
    let clear: Vec<bool> = out
        .textures_delta
        .set
        .values()
        .flat_map(|deltas| deltas.iter())
        .filter(|d| d.pos.is_some())
        .map(|d| matches!(&d.image, egui::ImageData::Color(c) if c.pixels.iter().all(|p| p.a() == 0)))
        .collect();
    out.textures_delta.clear();
    clear
}

/// A Gradient dragged back to where it started has nothing to show: the picture of the earlier drag is cleared, not
/// left on screen until the release.
#[test]
fn a_gradient_dragged_back_to_its_start_clears_its_preview() {
    let mut app = app(800, 400, Tool::Gradient);
    // A half-opaque layer, which the card can't draw exactly, so the preview is the CPU one.
    let id = app.session.active().unwrap().active_layer.unwrap();
    app.session
        .edit("opacity", |doc, _| {
            doc.layer_mut(id).unwrap().opacity = 0.5;
            Ok(())
        })
        .unwrap();
    let c = RECT.center();
    pass(&mut app, vec![Event::PointerMoved(c)]);
    pass(&mut app, vec![button(c, true)]);
    let mut shown = false;
    for step in 1..=3 {
        // A pass a second apart, so the preview's rate limit never holds one back.
        let updates = partial_updates(&mut app, vec![Event::PointerMoved(c + vec2(30.0 * step as f32, 0.0))], 10.0 + f64::from(step));
        shown |= updates.iter().any(|clear| !clear);
    }
    assert!(shown, "the drag showed a preview");
    let updates = partial_updates(&mut app, vec![Event::PointerMoved(c)], 20.0);
    assert!(updates.last().is_some_and(|clear| *clear), "the preview was cleared: {updates:?}");
}

/// A Rectangle dragged in the view becomes a new pixel layer, filled where it was drawn and empty elsewhere.
#[test]
fn a_rectangle_drawn_in_the_view_is_a_new_layer_there() {
    let mut app = app(800, 400, Tool::Rectangle);
    let layers = app.session.documents()[0].doc.walk().len();
    let c = RECT.center();
    drag(&mut app, &[c - vec2(30.0, 20.0), c, c + vec2(30.0, 20.0)]);
    assert_eq!(app.session.documents()[0].doc.walk().len(), layers + 1);
    let [u, v] = latlong_at(c);
    assert!(pixel(&app, u, v)[3] > 0.9, "filled where it was drawn: {:?}", pixel(&app, u, v));
    let [u, v] = latlong_at(pos2(20.0, 20.0));
    assert!(pixel(&app, u, v)[3] < 0.1, "empty elsewhere");
}

/// A shape tool in Path mode places nothing in the view and says why, rather than adding a shape layer.
#[test]
fn a_shape_tool_in_path_mode_places_nothing_in_the_view() {
    let mut app = app(800, 400, Tool::Rectangle);
    app.ui.tool_options.shape_mode = craft::draw::ui::VectorMode::Path;
    let layers = app.session.documents()[0].doc.walk().len();
    let c = RECT.center();
    drag(&mut app, &[c - vec2(30.0, 20.0), c, c + vec2(30.0, 20.0)]);
    assert_eq!(app.session.documents()[0].doc.walk().len(), layers, "no layer added");
    assert!(app.ui.status.contains("360°"), "the status says why: {}", app.ui.status);
}

/// Four clicks with the Pen and a click back on the first point make a closed Work Path, which Make Selection turns
/// into a selection of what it encloses in the view.
#[test]
fn a_pen_path_drawn_in_the_view_selects_what_it_encloses() {
    let mut app = app(800, 400, Tool::Pen);
    let c = RECT.center();
    let corners = [c + vec2(-40.0, -30.0), c + vec2(40.0, -30.0), c + vec2(40.0, 30.0), c + vec2(-40.0, 30.0), c + vec2(-40.0, -30.0)];
    for p in corners {
        drag(&mut app, &[p]);
    }
    let path = app.session.documents()[0].doc.work_path.clone().expect("a work path");
    assert!(path.subpaths.first().is_some_and(|s| s.closed), "closed");
    app.run("path.toSelection", json!({})).unwrap();
    assert!(selected(&app, latlong_at(c)), "inside the path");
    assert!(!selected(&app, latlong_at(pos2(20.0, 20.0))), "not outside it");
}

/// The look-around note shows until the view is first looked around, then stays away.
#[test]
fn looking_around_once_puts_the_look_note_away() {
    let mut app = app(800, 400, Tool::Brush);
    app.session.edit_prefs(|p| {
        p.dialogs.remove(super::LOOK_HINT);
    });
    let c = RECT.center();
    drag(&mut app, &[c]);
    assert!(!crate::dialogs::alerts::dismissed(&app, super::LOOK_HINT), "still showing after a paint click");
    drag_with(&mut app, PointerButton::Middle, false, &[c, c + vec2(30.0, 0.0), c + vec2(60.0, 0.0)]);
    assert!(crate::dialogs::alerts::dismissed(&app, super::LOOK_HINT), "put away by a look around");
}

/// The Navigator's zoom row reads the camera as a zoom and turns a zoom back into the same camera: a narrower view
/// reads as a closer zoom, and a zoom past either end stops at the field of view's limits.
#[test]
fn the_zoom_row_reads_and_sets_the_field_of_view() {
    let (iw, h) = (4096.0, 800.0);
    let wide = SphereView { fov: 120.0, ..SphereView::default() };
    let narrow = SphereView { fov: 30.0, ..SphereView::default() };
    assert!(narrow.zoom(iw, h) > wide.zoom(iw, h));
    for l in [wide, narrow] {
        let back = SphereView::fov_at_zoom(l.zoom(iw, h), iw, h);
        assert!((back - l.fov).abs() < 1e-3, "{} → {back}", l.fov);
    }
    assert!(SphereView::fov_at_zoom(1e9, iw, h) <= narrow.fov && SphereView::fov_at_zoom(1e-9, iw, h) >= wide.fov);
}

/// A Navigator move waits for a stroke in its own document, but one in another document doesn't hold it.
#[test]
fn a_stroke_only_holds_navigator_moves_for_its_own_document() {
    let mut app = app(800, 400, Tool::Brush);
    // A second document, open before the stroke starts.
    app.run("file.new", json!({"width": 800, "height": 400})).unwrap();
    app.sync_views();
    let other = app.session.documents()[1].doc.id;
    let c = RECT.center();
    pass(&mut app, vec![Event::PointerMoved(c)]);
    pass(&mut app, vec![button(c, true)]);
    pass(&mut app, vec![Event::PointerMoved(c + vec2(20.0, 0.0))]);
    assert!(app.view360_stroke.is_some(), "the stroke is being drawn");
    let doc = app.session.documents()[0].doc.id;
    let ctx = app.ctx().clone();
    let before = look(&app);
    let to = SphereView { yaw: before.yaw + 10.0, ..before };
    // For this document: it waits.
    super::note_navigator_move(&ctx, Some(doc), before, to);
    pass(&mut app, vec![]);
    super::take_navigator_move(&mut app, &ctx);
    assert!(super::navigator_move_key(&ctx).is_some(), "the move waits for the stroke");
    // For another document: it is taken (and dropped, as it isn't the active one) at once.
    super::note_navigator_move(&ctx, Some(other), before, to);
    pass(&mut app, vec![]);
    super::take_navigator_move(&mut app, &ctx);
    assert!(super::navigator_move_key(&ctx).is_none(), "the stroke in another document doesn't hold it");
}

/// The front guide of Rotate Panorama stays drawn in a narrow, tall canvas, where neighbouring samples are far
/// apart in height.
#[test]
fn the_front_guide_survives_a_narrow_canvas() {
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(48.0, 1600.0));
    let vp = photocraft_engine::equirect::ViewProjection::new(photocraft_engine::equirect::Camera { yaw: 0.0, pitch: 0.0, fov: 8.0 }, 48.0, 1600.0);
    let runs = super::guide_runs(rect, 1.0, &vp);
    assert!(
        runs.iter().any(|r| r.len() > 10 && r.iter().all(|p| (p.x - 24.0).abs() < 1.0)),
        "a long run down the middle: {:?}",
        runs.iter().map(Vec::len).collect::<Vec<_>>()
    );
}
