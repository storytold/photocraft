//! Helpers of the refusal-alert tests: a document with a painted layer, a stroke, and the alerts it opened. The alert
//! is opened once through `dialogs::alerts::alert`, so a second press while it is open adds none.

use egui::Modifiers;
use serde_json::json;

use super::*;
use crate::canvas::{ToolEvent, tool_event};

/// A 64 × 64 document with a painted layer active, black foreground, `tool`.
pub(in crate::tools) fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#dc1e1e"})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#000000"})).unwrap();
    app.ui.tool = tool;
    app.sync_views();
    app
}

pub(super) fn active(app: &PhotocraftApp) -> u64 {
    app.session.active().unwrap().active_layer.unwrap().0
}

pub(in crate::tools) fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

/// A press, a short drag and the release with the active tool.
pub(in crate::tools) fn stroke(app: &mut PhotocraftApp) {
    tool_event(app, ToolEvent::Down { x: 20.0, y: 32.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Move { x: 44.0, y: 32.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: 44.0, y: 32.0 }, Modifiers::NONE);
}

/// The messages of the open framework alerts.
pub(in crate::tools) fn alerts(app: &PhotocraftApp) -> Vec<String> {
    app.framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string)).collect()
}

pub(in crate::tools) fn refused(app: &mut PhotocraftApp, want: &str) {
    let before = steps(app);
    stroke(app);
    assert_eq!(alerts(app), [want], "the alert, once");
    assert_eq!(steps(app), before, "nothing painted, no History step");
    let id = app.framework.dialogs.open_dialogs().first().map(|d| d.id).unwrap();
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
    assert!(alerts(app).is_empty(), "OK closes the alert");
}

/// [`app`] with a video layer active whose clip starts at frame 2, and the playhead at frame 0.
fn app_before_clip(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = app(tool);
    app.run("timeline.create", json!({"duration": 4, "fps": 30})).unwrap();
    app.run("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
    app.session
        .edit("Move Clip", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().video.as_mut().unwrap().start = 2;
            Ok(())
        })
        .unwrap();
    app
}

/// Before a video layer's clip starts no frame would keep a stroke (#31263). Its mask still takes one.
#[test]
fn a_press_before_a_clip_starts_is_refused_in_the_status_bar() {
    use photocraft_engine::video_cmds::NOT_STARTED;
    let mut app = app_before_clip(Tool::Brush);
    let before = steps(&app);
    stroke(&mut app);
    assert_eq!((app.ui.status.as_str(), steps(&app)), (NOT_STARTED, before));
    assert!(alerts(&app).is_empty(), "{:?}", alerts(&app));

    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    stroke(&mut app);
    assert_eq!(steps(&app), before + 2, "the mask and the stroke on it");

    app.run("layer.layerMask.delete", json!({})).unwrap();
    app.run("timeline.setFrame", json!({"frame": 2})).unwrap();
    let before = steps(&app);
    stroke(&mut app);
    assert_eq!(steps(&app), before + 1, "painted once the clip has started");
}

/// Past the end of a clip the press says so in an alert (#27131), not that the layer is hidden. Its mask still takes a
/// stroke, and the ⌥-click that picks a colour goes on.
#[test]
fn a_press_past_the_end_of_a_clip_shows_the_playhead_alert() {
    use photocraft_engine::video_cmds::PAST_CLIP_END;
    for tool in [Tool::Brush, Tool::Eraser, Tool::Dodge, Tool::PatternStamp, Tool::Remove] {
        let mut app = app_before_clip(tool);
        app.ui.tool_options.remove_new_layer = false;
        app.session
            .edit("Shorten Clip", |doc, active| {
                let video = doc.layer_mut(active.unwrap()).unwrap().video.as_mut().unwrap();
                (video.start, _) = (0, video.frames.drain(2..));
                Ok(())
            })
            .unwrap();
        app.run("timeline.setFrame", json!({"frame": 2})).unwrap();
        let before = steps(&app);
        stroke(&mut app);
        assert_eq!((alerts(&app), steps(&app)), (vec![PAST_CLIP_END.to_owned()], before), "{tool:?}");
    }
    let mut app = app_before_clip(Tool::Brush);
    app.session
        .edit("Shorten Clip", |doc, active| {
            let video = doc.layer_mut(active.unwrap()).unwrap().video.as_mut().unwrap();
            (video.start, _) = (0, video.frames.drain(2..));
            Ok(())
        })
        .unwrap();
    app.run("timeline.setFrame", json!({"frame": 2})).unwrap();
    tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 32.0, pressure: 1.0 }, Modifiers::ALT);
    tool_event(&mut app, ToolEvent::Up { x: 20.0, y: 32.0 }, Modifiers::ALT);
    assert!(alerts(&app).is_empty(), "{:?}", alerts(&app));
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    let before = steps(&app);
    stroke(&mut app);
    assert_eq!((alerts(&app).is_empty(), steps(&app)), (true, before + 1), "the stroke on the mask");
}

/// Before the clip starts, a press that leaves the layer's pixels alone goes on: a Remove stroke into a new layer, and
/// the Alt-click that picks a colour, a source or the Mixer Brush's paint.
#[test]
fn a_press_before_a_clip_starts_that_paints_no_frame_goes_on() {
    let alt_tools = [Tool::Brush, Tool::MixerBrush, Tool::CloneStamp, Tool::Healing];
    let presses = alt_tools.map(|tool| (tool, Modifiers::ALT, false)).into_iter().chain([(Tool::Remove, Modifiers::NONE, true)]);
    for (tool, mods, new_layer) in presses {
        let mut app = app_before_clip(tool);
        app.ui.tool_options.remove_new_layer = new_layer;
        app.ui.status.clear();
        tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 32.0, pressure: 1.0 }, mods);
        tool_event(&mut app, ToolEvent::Up { x: 20.0, y: 32.0 }, mods);
        assert!(!app.ui.status_error, "{tool:?}: {}", app.ui.status);
        assert!(alerts(&app).is_empty(), "{tool:?}: {:?}", alerts(&app));
    }
    let mut app = app_before_clip(Tool::Remove);
    app.ui.tool_options.remove_new_layer = false;
    stroke(&mut app);
    assert_eq!(app.ui.status, photocraft_engine::video_cmds::NOT_STARTED);
}

/// A Remove stroke that only builds the pending brushed area runs no command, so there is nothing to refuse yet.
#[test]
fn a_remove_press_that_only_builds_the_pending_area_goes_on_before_a_clip_starts() {
    let pending = [(false, false, Modifiers::NONE), (true, true, Modifiers::NONE), (true, false, Modifiers::ALT)];
    for (after_each_stroke, subtract, mods) in pending {
        let mut app = app_before_clip(Tool::Remove);
        app.ui.tool_options.remove_new_layer = false;
        app.ui.tool_options.remove_after_each_stroke = after_each_stroke;
        app.ui.tool_options.remove_subtract = subtract;
        app.ui.status.clear();
        tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 32.0, pressure: 1.0 }, mods);
        assert!(!app.ui.status_error, "{after_each_stroke} {subtract} {mods:?}: {}", app.ui.status);
        assert!(alerts(&app).is_empty(), "{:?}", alerts(&app));
    }
}

/// The Remove tool fills the layer's pixels although its mask is selected (#32972), so the press itself is refused.
#[test]
fn a_remove_press_with_the_mask_selected_is_refused_before_a_clip_starts() {
    let mut app = app_before_clip(Tool::Remove);
    app.ui.tool_options.remove_new_layer = false;
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.ui.status.clear();
    tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 32.0, pressure: 1.0 }, Modifiers::NONE);
    assert_eq!(app.ui.status, photocraft_engine::video_cmds::NOT_STARTED);
}
