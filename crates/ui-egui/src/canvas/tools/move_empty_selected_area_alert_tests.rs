//! #27188: moving a selection that covers only transparent pixels of the active layer opens an alert at the press (or
//! the arrow key) and changes nothing. Measured in the reference application for a Ctrl-drag and a Ctrl+Alt-drag with
//! the Rectangular Marquee, a drag, an Alt-drag, a click and an arrow key with the Move tool; a targeted mask moves.

use egui::Modifiers;
use photocraft_doc::LayerId;
use photocraft_engine::float_cmds::{EMPTY_AREA_ERROR, floating};
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

const SELECTED: Rect = Rect { x0: 10, y0: 10, x1: 40, y1: 40 };

/// A white document with a new layer active that is empty but for `painted`, [`SELECTED`] selected, `tool` picked.
fn app(tool: Tool, painted: Option<Rect>) -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 100, "height": 80})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.sync_views();
    app.ui.tool = tool;
    app.ui.tool_options.move_auto_select = false;
    app.ui.panels.context_task_bar = false;
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].center = [50.0, 40.0];
    app.ui.views[0].clear_pending();
    let id = app.session.active().unwrap().active_layer.unwrap();
    if let Some(rect) = painted {
        app.session
            .edit("paint", |doc, _| {
                doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(rect, &[1.0, 0.0, 0.0, 1.0]);
                Ok(())
            })
            .unwrap();
    }
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 30, "height": 30})).unwrap();
    (app, id)
}

/// The messages of the open alerts, which stay open.
fn alerts(app: &mut PhotocraftApp) -> Vec<String> {
    use craft::ui::dialog::StackDialog;
    let dialogs = &mut app.framework.dialogs;
    let ids: Vec<_> = dialogs.stack().ids().collect();
    let message = |id| dialogs.get_by_id::<craft::ui::dialog::HostedAlert>(id)?.json_fields()?.get("message")?.as_str().map(String::from);
    ids.into_iter().filter_map(message).collect()
}

/// Every pixel of layer `id`, row by row.
fn pixels(app: &PhotocraftApp, id: LayerId) -> Vec<[f32; 4]> {
    let surface = app.session.active().unwrap().doc.layer(id).unwrap().surface().unwrap();
    (0..80).flat_map(|y| (0..100).map(move |x| (x, y))).map(|(x, y)| surface.rgba(x, y)).collect()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn selected(app: &PhotocraftApp) -> Rect {
    app.session.active().unwrap().doc.selection.as_ref().unwrap().content_bounds()
}

fn press(app: &mut PhotocraftApp, mods: Modifiers) {
    crate::canvas::testing::shown(app);
    tool_event(app, ToolEvent::Down { x: 25.0, y: 25.0, pressure: 1.0 }, mods);
}

/// Drags on and releases; whether the selection's outline was shown away from its place during the drag.
fn drag_on(app: &mut PhotocraftApp, mods: Modifiers) -> bool {
    tool_event(app, ToolEvent::Move { x: 35.0, y: 30.0, pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Move { x: 45.0, y: 35.0, pressure: 1.0 }, mods);
    let followed = crate::canvas::tools::selection::shown_offset(app).is_some_and(|offset| offset != (0, 0));
    tool_event(app, ToolEvent::Up { x: 45.0, y: 35.0 }, mods);
    followed
}

fn arrow(app: &mut PhotocraftApp) {
    let mods = craft::keymap::Mods::from_egui(&Modifiers::NONE, craft::keymap::Platform::current());
    assert!(crate::move_mods::arrow_key(app, egui::vec2(1.0, 0.0), mods, 0.0, false));
}

/// The drags that move the selected pixels.
fn drags() -> [(Tool, Modifiers); 4] {
    [
        (Tool::RectMarquee, Modifiers::COMMAND),
        (Tool::RectMarquee, Modifiers::COMMAND | Modifiers::ALT),
        (Tool::Move, Modifiers::NONE),
        (Tool::Move, Modifiers::ALT),
    ]
}

#[test]
fn a_drag_of_an_empty_selected_area_alerts_at_the_press_and_changes_nothing() {
    // The second case has pixels on the layer, but none inside the selection.
    for painted in [None, Some(Rect::new(60, 50, 80, 70))] {
        for (tool, mods) in drags() {
            let (mut app, id) = app(tool, painted);
            let (before, layer) = (steps(&app), pixels(&app, id));
            press(&mut app, mods);
            assert_eq!(alerts(&mut app), [EMPTY_AREA_ERROR], "{tool:?} {mods:?}: the press alerts");
            assert!(!app.ui.status_error, "{tool:?} {mods:?}: the status bar does not repeat it");
            assert!(!drag_on(&mut app, mods), "{tool:?} {mods:?}: the outline does not follow the pointer");
            assert_eq!(alerts(&mut app), [EMPTY_AREA_ERROR], "{tool:?} {mods:?}: one alert for the whole drag");
            // A command that would drop a floating piece: there is none to drop.
            app.run("select.drop", json!({})).unwrap();
            assert_eq!(selected(&app), SELECTED, "{tool:?} {mods:?}: the selection stays");
            assert_eq!(steps(&app), before, "{tool:?} {mods:?}: no history step");
            assert!(pixels(&app, id) == layer, "{tool:?} {mods:?}: the layer is unchanged");
        }
    }
}

#[test]
fn an_arrow_key_on_an_empty_selected_area_alerts_and_changes_nothing() {
    let (mut app, _) = app(Tool::Move, None);
    let before = steps(&app);
    arrow(&mut app);
    assert_eq!(alerts(&mut app), [EMPTY_AREA_ERROR]);
    app.run("select.drop", json!({})).unwrap();
    assert_eq!((selected(&app), steps(&app)), (SELECTED, before));
}

#[test]
fn a_selection_with_one_pixel_of_the_layer_moves() {
    for (tool, mods) in drags() {
        let (mut app, _) = app(tool, Some(Rect::new(39, 39, 40, 40)));
        let before = steps(&app);
        press(&mut app, mods);
        assert!(drag_on(&mut app, mods), "{tool:?} {mods:?}: the outline follows the pointer");
        app.run("select.drop", json!({})).unwrap();
        assert!(alerts(&mut app).is_empty(), "{tool:?} {mods:?}");
        assert_eq!(steps(&app), before + 1, "{tool:?} {mods:?}");
        assert_ne!(selected(&app), SELECTED, "{tool:?} {mods:?}: the selection went along");
    }
}

#[test]
fn a_targeted_mask_of_an_empty_layer_still_moves() {
    let (mut app, _) = app(Tool::Move, None);
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 30, "height": 30})).unwrap();
    app.run("select.float", json!({"dx": 5, "dy": 0, "target": "mask"})).unwrap();
    app.run("select.drop", json!({})).unwrap();
    assert_eq!(selected(&app).x0, SELECTED.x0 + 5);
}

#[test]
fn the_command_answers_with_an_error_and_no_dialog() {
    let (mut app, _) = app(Tool::RectMarquee, None);
    assert_eq!(app.run("select.float", json!({"dx": 5, "dy": 0})), Err(EMPTY_AREA_ERROR.to_string()));
    assert!(floating(app.session.active().unwrap()).is_none(), "nothing floats");
    assert!(alerts(&mut app).is_empty(), "automation gets no dialog");
}
