//! Undoing Enter Quick Mask targets the layer mask again when it was the target before (#19872).

use serde_json::json;

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply};
use crate::panels::{channels_panel, toolbar};

/// A white document with a transparent layer whose mask (all white) is the target, as after
/// clicking its thumbnail.
fn mask_targeted() -> Result<Box<PhotocraftApp>, String> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 40, "height": 30, "background": "white"}))?;
    app.run("layer.new.layer", json!({}))?;
    app.run("layer.layerMask.revealAll", json!({}))?;
    assert!(app.layer_mask_targeted());
    Ok(app)
}

/// Runs `id` as the menu does, or over automation (`engine.execute`).
fn step(app: &mut PhotocraftApp, id: &str, via_control: bool) -> Result<(), String> {
    if via_control {
        let ctx = app.ctx().clone();
        let (request, _reply) = ControlRequest::new("engine.execute", json!({"command": id}));
        let Reply::Done(reply) = crate::control::handle(app, &ctx, &request) else {
            return Err(format!("{id} must finish synchronously"));
        };
        assert_eq!(reply["ok"], true, "{reply}");
    } else {
        app.run(id, json!({}))?;
    }
    Ok(())
}

fn in_quick_mask(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|st| st.doc.quick_mask.is_some())
}

fn mask_row_targeted(app: &PhotocraftApp) -> bool {
    channels_panel::rows(app).iter().any(|row| row.key == channels_panel::Row::LayerMask && row.targeted)
}

fn history(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().map(|st| st.history.entries()).unwrap_or_default()
}

/// Fill with black and report whether it reached the mask and whether it reached the pixels.
fn fill_black_hits(app: &mut PhotocraftApp) -> Result<(bool, bool), String> {
    app.run("edit.fill", json!({"color": "#000000"}))?;
    let st = app.session.active().ok_or("no document")?;
    let layer = st.doc.layer(st.active_layer.ok_or("no active layer")?).ok_or("missing layer")?;
    let mask = layer.mask.as_ref().ok_or("missing layer mask")?.surface.sample_channel(10, 10, 0);
    let pixel = layer.surface().ok_or("missing layer pixels")?.rgba(10, 10);
    Ok((mask < 0.5, pixel[3] > 0.5))
}

#[test]
fn undoing_enter_quick_mask_targets_the_mask_again() -> Result<(), String> {
    for via_control in [false, true] {
        let mut app = mask_targeted()?;
        let mask_swatches = [app.session.tools.foreground, app.session.tools.background];
        step(&mut app, toolbar::QUICK_MASK, via_control)?;
        assert!(in_quick_mask(&app));
        step(&mut app, "edit.undo", via_control)?;

        assert!(!in_quick_mask(&app));
        assert!(app.layer_mask_targeted(), "the mask is the target again (control: {via_control})");
        assert!(mask_row_targeted(&app));
        assert_eq!([app.session.tools.foreground, app.session.tools.background], mask_swatches, "the mask's swatch pair");
        assert_eq!(fill_black_hits(&mut app)?, (true, false), "Fill hides through the mask (control: {via_control})");
    }
    Ok(())
}

#[test]
fn undoing_exit_then_enter_steps_back_through_quick_mask_to_the_mask() -> Result<(), String> {
    for via_control in [false, true] {
        let mut app = mask_targeted()?;
        step(&mut app, toolbar::QUICK_MASK, via_control)?;
        step(&mut app, toolbar::QUICK_MASK, via_control)?;
        let done = history(&app);
        assert!(!app.layer_mask_targeted(), "leaving Quick Mask targets the pixels");

        step(&mut app, "edit.undo", via_control)?;
        assert!(in_quick_mask(&app));
        assert!(!mask_row_targeted(&app), "the Quick Mask is the target");
        step(&mut app, "edit.undo", via_control)?;
        assert!(!in_quick_mask(&app));
        assert!(app.layer_mask_targeted(), "the mask is the target again (control: {via_control})");

        // Redo gives the targets doing the steps gave, with no history state of its own.
        step(&mut app, "edit.redo", via_control)?;
        assert!(in_quick_mask(&app));
        assert!(!app.layer_mask_targeted() && !mask_row_targeted(&app), "redone Enter targets the Quick Mask");
        step(&mut app, "edit.redo", via_control)?;
        assert!(!in_quick_mask(&app));
        assert!(!app.layer_mask_targeted(), "redone Exit targets the pixels");
        assert_eq!(history(&app), done);
        assert_eq!(fill_black_hits(&mut app)?, (false, true), "Fill after redone Exit paints the pixels");
    }
    Ok(())
}

/// A click in the History panel goes past Quick Mask in one step, to the target Undo and Redo reach there.
#[test]
fn a_jump_past_quick_mask_targets_what_undo_and_redo_do() -> Result<(), String> {
    let mut app = mask_targeted()?;
    let masked = history(&app).len() - 1;
    app.run(toolbar::QUICK_MASK, json!({}))?;
    app.run(toolbar::QUICK_MASK, json!({}))?;
    let jump = |app: &mut PhotocraftApp, state: usize| app.run("history.selectState", json!({"state": state}));
    jump(&mut app, masked)?;
    assert!(app.layer_mask_targeted(), "before Quick Mask the mask was the target");
    jump(&mut app, masked + 1)?;
    assert!(in_quick_mask(&app) && !mask_row_targeted(&app), "the Quick Mask is the target");
    jump(&mut app, masked)?;
    assert!(app.layer_mask_targeted());
    jump(&mut app, masked + 2)?;
    assert!(!app.layer_mask_targeted() && !mask_row_targeted(&app), "past Quick Mask the pixels are the target");
    assert_eq!(fill_black_hits(&mut app)?, (false, true), "Fill paints the pixels");
    // The mask's thumbnail clicked since: on the way back Quick Mask takes over from it again.
    jump(&mut app, masked)?;
    app.run("channel.target", json!({"channel": "composite"}))?;
    app.run(toolbar::QUICK_MASK, json!({}))?;
    app.run(toolbar::QUICK_MASK, json!({}))?;
    app.ui.mask_target = true;
    app.sync_mask_targets();
    assert!(app.layer_mask_targeted());
    jump(&mut app, masked)?;
    assert!(!app.layer_mask_targeted(), "the pixels were the target before Quick Mask");
    Ok(())
}

/// Quick Mask takes over by the layer active in its own state, not by the one the jump ends on.
#[test]
fn a_jump_past_quick_mask_on_another_layer_targets_what_undo_does() -> Result<(), String> {
    for on_pixels in [false, true] {
        let mut ends = Vec::new();
        for jump in [false, true] {
            let mut app = mask_targeted()?;
            let active = |app: &PhotocraftApp| app.session.active().and_then(|st| st.active_layer).map(|id| id.0);
            let pixels = active(&app);
            app.run("layer.newAdjustmentLayer.levels", json!({}))?;
            let (before, during) = if on_pixels { (active(&app), pixels) } else { (pixels, active(&app)) };
            app.run("layer.select", json!({"layer": before}))?;
            // The state to return to holds the pixels or the icon as the target, so it doesn't bring a mask back itself.
            app.run("channel.target", json!({"channel": "composite"}))?;
            let row = history(&app).len() - 1;
            app.run(toolbar::QUICK_MASK, json!({}))?;
            app.run("layer.select", json!({"layer": during}))?;
            app.run(toolbar::QUICK_MASK, json!({}))?;
            // As after a click on the thumbnail of the mask.
            app.ui.mask_target = true;
            app.sync_mask_targets();
            if jump {
                app.run("history.selectState", json!({"state": row}))?;
            } else {
                app.run("edit.undo", json!({}))?;
                assert!(in_quick_mask(&app));
                app.run("edit.undo", json!({}))?;
            }
            assert_eq!((in_quick_mask(&app), active(&app)), (false, before));
            ends.push(app.ui.mask_target);
        }
        assert_eq!(ends, [!on_pixels; 2], "Undo twice, then the jump (Quick Mask on the pixel layer: {on_pixels})");
    }
    Ok(())
}

/// Whether the layer mask's and the vector mask's thumbnails are the target after `steps` and then going `back` that many
/// states, by Undo and by one jump.
fn back_by_undo_and_by_a_jump(back: usize, steps: impl Fn(&mut PhotocraftApp) -> Result<(), String>) -> Result<[(bool, bool); 2], String> {
    let mut ends = [(false, false); 2];
    for (jump, end) in [false, true].into_iter().zip(&mut ends) {
        let mut app = mask_targeted()?;
        steps(&mut app)?;
        if jump {
            let state = history(&app).len() - 1 - back;
            app.run("history.selectState", json!({"state": state}))?;
        } else {
            for _ in 0..back {
                app.run("edit.undo", json!({}))?;
            }
        }
        *end = (app.ui.mask_target, app.ui.vector_mask_target);
    }
    Ok(ends)
}

fn click_mask_thumbnail(app: &mut PhotocraftApp) {
    app.ui.mask_target = true;
    app.sync_mask_targets();
}

/// Between the two states the layer had no such mask, so the thumbnail of the one added since is not the target.
#[test]
fn a_jump_past_a_state_without_the_mask_targets_what_undo_does() -> Result<(), String> {
    for kind in ["layerMask", "vectorMask"] {
        let ends = back_by_undo_and_by_a_jump(2, |app| {
            app.run("layer.new.layer", json!({}))?;
            app.run(&format!("layer.{kind}.revealAll"), json!({}))?;
            app.run("channel.target", json!({"channel": "composite"}))?;
            app.run(&format!("layer.{kind}.delete"), json!({}))?;
            app.run(&format!("layer.{kind}.revealAll"), json!({}))?;
            assert!(app.ui.mask_target || app.ui.vector_mask_target, "{kind}: the new mask is the target");
            Ok(())
        })?;
        assert_eq!(ends, [(false, false); 2], "{kind}");
    }
    Ok(())
}

/// The state before "B" has the mask as its target. New Channel "A" before it only brings the colours back.
#[test]
fn a_jump_past_a_state_that_targets_a_mask_targets_what_undo_does() -> Result<(), String> {
    for (mask, end) in [("mask", (true, false)), ("vectorMask", (false, true))] {
        let ends = back_by_undo_and_by_a_jump(2, |app| {
            app.run("layer.vectorMask.revealAll", json!({}))?;
            app.run("channel.target", json!({"channel": "composite"}))?;
            app.run("channel.new", json!({"name": "A"}))?;
            app.run("channel.target", json!({"channel": mask}))?;
            app.run("channel.new", json!({"name": "B"}))?;
            app.run("channel.target", json!({"channel": "composite"}))?;
            Ok(())
        })?;
        assert_eq!(ends, [end; 2], "{mask}");
    }
    Ok(())
}

/// Going back, Quick Mask takes over from the mask first, and the state before Quick Mask targets the mask again.
#[test]
fn a_jump_past_quick_mask_and_a_new_channel_targets_what_undo_does() -> Result<(), String> {
    let ends = back_by_undo_and_by_a_jump(3, |app| {
        app.run("channel.target", json!({"channel": "composite"}))?;
        app.run("channel.new", json!({}))?;
        app.run("channel.target", json!({"channel": "composite"}))?;
        click_mask_thumbnail(app);
        app.run(toolbar::QUICK_MASK, json!({}))?;
        app.run(toolbar::QUICK_MASK, json!({}))?;
        click_mask_thumbnail(app);
        Ok(())
    })?;
    assert_eq!(ends, [(true, false); 2]);
    Ok(())
}

/// The mask's thumbnail clicked while Quick Mask is on is the target after it, so a jump within Quick Mask leaves it.
#[test]
fn a_jump_within_quick_mask_keeps_a_thumbnail_clicked_there() -> Result<(), String> {
    let ends = back_by_undo_and_by_a_jump(2, |app| {
        app.run(toolbar::QUICK_MASK, json!({}))?;
        app.run("edit.fill", json!({"color": "#000000"}))?;
        app.run("edit.fill", json!({"color": "#ffffff"}))?;
        click_mask_thumbnail(app);
        Ok(())
    })?;
    assert_eq!(ends, [(true, false); 2]);
    Ok(())
}

#[test]
fn undoing_enter_quick_mask_keeps_a_pixel_target() -> Result<(), String> {
    let mut app = mask_targeted()?;
    app.run("channel.target", json!({"channel": "composite"}))?;
    assert!(!app.layer_mask_targeted());
    app.run(toolbar::QUICK_MASK, json!({}))?;
    app.run("edit.undo", json!({}))?;
    assert!(!app.layer_mask_targeted());
    assert_eq!(fill_black_hits(&mut app)?, (false, true));
    Ok(())
}
