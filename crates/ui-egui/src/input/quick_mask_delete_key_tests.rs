//! #28363: Delete and Backspace in Quick Mask without a selection delete the active layer, not the mask.

use egui::{Key, Modifiers};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::delete_key_background_fill_tests::press_delete;
use crate::input::shortcut_dispatch::tests::{app_harness, tap};
use crate::panels::QUICK_MASK;
use crate::panels::channels_panel::{Row, rows};

/// A Background with "Layer 1" above it (active) and a selection, then Quick Mask on.
fn in_quick_mask() -> Box<PhotocraftApp> {
    let mut app = background();
    app.run("layer.new.layer", json!({"name": "Layer 1"})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.rect", json!({"x": 50, "y": 25, "width": 100, "height": 50})).unwrap();
    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    // Quick Mask has a colour pair of its own; the measured one clears to white.
    app.run("tools.setColors", json!({"foreground": "#000000", "background": "#ffffff"})).unwrap();
    app
}

fn background() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    app
}

fn doc(app: &PhotocraftApp) -> &photocraft_doc::Document {
    &app.session.active().unwrap().doc
}

fn layers(app: &PhotocraftApp) -> Vec<String> {
    doc(app).layers.iter().map(|l| l.name.clone()).collect()
}

fn history(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries()
}

/// The mask outside and inside the selection Quick Mask was entered with.
fn mask(app: &PhotocraftApp) -> [f32; 2] {
    let mask = &doc(app).quick_mask.as_ref().expect("Quick Mask is on").surface;
    [mask.sample_channel(10, 50, 0), mask.sample_channel(100, 50, 0)]
}

/// Whether `row` of the Channels panel is active and has its eye on.
fn row(app: &PhotocraftApp, row: Row) -> (bool, bool) {
    let row = rows(app).into_iter().find(|r| r.key == row).unwrap();
    (row.targeted, row.visible)
}

/// What a fill edits now, as the engine routes it: `true` for the Quick Mask.
fn fill_changes_mask(app: &mut PhotocraftApp) -> bool {
    let before = mask(app);
    app.run("edit.fill", json!({"color": "#808080"})).unwrap();
    mask(app) != before
}

/// The key itself, in the whole app. The other tests fire the command it is bound to.
#[test]
fn the_key_deletes_the_active_layer_and_activates_the_colours() {
    let mut h = app_harness(in_quick_mask());
    let (before, steps) = (mask(h.state()), history(h.state()).len());
    assert_eq!(row(h.state(), Row::QuickMask), (true, true));
    tap(&mut h, Key::Delete, Modifiers::NONE);
    assert_eq!(layers(h.state()), ["Background"]);
    assert_eq!(history(h.state()).len(), steps + 1);
    assert_eq!(history(h.state()).last().map(String::as_str), Some("Delete Layer"));
    assert_eq!(mask(h.state()), before, "the mask is unchanged");
    assert_eq!(row(h.state(), Row::QuickMask), (false, false));
    for colour in [Row::Composite, Row::Color(0), Row::Color(1), Row::Color(2)] {
        assert_eq!(row(h.state(), colour), (true, true), "{colour:?}");
    }
    assert!(!fill_changes_mask(h.state_mut()), "the layer is what a fill edits");
}

#[test]
fn an_active_background_below_a_layer_is_deleted() {
    let mut app = in_quick_mask();
    let background = doc(&app).background().unwrap().id.0;
    app.run("layer.select", json!({"layer": background})).unwrap();
    press_delete(&mut app);
    assert_eq!(layers(&app), ["Layer 1"]);
    assert_eq!(history(&app).last().map(String::as_str), Some("Delete Layer"));
}

#[test]
fn alone_the_background_stays_without_a_message() {
    let mut app = background();
    app.run("select.rect", json!({"x": 50, "y": 25, "width": 100, "height": 50})).unwrap();
    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    let (before, steps, status) = (mask(&app), history(&app), app.ui.status.clone());
    press_delete(&mut app);
    assert_eq!((mask(&app), history(&app), layers(&app).len()), (before, steps, 1));
    assert_eq!(app.ui.status, status);
    assert_eq!(row(&app, Row::QuickMask), (true, true));
}

#[test]
fn leaving_quick_mask_after_the_deletion_restores_the_selection() {
    let mut app = in_quick_mask();
    press_delete(&mut app);
    app.run(QUICK_MASK, json!({})).unwrap();
    assert!(doc(&app).quick_mask.is_none());
    assert_eq!(layers(&app), ["Background"]);
    assert_eq!(doc(&app).selection.as_ref().map(|s| s.content_bounds()), Some(photocraft_geom::Rect::new(50, 25, 150, 75)));
    // Entered again, its row is the active one.
    app.run(QUICK_MASK, json!({})).unwrap();
    assert_eq!(row(&app, Row::QuickMask), (true, true));
}

/// The Delete key on a single channel, Edit › Clear, and `layer.delete` without the key's parameter.
#[test]
fn the_other_ways_work_as_before() {
    let mut app = in_quick_mask();
    app.run("channel.target", json!({"channel": "red"})).unwrap();
    let before = mask(&app);
    assert_ne!(before, [1.0, 1.0]);
    press_delete(&mut app);
    assert_eq!((mask(&app), layers(&app).len()), (before, 2));
    assert_eq!(history(&app).last().map(String::as_str), Some("Clear"));

    app.run("channel.target", json!({"channel": "quickMask"})).unwrap();
    app.run("edit.clear", json!({})).unwrap();
    assert_eq!((mask(&app), layers(&app).len()), ([1.0, 1.0], 2));

    app.run("layer.delete", json!({})).unwrap();
    assert_eq!(layers(&app).len(), 1);
    assert_eq!(row(&app, Row::QuickMask), (true, true));
}

#[test]
fn naming_the_quick_mask_makes_its_row_active_again() {
    let mut app = in_quick_mask();
    press_delete(&mut app);
    let target = |app: &mut PhotocraftApp, channel: &str| -> Value { app.run("channel.target", json!({"channel": channel})).unwrap() };
    assert_eq!(target(&mut app, "composite")["quickMask"]["active"], false);
    assert_eq!(target(&mut app, "quickMask")["quickMask"]["active"], true);
    assert_eq!(row(&app, Row::QuickMask), (true, true));
    assert!(fill_changes_mask(&mut app));
}

#[test]
fn undoing_a_step_that_ended_quick_mask_keeps_the_colours_active() {
    let mut app = in_quick_mask();
    press_delete(&mut app);
    for (command, params) in
        [("select.editInQuickMaskMode", json!({"on": false})), ("image.mode.indexedColor", json!({"palette": "web"})), ("image.mode.multichannel", json!({}))]
    {
        app.run(command, params).unwrap();
        assert!(doc(&app).quick_mask.is_none(), "{command}");
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!((row(&app, Row::QuickMask), row(&app, Row::Composite)), ((false, false), (true, true)), "{command}");
        assert!(!fill_changes_mask(&mut app), "the layer is still what a fill edits: {command}");
    }
}

#[test]
fn undo_and_redo_over_a_second_entry_keep_each_active_row() {
    let mut app = in_quick_mask();
    press_delete(&mut app);
    app.run(QUICK_MASK, json!({})).unwrap();
    app.run(QUICK_MASK, json!({})).unwrap();
    for (step, active) in [("edit.undo", false), ("edit.redo", true)] {
        app.run(step, json!({})).unwrap();
        app.run(step, json!({})).unwrap();
        assert_eq!(row(&app, Row::QuickMask), (active, active), "{step}");
        assert_eq!(row(&app, Row::Composite).0, !active, "{step}");
    }
}

#[test]
fn a_later_deletion_keeps_the_eyes() {
    let mut app = in_quick_mask();
    app.run("layer.new.layer", json!({"name": "Layer 2"})).unwrap();
    press_delete(&mut app);
    for (channel, visible) in [("quickMask", true), ("red", false)] {
        app.run("channel.setVisible", json!({"channel": channel, "visible": visible})).unwrap();
    }
    let eyes = |app: &PhotocraftApp| [Row::QuickMask, Row::Color(0), Row::Color(1)].map(|r| row(app, r).1);
    assert_eq!(eyes(&app), [true, false, true]);
    press_delete(&mut app);
    assert_eq!(layers(&app), ["Background"]);
    assert_eq!(eyes(&app), [true, false, true]);
}

#[test]
fn in_multichannel_the_key_still_clears_the_mask() {
    let mut app = background();
    app.run("image.mode.multichannel", json!({})).unwrap();
    app.run("select.rect", json!({"x": 50, "y": 25, "width": 100, "height": 50})).unwrap();
    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#000000", "background": "#ffffff"})).unwrap();
    assert_ne!(mask(&app), [1.0, 1.0]);
    press_delete(&mut app);
    assert_eq!(mask(&app), [1.0, 1.0]);
    assert_eq!(history(&app).last().map(String::as_str), Some("Clear"));
}

/// The Eyedropper on Current Layer reads a targeted layer mask while the Quick Mask row is not the active one.
#[test]
fn the_eyedropper_reads_a_layer_mask_after_the_deletion() {
    use crate::canvas::sampling::pick;
    use craft::color_ui::ui::{SampleSize, SampleSource};

    let mut app = in_quick_mask();
    app.run("layer.new.layer", json!({"name": "Layer 2"})).unwrap();
    press_delete(&mut app);
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("channel.target", json!({"channel": "mask"})).unwrap();
    app.sync_mask_targets();
    assert!(app.layer_mask_targeted());
    let picked = pick(&mut app, [100.0, 50.0], SampleSize::Point, SampleSource::Current);
    assert_eq!(picked, Some([1.0; 3]), "the white mask, not the red pixels' grey");
}

/// A click in the History panel that passes the deletion moves the active row as Undo and Redo do. A targeted colour
/// channel stays the target (#28048).
#[test]
fn a_history_jump_over_the_deletion_moves_the_active_row() {
    let mut app = in_quick_mask();
    let before = history(&app).len() - 1;
    press_delete(&mut app);
    let jump = |app: &mut PhotocraftApp, state: usize| {
        app.run("history.selectState", json!({"state": state})).unwrap();
        (row(app, Row::QuickMask), row(app, Row::Composite).0)
    };
    app.run("channel.target", json!({"channel": "red"})).unwrap();
    // Red is the target after each of these, so neither the Quick Mask nor the composite is.
    assert_eq!(jump(&mut app, before), ((false, true), false));
    assert!(row(&app, Row::Color(0)).0);
    assert_eq!(jump(&mut app, before + 1), ((false, false), false));
    assert!(row(&app, Row::Color(0)).0);
    // Out of Quick Mask and in again: the steps between them pass too.
    app.run(QUICK_MASK, json!({})).unwrap();
    app.run(QUICK_MASK, json!({})).unwrap();
    assert_eq!(jump(&mut app, before + 1), ((false, false), true));
    assert_eq!(jump(&mut app, before + 3), ((true, true), false));
    assert_eq!(jump(&mut app, before), ((true, true), false));
}

/// `layer.delete` with `targetColors` ends a layer-mask view of the layer that stays, as targeting the composite does:
/// the mask would otherwise take the edits the colour channels are promised. Undo brings the view back, redo ends it again.
#[test]
fn the_colour_handoff_ends_a_mask_view_of_the_surviving_layer() {
    let mut app = in_quick_mask();
    let first = doc(&app).layers.iter().find(|l| l.name == "Layer 1").unwrap().id.0;
    app.run("layer.new.layer", json!({"name": "Layer 2"})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("view.layerMask", json!({"mode": "gray"})).unwrap();
    let viewed = |app: &PhotocraftApp| app.session.active().unwrap().channel_view.layer_mask.is_some();
    assert!(viewed(&app));
    app.run("layer.delete", json!({"layer": first, "targetColors": true})).unwrap();
    assert_eq!(layers(&app), ["Background", "Layer 2"]);
    assert_eq!(row(&app, Row::QuickMask), (false, false));
    assert!(!viewed(&app), "the surviving layer's mask view ended");
    app.run("edit.undo", json!({})).unwrap();
    assert!(viewed(&app));
    assert_eq!(row(&app, Row::QuickMask), (true, true));
    app.run("edit.redo", json!({})).unwrap();
    assert!(!viewed(&app));
    assert_eq!(row(&app, Row::QuickMask), (false, false));
    app.run("edit.undo", json!({})).unwrap();
    app.run("edit.redo", json!({})).unwrap();
    assert!(!viewed(&app));
    // A History jump over the deletion moves the view as Undo and Redo do.
    let last = history(&app).len() - 1;
    app.run("history.selectState", json!({"state": last - 1})).unwrap();
    assert!(viewed(&app));
    app.run("history.selectState", json!({"state": last})).unwrap();
    assert!(!viewed(&app));
}

/// With no active layer the key has no layer to delete: it clears the mask, as before.
#[test]
fn without_an_active_layer_the_key_still_clears_the_mask() {
    let mut app = in_quick_mask();
    app.run("select.deselectLayers", json!({})).unwrap();
    assert!(app.session.active().unwrap().active_layer.is_none());
    assert_ne!(mask(&app), [1.0, 1.0]);
    press_delete(&mut app);
    assert_eq!(mask(&app), [1.0, 1.0]);
    assert_eq!(layers(&app).len(), 2);
    assert_eq!(history(&app).last().map(String::as_str), Some("Clear"));
    assert_eq!(row(&app, Row::QuickMask), (true, true));
}

/// The Layers panel's own target on a mask the handoff stopped showing ends with the view, and comes back with it.
#[test]
fn the_colour_handoff_ends_the_panels_mask_target_with_the_view() {
    let mut app = in_quick_mask();
    let first = doc(&app).layers.iter().find(|l| l.name == "Layer 1").unwrap().id.0;
    app.run("layer.new.layer", json!({"name": "Layer 2"})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("view.layerMask", json!({"mode": "gray"})).unwrap();
    app.sync_mask_targets();
    assert!(app.ui.mask_target);
    app.run("layer.delete", json!({"layer": first, "targetColors": true})).unwrap();
    assert!(!app.ui.mask_target && !app.layer_mask_targeted(), "fills edit the layer's pixels");
    app.run("edit.undo", json!({})).unwrap();
    app.sync_mask_targets();
    assert!(app.ui.mask_target);
    app.run("edit.redo", json!({})).unwrap();
    assert!(!app.ui.mask_target && !app.layer_mask_targeted());
}

/// A History jump back over the end of an inactive Quick Mask brings back its row as Undo does, and keeps the targeted
/// colour channel (#28048).
#[test]
fn a_history_jump_back_over_the_exit_restores_the_saved_view() {
    let mut app = in_quick_mask();
    press_delete(&mut app);
    let deleted = history(&app).len() - 1;
    app.run(QUICK_MASK, json!({})).unwrap();
    app.run("channel.target", json!({"channel": "red"})).unwrap();
    app.run("history.selectState", json!({"state": deleted})).unwrap();
    assert_eq!((row(&app, Row::QuickMask), row(&app, Row::Composite).0, row(&app, Row::Color(0)).0), ((false, false), false, true));
}

/// The handoff targets the composite as `channel.target` does: a mask the panel targets without showing it ends too.
#[test]
fn the_colour_handoff_ends_a_panel_target_on_an_unshown_mask() {
    let mut app = in_quick_mask();
    let first = doc(&app).layers.iter().find(|l| l.name == "Layer 1").unwrap().id.0;
    let background = doc(&app).background().unwrap().id.0;
    app.run("layer.new.layer", json!({"name": "Layer 2"})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("layer.delete", json!({"layer": first, "targetColors": true})).unwrap();
    app.run("channel.target", json!({"channel": "mask"})).unwrap();
    assert!(app.ui.mask_target && app.layer_mask_targeted());
    app.run("layer.delete", json!({"layer": background, "targetColors": true})).unwrap();
    assert_eq!(layers(&app), ["Layer 2"]);
    assert!(!app.ui.mask_target && !app.layer_mask_targeted(), "fills edit the layer's pixels");
}

/// Undo of the end of an inactive Quick Mask brings back a view without the shown mask: the panel's target on it ends.
#[test]
fn undoing_the_exit_ends_the_panels_target_on_a_mask_shown_since() {
    let mut app = in_quick_mask();
    let first = doc(&app).layers.iter().find(|l| l.name == "Layer 1").unwrap().id.0;
    app.run("layer.new.layer", json!({"name": "Layer 2"})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("layer.delete", json!({"layer": first, "targetColors": true})).unwrap();
    app.run(QUICK_MASK, json!({})).unwrap();
    app.run("view.layerMask", json!({"mode": "gray"})).unwrap();
    app.sync_mask_targets();
    assert!(app.ui.mask_target);
    app.run("edit.undo", json!({})).unwrap();
    assert!(doc(&app).quick_mask.is_some());
    assert!(!app.ui.mask_target && !app.layer_mask_targeted());
}

/// A History jump forward over a deletion, the end of Quick Mask and a second entry leaves the second session's row active
/// when the user had made the first one active again: the jump passes the states with no Quick Mask between them.
#[test]
fn a_forward_history_jump_over_two_sessions_keeps_the_second_row_active() {
    let mut app = in_quick_mask();
    press_delete(&mut app);
    app.run("channel.target", json!({"channel": "quickMask"})).unwrap();
    app.run(QUICK_MASK, json!({})).unwrap();
    app.run(QUICK_MASK, json!({})).unwrap();
    assert_eq!(row(&app, Row::QuickMask), (true, true));
    let last = history(&app).len() - 1;
    app.run("history.selectState", json!({"state": 0})).unwrap();
    app.run("history.selectState", json!({"state": last})).unwrap();
    assert!(doc(&app).quick_mask.is_some());
    assert_eq!((row(&app, Row::QuickMask), row(&app, Row::Composite).0), ((true, true), false));
    assert!(fill_changes_mask(&mut app));
}
