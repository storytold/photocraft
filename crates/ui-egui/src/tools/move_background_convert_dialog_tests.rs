use craft::behavior::geometry::SnapKind;
use craft::ui::dialog::{HostedAlert, StackDialog};
use egui::{Key, Modifiers};
use serde_json::json;

use super::{BackgroundTarget, MESSAGE, background_target};
use crate::canvas::{ToolEvent, testing, tool_event, tool_event_response};
use crate::dialogs::alerts;
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

fn app(depth: u32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 80, "height": 60, "mode": "rgb", "depth": depth, "background": "white"})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = false;
    app.ui.extras.snap = false;
    app
}

fn drag_until_held(app: &mut PhotocraftApp) -> Option<craft::ui::canvas::ToolReadout> {
    tool_event(app, ToolEvent::Down { x: 20.0, y: 20.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event_response(app, ToolEvent::Move { x: 42.0, y: 29.0, pressure: 1.0 }, Modifiers::NONE).readout
}

fn release(app: &mut PhotocraftApp) {
    tool_event(app, ToolEvent::Up { x: 42.0, y: 29.0 }, Modifiers::NONE);
}

#[test]
fn the_background_drag_reads_the_offset_then_enter_converts_without_moving() {
    for depth in [8, 32] {
        let mut app = app(depth);
        let state = app.session.active().unwrap();
        let background = state.doc.background().unwrap();
        let (bounds, before) = (background.surface().unwrap().content_bounds(), state.history.past_len());
        let readout = drag_until_held(&mut app).expect("the held drag has the ordinary offset readout");
        assert_eq!(readout.rows.into_iter().map(|(_, value)| value).collect::<Vec<_>>(), ["22 px", "9 px"]);
        assert!(alerts::prompt_tagged::<BackgroundTarget>(&app).is_none(), "the prompt waits for release");
        release(&mut app);
        assert!(alerts::prompt_tagged::<BackgroundTarget>(&app).is_some());
        assert_eq!(app.session.active().unwrap().history.past_len(), before, "release makes no document edit");

        testing::key(&mut app, Key::Enter, Modifiers::NONE);
        let state = app.session.active().unwrap();
        assert!(state.doc.background().is_none(), "the default action converts the Background");
        let converted = state.active_layer.expect("the conversion selects its normal layer");
        assert_eq!(state.doc.layer(converted).unwrap().surface().unwrap().content_bounds(), bounds);
        assert_eq!(state.history.past_len(), before + 1);
    }
}

/// #24802: Auto-Select skips the locked Background, yet a drag on the only Background still offers the conversion
/// instead of the locked-only marquee, and a click keeps it selected.
#[test]
fn with_auto_select_the_only_background_still_offers_the_conversion() {
    let mut app = app(8);
    app.ui.tool_options.move_auto_select = true;
    let background = app.session.active().unwrap().doc.background().unwrap().id;
    testing::click(&mut app, [20.0, 20.0], Modifiers::NONE);
    assert_eq!(app.session.active().unwrap().active_layer, Some(background), "a click keeps the Background selected");

    let before = app.session.active().unwrap().history.past_len();
    assert!(drag_until_held(&mut app).is_some(), "the held drag has the offset readout");
    release(&mut app);
    assert!(alerts::prompt_tagged::<BackgroundTarget>(&app).is_some());
    testing::key(&mut app, Key::Enter, Modifiers::NONE);
    let state = app.session.active().unwrap();
    assert!(state.doc.background().is_none(), "the default action converts the Background");
    assert_eq!(state.history.past_len(), before + 1);
}

#[test]
fn returning_to_the_press_lines_the_background_up_without_a_pull_or_a_move() {
    for snap in [true, false] {
        let mut app = app(8);
        app.ui.extras.snap = snap;
        app.ui.view.snap_to.layers = true;
        app.ui.view.snap_to.document_bounds = false;
        app.ui.view.snap_to.grid = false;
        app.ui.view.snap_to.guides = false;
        app.ui.view.show.smart_guides = true;
        app.ui.views[0].zoom = 1.0;
        app.ui.views[0].clear_pending();
        testing::shown(&mut app);
        assert_eq!(app.current_zoom(), 1.0);

        let state = app.session.active().unwrap();
        let doc = state.doc.clone();
        let before = state.history.past_len();
        assert!(drag_until_held(&mut app).is_some(), "the drag first leaves the press");
        let back = tool_event_response(&mut app, ToolEvent::Move { x: 22.0, y: 22.0, pressure: 1.0 }, Modifiers::NONE);
        let readout = back.readout.expect("the drag still has its readout on the way back");
        // The start position marks an exact match and does not pull (#28344).
        assert_eq!(readout.rows.into_iter().map(|(_, value)| value).collect::<Vec<_>>(), ["2 px", "2 px"], "Snap={snap}");
        assert!(!back.snapped.iter().any(|line| line.kind == SnapKind::LayerEdge), "Snap={snap}");
        let exact = tool_event_response(&mut app, ToolEvent::Move { x: 20.0, y: 20.0, pressure: 1.0 }, Modifiers::NONE);
        assert_eq!(exact.snapped.iter().any(|line| line.kind == SnapKind::LayerEdge), snap, "Snap={snap}");
        assert!(app.canvas_tools.mover.offset().is_none(), "the drag has no pixel preview offset");
        assert!(app.canvas_tools.mover.layer_drag().is_none(), "the drag cannot transfer a layer");
        assert!(alerts::prompt_tagged::<BackgroundTarget>(&app).is_none(), "the prompt waits for release");

        tool_event(&mut app, ToolEvent::Up { x: 22.0, y: 22.0 }, Modifiers::NONE);
        assert!(alerts::prompt_tagged::<BackgroundTarget>(&app).is_some());
        let state = app.session.active().unwrap();
        assert!(std::sync::Arc::ptr_eq(&state.doc, &doc), "the Background is untouched while awaiting confirmation");
        assert_eq!(state.history.past_len(), before);
    }
}

#[test]
fn clicking_or_canceling_the_conversion_keeps_the_background_and_history() {
    let mut app = app(8);
    let doc = app.session.active().unwrap().doc.clone();
    let before = app.session.active().unwrap().history.past_len();
    testing::click(&mut app, [20.0, 20.0], Modifiers::NONE);
    assert!(alerts::prompt_tagged::<BackgroundTarget>(&app).is_none());

    let _ = drag_until_held(&mut app);
    release(&mut app);
    assert!(alerts::prompt_tagged::<BackgroundTarget>(&app).is_some());
    testing::key(&mut app, Key::Escape, Modifiers::NONE);
    let state = app.session.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&state.doc, &doc));
    assert_eq!(state.history.past_len(), before);
}

fn app_with_background_below_another_layer(zoom: f32) -> Box<PhotocraftApp> {
    let mut app = app(8);
    let id = app.session.active().unwrap().doc.background().unwrap().id;
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.select", json!({"layer": id})).unwrap();
    let view = &mut app.ui.views[0];
    view.zoom = zoom;
    view.clear_pending();
    testing::shown(&mut app);
    assert_eq!(app.current_zoom(), zoom);
    app
}

#[test]
fn a_background_under_another_layer_keeps_the_existing_lock_alert() {
    let mut app = app_with_background_below_another_layer(0.75);
    let before = app.session.active().unwrap().history.past_len();
    assert!(drag_until_held(&mut app).is_none());
    let alert = app.framework.dialogs.get::<HostedAlert>().unwrap().json_fields().unwrap();
    assert_eq!(alert["message"], MESSAGE);
    release(&mut app);
    assert!(alerts::prompt_tagged::<BackgroundTarget>(&app).is_none());
    assert_eq!(app.session.active().unwrap().history.past_len(), before);
}

#[test]
fn a_background_under_another_layer_at_actual_size_shows_the_lock_alert_on_release() {
    let mut app = app_with_background_below_another_layer(1.0);
    let before = app.session.active().unwrap().history.past_len();
    assert!(drag_until_held(&mut app).is_none());
    assert!(app.framework.dialogs.get::<HostedAlert>().is_none(), "the lock alert waits for release");

    release(&mut app);
    let alert = app.framework.dialogs.get::<HostedAlert>().unwrap().json_fields().unwrap();
    assert_eq!(alert["message"], MESSAGE);
    assert!(alerts::prompt_tagged::<BackgroundTarget>(&app).is_none());
    assert_eq!(app.session.active().unwrap().history.past_len(), before);
}

#[test]
fn confirming_after_a_document_edit_does_not_convert_a_stale_target() {
    let mut app = app(8);
    let _ = drag_until_held(&mut app);
    release(&mut app);
    assert!(alerts::prompt_tagged::<BackgroundTarget>(&app).is_some());
    app.session.execute("layer.new.layer", json!({})).unwrap();
    let before = app.session.active().unwrap().history.past_len();
    testing::key(&mut app, Key::Enter, Modifiers::NONE);
    let state = app.session.active().unwrap();
    assert!(state.doc.background().is_some());
    assert_eq!(state.history.past_len(), before);
}

#[test]
fn confirming_after_a_pixel_edit_does_not_convert_the_still_eligible_background() {
    let mut app = app(8);
    let original = background_target(&app).expect("the original Background is eligible");
    let state = app.session.active().unwrap();
    let original_pixel = state.doc.background().unwrap().surface().unwrap().pixel(20, 20);
    let before = state.history.past_len();

    let _ = drag_until_held(&mut app);
    release(&mut app);
    assert!(alerts::prompt_tagged::<BackgroundTarget>(&app).is_some());
    app.session.execute("image.adjustments.invert", json!({})).unwrap();

    let edited = background_target(&app).expect("the pixel edit preserves Background eligibility");
    assert_eq!((edited.document, edited.layer), (original.document, original.layer));
    assert_ne!(edited.revision, original.revision);
    let state = app.session.active().unwrap();
    let edited_pixel = state.doc.background().unwrap().surface().unwrap().pixel(20, 20);
    assert_ne!(edited_pixel, original_pixel);
    assert_eq!(state.history.past_len(), before + 1);
    assert!(alerts::prompt_tagged::<BackgroundTarget>(&app).is_some());

    testing::key(&mut app, Key::Enter, Modifiers::NONE);
    assert_eq!(background_target(&app), Some(edited), "the stale prompt leaves the eligible Background untouched");
    let state = app.session.active().unwrap();
    assert_eq!(state.doc.background().unwrap().surface().unwrap().pixel(20, 20), edited_pixel);
    assert_eq!(state.history.past_len(), before + 1);
}
