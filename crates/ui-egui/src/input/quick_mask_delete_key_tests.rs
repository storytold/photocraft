//! #28363: Delete and Backspace in Quick Mask without a selection delete the active layer, not the mask.

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::{app_harness, tap};
use crate::panels::channels_panel::{Row, rows};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// A Background with "Layer 1" above it (active) and a selection, then Quick Mask on.
fn in_quick_mask() -> AppHarness {
    let mut app = background();
    app.run("layer.new.layer", json!({"name": "Layer 1"})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.rect", json!({"x": 50, "y": 25, "width": 100, "height": 50})).unwrap();
    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    // Quick Mask has a colour pair of its own; the measured one clears to white.
    app.run("tools.setColors", json!({"foreground": "#000000", "background": "#ffffff"})).unwrap();
    open(app)
}

fn background() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    app
}

fn open(app: Box<PhotocraftApp>) -> AppHarness {
    let mut h = app_harness(app);
    h.hover_at(h.state().last_canvas_rect.center());
    h.run_steps(2);
    h
}

fn doc(h: &AppHarness) -> &photocraft_doc::Document {
    &h.state().session.active().unwrap().doc
}

fn layers(h: &AppHarness) -> Vec<String> {
    doc(h).layers.iter().map(|l| l.name.clone()).collect()
}

fn history(h: &AppHarness) -> Vec<String> {
    h.state().session.active().unwrap().history.entries()
}

/// The mask outside and inside the selection Quick Mask was entered with.
fn mask(h: &AppHarness) -> [f32; 2] {
    let mask = &doc(h).quick_mask.as_ref().expect("Quick Mask is on").surface;
    [mask.sample_channel(10, 50, 0), mask.sample_channel(100, 50, 0)]
}

/// Whether `row` of the Channels panel is active and has its eye on.
fn row(h: &AppHarness, row: Row) -> (bool, bool) {
    let row = rows(h.state()).into_iter().find(|r| r.key == row).unwrap();
    (row.targeted, row.visible)
}

/// What a fill edits now, as the engine routes it: `true` for the Quick Mask.
fn fill_changes_mask(h: &mut AppHarness) -> bool {
    let before = mask(h);
    h.state_mut().run("edit.fill", json!({"color": "#808080"})).unwrap();
    mask(h) != before
}

#[test]
fn the_key_deletes_the_active_layer_and_activates_the_colours() {
    for key in [Key::Delete, Key::Backspace] {
        let mut h = in_quick_mask();
        let (before, steps) = (mask(&h), history(&h).len());
        assert_eq!(row(&h, Row::QuickMask), (true, true));
        tap(&mut h, key, Modifiers::NONE);
        assert_eq!(layers(&h), ["Background"], "{key:?}");
        assert_eq!(history(&h).len(), steps + 1);
        assert_eq!(history(&h).last().map(String::as_str), Some("Delete Layer"));
        assert_eq!(mask(&h), before, "the mask is unchanged");
        assert_eq!(row(&h, Row::QuickMask), (false, false));
        for colour in [Row::Composite, Row::Color(0), Row::Color(1), Row::Color(2)] {
            assert_eq!(row(&h, colour), (true, true), "{colour:?}");
        }
        assert!(!fill_changes_mask(&mut h), "the layer is what a fill edits");
    }
}

#[test]
fn undo_and_redo_move_the_active_row_with_the_layer() {
    let mut h = in_quick_mask();
    tap(&mut h, Key::Delete, Modifiers::NONE);
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(layers(&h), ["Background", "Layer 1"]);
    assert_eq!(row(&h, Row::QuickMask), (true, true));
    assert!(!row(&h, Row::Composite).0);
    h.state_mut().run("edit.redo", json!({})).unwrap();
    assert_eq!(layers(&h), ["Background"]);
    assert_eq!(row(&h, Row::QuickMask), (false, false));
    assert!(row(&h, Row::Composite).0);
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert!(fill_changes_mask(&mut h), "the Quick Mask is the target again");
}

#[test]
fn an_active_background_below_a_layer_is_deleted() {
    let mut h = in_quick_mask();
    let background = doc(&h).background().unwrap().id.0;
    h.state_mut().run("layer.select", json!({"layer": background})).unwrap();
    tap(&mut h, Key::Delete, Modifiers::NONE);
    assert_eq!(layers(&h), ["Layer 1"]);
    assert_eq!(history(&h).last().map(String::as_str), Some("Delete Layer"));
}

#[test]
fn alone_the_background_stays_without_a_message() {
    let mut app = background();
    app.run("select.rect", json!({"x": 50, "y": 25, "width": 100, "height": 50})).unwrap();
    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    let mut h = open(app);
    let (before, steps, status) = (mask(&h), history(&h), h.state().ui.status.clone());
    for key in [Key::Delete, Key::Backspace] {
        tap(&mut h, key, Modifiers::NONE);
        assert_eq!((mask(&h), history(&h), layers(&h).len()), (before, steps.clone(), 1));
        assert_eq!(h.state().ui.status, status);
        assert_eq!(row(&h, Row::QuickMask), (true, true));
    }
}

#[test]
fn a_selection_made_in_quick_mask_still_clears_the_mask() {
    let mut h = in_quick_mask();
    h.state_mut().run("select.rect", json!({"x": 0, "y": 0, "width": 60, "height": 100})).unwrap();
    let before = mask(&h);
    tap(&mut h, Key::Delete, Modifiers::NONE);
    assert_eq!(mask(&h), [1.0, before[1]], "white inside the selection only");
    assert_ne!(before[0], 1.0);
    assert_eq!(layers(&h).len(), 2);
    assert!(doc(&h).selection.is_some());
    assert_eq!(history(&h).last().map(String::as_str), Some("Clear"));
}

#[test]
fn leaving_quick_mask_after_the_deletion_restores_the_selection() {
    let mut h = in_quick_mask();
    tap(&mut h, Key::Delete, Modifiers::NONE);
    tap(&mut h, Key::Q, Modifiers::NONE);
    assert!(doc(&h).quick_mask.is_none());
    assert_eq!(layers(&h), ["Background"]);
    assert_eq!(doc(&h).selection.as_ref().map(|s| s.content_bounds()), Some(photocraft_geom::Rect::new(50, 25, 150, 75)));
    // Entered again, its row is the active one.
    tap(&mut h, Key::Q, Modifiers::NONE);
    assert_eq!(row(&h, Row::QuickMask), (true, true));
}

/// Edit › Clear, the Delete key on a single channel, and `layer.delete` without the key's parameter.
#[test]
fn the_other_ways_work_as_before() {
    let mut h = in_quick_mask();
    h.state_mut().run("edit.clear", json!({})).unwrap();
    assert_eq!((mask(&h), layers(&h).len()), ([1.0, 1.0], 2));

    for channel in [json!("red"), json!("Alpha 1")] {
        let mut h = in_quick_mask();
        h.state_mut().run("channel.new", json!({"name": "Alpha 1", "fill": "black"})).unwrap();
        h.state_mut().run("channel.target", json!({"channel": channel})).unwrap();
        let before = mask(&h);
        tap(&mut h, Key::Delete, Modifiers::NONE);
        assert_eq!((mask(&h), layers(&h).len()), (before, 2), "{channel}");
        assert_eq!(history(&h).last().map(String::as_str), Some("Clear"), "{channel}");
    }

    let mut h = in_quick_mask();
    h.state_mut().run("layer.delete", json!({})).unwrap();
    assert_eq!(row(&h, Row::QuickMask), (true, true));
}

#[test]
fn naming_the_quick_mask_makes_its_row_active_again() {
    let mut h = in_quick_mask();
    tap(&mut h, Key::Delete, Modifiers::NONE);
    let target = |h: &mut AppHarness, channel: &str| -> Value { h.state_mut().run("channel.target", json!({"channel": channel})).unwrap() };
    assert_eq!(target(&mut h, "composite")["quickMask"]["active"], false);
    assert_eq!(target(&mut h, "quickMask")["quickMask"]["active"], true);
    assert_eq!(row(&h, Row::QuickMask), (true, true));
    assert!(fill_changes_mask(&mut h));
}

#[test]
fn undoing_a_step_that_ended_quick_mask_keeps_the_colours_active() {
    for (command, params) in
        [("select.editInQuickMaskMode", json!({"on": false})), ("image.mode.indexedColor", json!({"palette": "web"})), ("image.mode.multichannel", json!({}))]
    {
        let mut h = in_quick_mask();
        tap(&mut h, Key::Delete, Modifiers::NONE);
        h.state_mut().run(command, params).unwrap();
        assert!(doc(&h).quick_mask.is_none(), "{command}");
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!((row(&h, Row::QuickMask), row(&h, Row::Composite)), ((false, false), (true, true)), "{command}");
        assert!(!fill_changes_mask(&mut h), "the layer is still what a fill edits: {command}");
    }
}

#[test]
fn undo_and_redo_over_a_second_entry_keep_each_active_row() {
    let mut h = in_quick_mask();
    tap(&mut h, Key::Delete, Modifiers::NONE);
    tap(&mut h, Key::Q, Modifiers::NONE);
    tap(&mut h, Key::Q, Modifiers::NONE);
    for (step, active) in [("edit.undo", false), ("edit.redo", true)] {
        h.state_mut().run(step, json!({})).unwrap();
        h.state_mut().run(step, json!({})).unwrap();
        assert_eq!(row(&h, Row::QuickMask), (active, active), "{step}");
        assert_eq!(row(&h, Row::Composite).0, !active, "{step}");
    }
}

#[test]
fn a_later_deletion_keeps_the_eyes() {
    let mut h = in_quick_mask();
    h.state_mut().run("layer.new.layer", json!({"name": "Layer 2"})).unwrap();
    tap(&mut h, Key::Delete, Modifiers::NONE);
    for (channel, visible) in [("quickMask", true), ("red", false)] {
        h.state_mut().run("channel.setVisible", json!({"channel": channel, "visible": visible})).unwrap();
    }
    let eyes = |h: &AppHarness| [Row::QuickMask, Row::Color(0), Row::Color(1)].map(|r| row(h, r).1);
    assert_eq!(eyes(&h), [true, false, true]);
    tap(&mut h, Key::Delete, Modifiers::NONE);
    assert_eq!(layers(&h), ["Background"]);
    assert_eq!(eyes(&h), [true, false, true]);
}

#[test]
fn in_multichannel_the_key_still_clears_the_mask() {
    let mut app = background();
    app.run("image.mode.multichannel", json!({})).unwrap();
    app.run("select.rect", json!({"x": 50, "y": 25, "width": 100, "height": 50})).unwrap();
    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#000000", "background": "#ffffff"})).unwrap();
    let mut h = open(app);
    assert_ne!(mask(&h), [1.0, 1.0]);
    tap(&mut h, Key::Delete, Modifiers::NONE);
    assert_eq!(mask(&h), [1.0, 1.0]);
    assert_eq!(history(&h).last().map(String::as_str), Some("Clear"));
}

/// The Eyedropper on Current Layer reads a targeted layer mask while the Quick Mask row is not the active one.
#[test]
fn the_eyedropper_reads_a_layer_mask_after_the_deletion() {
    use crate::canvas::sampling::pick_for;
    use craft::color_ui::ui::{SampleSize, SampleSource};

    let mut h = in_quick_mask();
    h.state_mut().run("layer.new.layer", json!({"name": "Layer 2"})).unwrap();
    tap(&mut h, Key::Delete, Modifiers::NONE);
    let app = h.state_mut();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("channel.target", json!({"channel": "mask"})).unwrap();
    app.sync_mask_targets();
    assert!(app.layer_mask_targeted());
    let picked = pick_for(app, [100.0, 50.0], SampleSize::Point, SampleSource::Current, true);
    assert_eq!(picked, Some([1.0; 3]), "the white mask, not the red pixels' grey");
}

/// A click in the History panel that passes the deletion moves the active row as Undo and Redo do.
#[test]
fn a_history_jump_over_the_deletion_moves_the_active_row() {
    let mut h = in_quick_mask();
    let before = history(&h).len() - 1;
    tap(&mut h, Key::Delete, Modifiers::NONE);
    let jump = |h: &mut AppHarness, state: usize| {
        h.state_mut().run("history.selectState", json!({"state": state})).unwrap();
        (row(h, Row::QuickMask), row(h, Row::Composite).0)
    };
    h.state_mut().run("channel.target", json!({"channel": "red"})).unwrap();
    assert_eq!(jump(&mut h, before), ((true, true), false));
    assert_eq!(jump(&mut h, before + 1), ((false, false), true));
    // Out of Quick Mask and in again: the steps between them pass too.
    tap(&mut h, Key::Q, Modifiers::NONE);
    tap(&mut h, Key::Q, Modifiers::NONE);
    assert_eq!(jump(&mut h, before + 1), ((false, false), true));
    assert_eq!(jump(&mut h, before + 3), ((true, true), false));
    assert_eq!(jump(&mut h, before), ((true, true), false));
}

/// `layer.delete` with `targetColors` ends a layer-mask view of the layer that stays, as targeting the composite does:
/// the mask would otherwise take the edits the colour channels are promised. Undo brings the view back, redo ends it again.
#[test]
fn the_colour_handoff_ends_a_mask_view_of_the_surviving_layer() {
    let mut h = in_quick_mask();
    let first = doc(&h).layers.iter().find(|l| l.name == "Layer 1").unwrap().id.0;
    h.state_mut().run("layer.new.layer", json!({"name": "Layer 2"})).unwrap();
    h.state_mut().run("layer.layerMask.revealAll", json!({})).unwrap();
    h.state_mut().run("view.layerMask", json!({"mode": "gray"})).unwrap();
    let viewed = |h: &AppHarness| h.state().session.active().unwrap().channel_view.layer_mask.is_some();
    assert!(viewed(&h));
    h.state_mut().run("layer.delete", json!({"layer": first, "targetColors": true})).unwrap();
    assert_eq!(layers(&h), ["Background", "Layer 2"]);
    assert_eq!(row(&h, Row::QuickMask), (false, false));
    assert!(!viewed(&h), "the surviving layer's mask view ended");
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert!(viewed(&h));
    assert_eq!(row(&h, Row::QuickMask), (true, true));
    h.state_mut().run("edit.redo", json!({})).unwrap();
    assert!(!viewed(&h));
    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.state_mut().run("edit.redo", json!({})).unwrap();
    assert!(!viewed(&h));
    // A History jump over the deletion moves the view as Undo and Redo do.
    let last = history(&h).len() - 1;
    h.state_mut().run("history.selectState", json!({"state": last - 1})).unwrap();
    assert!(viewed(&h));
    h.state_mut().run("history.selectState", json!({"state": last})).unwrap();
    assert!(!viewed(&h));
}

/// With no active layer the key has no layer to delete: it clears the mask, as before.
#[test]
fn without_an_active_layer_the_key_still_clears_the_mask() {
    let mut h = in_quick_mask();
    h.state_mut().run("select.deselectLayers", json!({})).unwrap();
    assert!(h.state().session.active().unwrap().active_layer.is_none());
    assert_ne!(mask(&h), [1.0, 1.0]);
    tap(&mut h, Key::Delete, Modifiers::NONE);
    assert_eq!(mask(&h), [1.0, 1.0]);
    assert_eq!(layers(&h).len(), 2);
    assert_eq!(history(&h).last().map(String::as_str), Some("Clear"));
    assert_eq!(row(&h, Row::QuickMask), (true, true));
}

/// The Layers panel's own target on a mask the handoff stopped showing ends with the view, and comes back with it.
#[test]
fn the_colour_handoff_ends_the_panels_mask_target_with_the_view() {
    let mut h = in_quick_mask();
    let first = doc(&h).layers.iter().find(|l| l.name == "Layer 1").unwrap().id.0;
    h.state_mut().run("layer.new.layer", json!({"name": "Layer 2"})).unwrap();
    h.state_mut().run("layer.layerMask.revealAll", json!({})).unwrap();
    h.state_mut().run("view.layerMask", json!({"mode": "gray"})).unwrap();
    h.state_mut().sync_mask_targets();
    assert!(h.state().ui.mask_target);
    h.state_mut().run("layer.delete", json!({"layer": first, "targetColors": true})).unwrap();
    assert!(!h.state().ui.mask_target && !h.state().layer_mask_targeted(), "fills edit the layer's pixels");
    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.state_mut().sync_mask_targets();
    assert!(h.state().ui.mask_target);
    h.state_mut().run("edit.redo", json!({})).unwrap();
    assert!(!h.state().ui.mask_target && !h.state().layer_mask_targeted());
}

/// A History jump back over the end of an inactive Quick Mask brings back the view Undo does, with its colour target.
#[test]
fn a_history_jump_back_over_the_exit_restores_the_saved_view() {
    let mut h = in_quick_mask();
    tap(&mut h, Key::Delete, Modifiers::NONE);
    let deleted = history(&h).len() - 1;
    tap(&mut h, Key::Q, Modifiers::NONE);
    h.state_mut().run("channel.target", json!({"channel": "red"})).unwrap();
    h.state_mut().run("history.selectState", json!({"state": deleted})).unwrap();
    assert_eq!((row(&h, Row::QuickMask), row(&h, Row::Composite).0, row(&h, Row::Color(0)).0), ((false, false), true, true));
}

/// The handoff targets the composite as `channel.target` does: a mask the panel targets without showing it ends too.
#[test]
fn the_colour_handoff_ends_a_panel_target_on_an_unshown_mask() {
    let mut h = in_quick_mask();
    let first = doc(&h).layers.iter().find(|l| l.name == "Layer 1").unwrap().id.0;
    let background = doc(&h).background().unwrap().id.0;
    h.state_mut().run("layer.new.layer", json!({"name": "Layer 2"})).unwrap();
    h.state_mut().run("layer.layerMask.revealAll", json!({})).unwrap();
    h.state_mut().run("layer.delete", json!({"layer": first, "targetColors": true})).unwrap();
    h.state_mut().run("channel.target", json!({"channel": "mask"})).unwrap();
    assert!(h.state().ui.mask_target && h.state().layer_mask_targeted());
    h.state_mut().run("layer.delete", json!({"layer": background, "targetColors": true})).unwrap();
    assert_eq!(layers(&h), ["Layer 2"]);
    assert!(!h.state().ui.mask_target && !h.state().layer_mask_targeted(), "fills edit the layer's pixels");
}

/// Undo of the end of an inactive Quick Mask brings back a view without the shown mask: the panel's target on it ends.
#[test]
fn undoing_the_exit_ends_the_panels_target_on_a_mask_shown_since() {
    let mut h = in_quick_mask();
    let first = doc(&h).layers.iter().find(|l| l.name == "Layer 1").unwrap().id.0;
    h.state_mut().run("layer.new.layer", json!({"name": "Layer 2"})).unwrap();
    h.state_mut().run("layer.layerMask.revealAll", json!({})).unwrap();
    h.state_mut().run("layer.delete", json!({"layer": first, "targetColors": true})).unwrap();
    tap(&mut h, Key::Q, Modifiers::NONE);
    h.state_mut().run("view.layerMask", json!({"mode": "gray"})).unwrap();
    h.state_mut().sync_mask_targets();
    assert!(h.state().ui.mask_target);
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert!(doc(&h).quick_mask.is_some());
    assert!(!h.state().ui.mask_target && !h.state().layer_mask_targeted());
}

/// A History jump forward over a deletion, the end of Quick Mask and a second entry leaves the second session's row active
/// when the user had made the first one active again: the jump passes the states with no Quick Mask between them.
#[test]
fn a_forward_history_jump_over_two_sessions_keeps_the_second_row_active() {
    let mut h = in_quick_mask();
    tap(&mut h, Key::Delete, Modifiers::NONE);
    h.state_mut().run("channel.target", json!({"channel": "quickMask"})).unwrap();
    tap(&mut h, Key::Q, Modifiers::NONE);
    tap(&mut h, Key::Q, Modifiers::NONE);
    assert_eq!(row(&h, Row::QuickMask), (true, true));
    let last = history(&h).len() - 1;
    h.state_mut().run("history.selectState", json!({"state": 0})).unwrap();
    h.state_mut().run("history.selectState", json!({"state": last})).unwrap();
    assert!(doc(&h).quick_mask.is_some());
    assert_eq!((row(&h, Row::QuickMask), row(&h, Row::Composite).0), ((true, true), false));
    assert!(fill_changes_mask(&mut h));
}
