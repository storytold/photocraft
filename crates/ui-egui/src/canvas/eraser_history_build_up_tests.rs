use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, display_doc, testing, tool_event};
use crate::state::Tool;
use craft::keymap::Mods;
use craft::ui::runtime::windows::WindowHost;
use egui::Modifiers;
use serde_json::json;

const COLOUR: [i32; 2] = [35, 35];
const ALPHA_DOWN: [i32; 2] = [115, 35];
const ALPHA_UP: [i32; 2] = [195, 35];

fn setup(build_up: bool, hardness: f32, opacity: f32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    testing::still_clock(&mut app);
    app.run("file.new", json!({"width": 232, "height": 72, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Top"})).unwrap();
    let place = |app: &mut PhotocraftApp, [x, y]: [i32; 2], color: &str| {
        app.run("paint.stroke", json!({"points": [[x, y]], "brush": {"size": 64, "hardness": 1, "smoothing": {"amount": 0}}, "color": color})).unwrap();
    };
    place(&mut app, COLOUR, "#0000ff");
    place(&mut app, ALPHA_UP, "#0000ff");
    let snapshot = app.run("history.newSnapshot", json!({"name": "Blue"})).unwrap()["snapshot"].clone();
    app.run("history.setSource", json!({"snapshot": snapshot})).unwrap();
    app.run("select.all", json!({})).unwrap();
    app.run("edit.clear", json!({})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    place(&mut app, COLOUR, "#00c800");
    place(&mut app, ALPHA_DOWN, "#00c800");
    app.ui.tool = Tool::Eraser;
    app.ui.tool_options.erase_to_history = true;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.run(
        "tools.setBrush",
        json!({"brush": {"size": 40, "hardness": hardness, "flow": 0.1, "opacity": opacity, "buildUp": build_up, "smoothing": {"amount": 0}}}),
    )
    .unwrap();
    app
}

fn press(app: &mut PhotocraftApp, [x, y]: [i32; 2], mods: Modifiers) {
    tool_event(app, ToolEvent::Down { x: f64::from(x), y: f64::from(y), pressure: 1.0 }, mods);
}

fn release(app: &mut PhotocraftApp, [x, y]: [i32; 2], mods: Modifiers) {
    tool_event(app, ToolEvent::Up { x: f64::from(x), y: f64::from(y) }, mods);
}

fn hold(app: &mut PhotocraftApp, tenths: usize) {
    for _ in 0..tenths {
        app.canvas_tools.frames.as_mut().unwrap().advance(0.1);
        testing::frame(app);
    }
}

fn move_in_next_frame(app: &mut PhotocraftApp, at: [i32; 2], seconds: f64) {
    let pos = testing::to_screen(app, at.map(f64::from));
    let host = WindowHost::of(app.ctx());
    host.inject_move(egui::ViewportId::ROOT, pos, Mods::NONE, 0.0);
    app.canvas_tools.frames.as_mut().unwrap().advance(seconds);
    testing::frame(app);
    assert!(host.injected_idle());
}

fn shown(app: &mut PhotocraftApp, [x, y]: [i32; 2]) -> [f32; 4] {
    let id = app.session.active().unwrap().active_layer.unwrap();
    display_doc(app, 0).0.layer(id).unwrap().surface().unwrap().rgba(x, y)
}

#[test]
fn held_history_eraser_restores_colour_and_alpha_before_one_history_commit() {
    let mut app = setup(true, 1.0, 1.0);
    for (at, channel, compare) in [(COLOUR, 2, 1.0), (ALPHA_DOWN, 3, 0.0), (ALPHA_UP, 3, 1.0)] {
        let steps = app.session.active().unwrap().history.past_len();
        let before = shown(&mut app, at);
        assert_ne!(before[channel], compare, "{at:?} must differ from the source");
        press(&mut app, at, Modifiers::NONE);
        let click = shown(&mut app, at);
        hold(&mut app, 10);
        let short = shown(&mut app, at);
        hold(&mut app, 30);
        let long = shown(&mut app, at);
        let distance = |pixel: [f32; 4]| (pixel[channel] - compare).abs();
        assert!(distance(short) < distance(click) * 0.7, "{at:?}: {click:?} -> {short:?}");
        assert!(distance(long) < distance(short) * 0.4, "{at:?}: {short:?} -> {long:?}");
        assert_eq!(app.session.active().unwrap().history.past_len(), steps);
        release(&mut app, at, Modifiers::NONE);
        assert!(app.retouch_from_live, "the release can take the live stroke's pixels");
        let st = app.session.active().unwrap();
        assert_eq!(st.history.past_len(), steps + 1);
        assert_eq!(st.history.undo_label(), Some("History Eraser"));
        assert_eq!(shown(&mut app, at), long);
    }

    let committed = app.session.active().unwrap().doc.clone();
    let params = app.session.journal.iter().rev().find(|(id, _)| id == "paint.historyBrush").unwrap().1.clone();
    app.run("edit.undo", json!({})).unwrap();
    let replay = app.run("paint.historyBrush", params).unwrap();
    assert_ne!(replay["fromLive"].as_bool(), Some(true));
    assert!(*app.session.active().unwrap().doc == *committed, "direct replay restores the same image");
}

#[test]
fn held_soft_history_eraser_respects_opacity_and_alt_inverts_the_checkbox() {
    let mut app = setup(true, 0.0, 0.5);
    let edge = [COLOUR[0] + 16, COLOUR[1]];
    press(&mut app, COLOUR, Modifiers::NONE);
    let click = shown(&mut app, edge)[2];
    hold(&mut app, 40);
    let short = shown(&mut app, COLOUR)[2];
    let soft_edge = shown(&mut app, edge)[2];
    hold(&mut app, 40);
    let long = shown(&mut app, COLOUR)[2];
    assert!(soft_edge > click && soft_edge < short, "{click}, {soft_edge}, {short}");
    assert!((0.48..=0.51).contains(&short) && (long - short).abs() <= 2.0 / 255.0, "{short}, {long}");
    release(&mut app, COLOUR, Modifiers::NONE);
    app.run("edit.undo", json!({})).unwrap();

    app.ui.tool_options.erase_to_history = false;
    press(&mut app, COLOUR, Modifiers::ALT);
    hold(&mut app, 80);
    assert_eq!(shown(&mut app, COLOUR)[2], long);
    release(&mut app, COLOUR, Modifiers::ALT);
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("History Eraser"));
}

#[test]
fn history_eraser_without_build_up_ignores_the_hold() {
    let mut app = setup(false, 1.0, 1.0);
    press(&mut app, COLOUR, Modifiers::NONE);
    let click = shown(&mut app, COLOUR);
    assert!(click[2] > 0.0);
    hold(&mut app, 10);
    assert_eq!(shown(&mut app, COLOUR), click);
    release(&mut app, COLOUR, Modifiers::NONE);
    assert_eq!(shown(&mut app, COLOUR), click);
}

#[test]
fn moving_history_eraser_samples_keep_distance_spacing() {
    let mut app = setup(true, 1.0, 1.0);
    let mut stroke = json!({"eraseToHistory": true, "flow": 10, "points": [[25, 35, 1], [35, 35, 1], [45, 35, 1]]});
    app.run("paint.historyBrush", stroke.clone()).unwrap();
    let before = app.session.active().unwrap().doc.clone();
    app.run("edit.undo", json!({})).unwrap();
    stroke["points"] = json!([[25, 35, 1, 0, 0, 0, 0], [35, 35, 1, 0, 0, 0, 500], [45, 35, 1, 0, 0, 0, 1000]]);
    app.run("paint.historyBrush", stroke).unwrap();
    assert!(*app.session.active().unwrap().doc == *before, "timestamps on moving samples cannot add dabs");
}

#[test]
fn moving_history_eraser_frames_do_not_deposit_held_dabs() {
    let mut app = setup(true, 1.0, 1.0);
    let start = [20, 35];
    let end = [60, 35];
    let drag = |app: &mut PhotocraftApp, seconds| {
        press(app, start, Modifiers::NONE);
        for x in [30, 40, 50, 60] {
            move_in_next_frame(app, [x, 35], seconds);
        }
        release(app, end, Modifiers::NONE);
    };
    drag(&mut app, 0.0);
    let fast = app.session.active().unwrap().doc.clone();
    app.run("edit.undo", json!({})).unwrap();
    drag(&mut app, 0.2);
    assert!(*app.session.active().unwrap().doc == *fast, "elapsed time between delivered moves cannot add dabs");
}

#[test]
fn a_smoothed_history_eraser_can_hold_and_then_move() {
    for catch_up in [false, true] {
        let mut app = setup(true, 1.0, 1.0);
        app.run("tools.setBrush", json!({"brush": {"smoothing": {"amount": 0.35, "catchUp": catch_up, "catchUpOnEnd": false}}})).unwrap();
        let start = [15, 35];
        let later = [56, 35];
        press(&mut app, start, Modifiers::NONE);
        let click = shown(&mut app, start)[2];
        hold(&mut app, 10);
        assert!(shown(&mut app, start)[2] > click + 0.2, "catch-up {catch_up}: the brush gets stronger while held");
        assert_eq!(shown(&mut app, later)[2], 0.0);
        for x in [25, 38, 50, 62] {
            move_in_next_frame(&mut app, [x, 35], 0.2);
        }
        assert!(shown(&mut app, later)[2] > 0.0, "catch-up {catch_up}: moving paint continues after a hold");
        release(&mut app, [62, 35], Modifiers::NONE);
        assert!(app.retouch_from_live);
    }
}

#[test]
fn history_eraser_builds_up_at_the_pointer_after_a_flick_only_with_stroke_catch_up() {
    let end = [60, 35];
    for (catch_up, pulled_string) in [(true, false), (false, false), (true, true)] {
        let mut app = setup(true, 1.0, 1.0);
        let smoothing = json!({"amount": 0.8, "catchUp": catch_up, "catchUpOnEnd": false, "pulledString": pulled_string});
        app.run("tools.setBrush", json!({"brush": {"smoothing": smoothing}})).unwrap();
        press(&mut app, [10, 35], Modifiers::NONE);
        move_in_next_frame(&mut app, end, 0.1);
        let before = shown(&mut app, end)[2];
        assert_eq!(before, 0.0, "the smoothed tip still trails the pointer");
        hold(&mut app, 15);
        let restored = shown(&mut app, end)[2];
        assert_eq!(restored > before, catch_up && !pulled_string, "catch-up {catch_up}, pulled string {pulled_string}");
        release(&mut app, end, Modifiers::NONE);
    }
}

#[test]
fn pulled_string_history_eraser_builds_up_at_rest() {
    let mut app = setup(true, 1.0, 1.0);
    app.run("tools.setBrush", json!({"brush": {"smoothing": {"amount": 0.35, "pulledString": true}}})).unwrap();
    press(&mut app, COLOUR, Modifiers::NONE);
    let click = shown(&mut app, COLOUR)[2];
    hold(&mut app, 10);
    assert!(shown(&mut app, COLOUR)[2] > click + 0.2);
    release(&mut app, COLOUR, Modifiers::NONE);
    assert!(app.retouch_from_live);
}

#[test]
fn a_smoothed_history_eraser_uses_pressure_changes_while_stationary() {
    let mut app = setup(true, 1.0, 1.0);
    app.run("tools.setBrush", json!({"brush": {"pressureSize": true, "smoothing": {"amount": 0.35, "catchUp": true, "catchUpOnEnd": false}}})).unwrap();
    let edge = [COLOUR[0] + 10, COLOUR[1]];
    let [x, y] = COLOUR.map(f64::from);
    tool_event(&mut app, ToolEvent::Down { x, y, pressure: 0.2 }, Modifiers::NONE);
    hold(&mut app, 5);
    assert_eq!(shown(&mut app, edge)[2], 0.0, "a lightly pressed tip does not reach the edge");
    tool_event(&mut app, ToolEvent::Move { x, y, pressure: 0.8 }, Modifiers::NONE);
    hold(&mut app, 6);
    assert!(shown(&mut app, edge)[2] > 0.0, "pressing harder without moving widens the restored area");

    let end = [65, COLOUR[1]];
    tool_event(&mut app, ToolEvent::Move { x: f64::from(end[0]), y, pressure: 0.2 }, Modifiers::NONE);
    assert!(shown(&mut app, [60, COLOUR[1]])[2] > 0.0, "movement smooths from the pressure reached during the hold");
    release(&mut app, end, Modifiers::NONE);
    assert!(app.retouch_from_live);

    let committed = app.session.active().unwrap().doc.clone();
    let params = app.session.journal.iter().rev().find(|(id, _)| id == "paint.historyBrush").unwrap().1.clone();
    app.run("edit.undo", json!({})).unwrap();
    app.run("paint.historyBrush", params).unwrap();
    assert!(*app.session.active().unwrap().doc == *committed, "direct replay preserves pressure changes");
}

#[test]
fn only_the_primary_canvas_repeats_a_held_history_eraser() {
    use crate::canvas::{document_display::CanvasHost, tools::after_run};

    let mut app = setup(true, 1.0, 1.0);
    press(&mut app, COLOUR, Modifiers::NONE);
    let mut tools = std::mem::take(&mut app.canvas_tools);
    let count = |tools: &crate::canvas::tools::CanvasTools| tools.paint.stroke.as_ref().unwrap().points.len();
    let pressed = count(&tools);
    app.ctx().input_mut(|i| i.time += 0.1);
    let response = Default::default();
    after_run(&mut app, &mut tools, CanvasHost { idx: 0, window: Some(1), view: 0 }, &response, None);
    assert_eq!(count(&tools), pressed);
    after_run(&mut app, &mut tools, CanvasHost::main(0), &response, None);
    assert!(count(&tools) > pressed);
    app.canvas_tools = tools;
    release(&mut app, COLOUR, Modifiers::NONE);
}

/// With Use Tablet Pressure off the drag has no pen data. A timed commit says so, and Brush Pose
/// sizes its dabs; the others send supplied pressure. The preview shows either as committed.
#[test]
fn a_history_stroke_without_pen_data_commits_the_dabs_it_previews() {
    for (tool, build_up) in [(Tool::Eraser, false), (Tool::Eraser, true), (Tool::HistoryBrush, false)] {
        let mut app = setup(build_up, 1.0, 1.0);
        app.run("prefs.set", json!({"path": "tools.useTabletPressure", "value": false})).unwrap();
        app.ui.tool = tool;
        crate::paint_mouse::sync_tool_brush(&mut app);
        let pose = json!({"enabled": true, "pressure": 0.5, "overridePressure": false});
        app.run("tools.setBrush", json!({"brush": {"size": 40, "hardness": 1, "buildUp": build_up, "pressureSize": true, "pose": pose}})).unwrap();
        press(&mut app, COLOUR, Modifiers::NONE);
        move_in_next_frame(&mut app, [50, 35], 0.1);
        move_in_next_frame(&mut app, [65, 35], 0.1);
        let preview = display_doc(&mut app, 0).0;
        release(&mut app, [65, 35], Modifiers::NONE);
        assert!(app.retouch_from_live, "{tool:?}, build-up {build_up}: the release takes the preview's pixels");
        let done = app.session.active().unwrap().doc.clone();
        let id = app.session.active().unwrap().active_layer.unwrap();
        let px = |d: &photocraft_doc::Document, x, y| d.layer(id).unwrap().surface().unwrap().rgba(x, y);
        assert!((0..72).all(|y| (0..232).all(|x| px(&done, x, y) == px(&preview, x, y))), "{tool:?}, build-up {build_up}");
    }
}

#[test]
fn untimed_history_eraser_tips_record_only_position_and_pressure() {
    for mode in ["pencil", "block"] {
        let mut app = setup(true, 1.0, 1.0);
        app.ui.tool_options.eraser_mode = mode.into();
        press(&mut app, COLOUR, Modifiers::NONE);
        move_in_next_frame(&mut app, [50, 35], 0.1);
        release(&mut app, [50, 35], Modifiers::NONE);
        let (_, params) = app.session.journal.iter().rev().find(|(id, _)| id == "paint.historyBrush").unwrap();
        assert_eq!(params[mode], true);
        assert_eq!(params["brush"]["buildUp"], true);
        let points = params["points"].as_array().unwrap();
        assert!(points.len() > 1 && points.iter().all(|p| p.as_array().unwrap().len() == 3), "{mode}: {points:?}");
    }
}
