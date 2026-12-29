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

fn click_mask_thumbnail(app: &mut PhotocraftApp) {
    app.ui.mask_target = true;
    app.sync_mask_targets();
}

fn jump_back(app: &mut PhotocraftApp, states: usize) -> Result<(), String> {
    let state = history(app).len() - 1 - states;
    app.run("history.selectState", json!({"state": state})).map(drop)
}

/// A click in the History panel goes past Quick Mask in one step and keeps the target, whatever the states passed targeted
/// (#28048).
#[test]
fn a_jump_past_quick_mask_keeps_the_target() -> Result<(), String> {
    for thumbnail in [false, true] {
        let mut app = mask_targeted()?;
        app.run(toolbar::QUICK_MASK, json!({}))?;
        app.run(toolbar::QUICK_MASK, json!({}))?;
        assert!(!app.layer_mask_targeted(), "leaving Quick Mask targets the pixels");
        if thumbnail {
            click_mask_thumbnail(&mut app);
        }
        jump_back(&mut app, 2)?;
        assert_eq!(app.layer_mask_targeted(), thumbnail);
        assert_eq!(fill_black_hits(&mut app)?, (thumbnail, !thumbnail), "Fill paints on the target");
    }
    Ok(())
}

/// Quick Mask is the target while it is on, and the layer mask after a jump out of it (#32669). The mask's thumbnail clicked
/// there stays the target for after it.
#[test]
fn a_jump_out_of_quick_mask_targets_the_layer_mask() -> Result<(), String> {
    for thumbnail in [false, true] {
        let mut app = mask_targeted()?;
        app.run(toolbar::QUICK_MASK, json!({}))?;
        app.run("edit.fill", json!({"color": "#000000"}))?;
        if thumbnail {
            click_mask_thumbnail(&mut app);
        }
        jump_back(&mut app, 1)?;
        assert!(in_quick_mask(&app) && !app.layer_mask_targeted());
        assert_eq!(app.ui.mask_target, thumbnail);
        jump_back(&mut app, 1)?;
        assert!(!in_quick_mask(&app) && app.layer_mask_targeted());
        assert_eq!(fill_black_hits(&mut app)?, (true, false), "Fill paints on the target");
    }
    Ok(())
}

/// The channel that was the target is not there in the state reached: the layer mask is the target (#32669), although the
/// pixels were before New Channel.
#[test]
fn a_jump_to_before_the_targeted_channel_makes_fill_paint_on_the_mask() -> Result<(), String> {
    let mut app = mask_targeted()?;
    app.run("channel.target", json!({"channel": "composite"}))?;
    for step in ["select.all", "channel.new", "select.deselect"] {
        app.run(step, json!({}))?;
    }
    jump_back(&mut app, 2)?;
    assert!(app.layer_mask_targeted() && mask_row_targeted(&app));
    assert_eq!(fill_black_hits(&mut app)?, (true, false), "Fill paints on the target");
    Ok(())
}

/// The thumbnail of a mask that is the target stays so while its layer is active and has one. After a channel that was the
/// target instead, the layer mask is (#32669), but a vector mask is not.
#[test]
fn a_jump_keeps_a_mask_the_target_while_it_is_there() -> Result<(), String> {
    for (kind, thumbnail) in [("layerMask", (true, false)), ("vectorMask", (false, true))] {
        let [add, delete] = ["revealAll", "delete"].map(|command| format!("layer.{kind}.{command}"));
        for (steps, kept) in [
            (["select.all", "select.deselect"], true),
            (["channel.new", "select.all"], kind == "layerMask"),
            ([delete.as_str(), add.as_str()], true),
            (["layer.new.layer", add.as_str()], false),
        ] {
            let mut app = mask_targeted()?;
            app.run("layer.new.layer", json!({}))?;
            app.run(&add, json!({}))?;
            let targets = |app: &PhotocraftApp| (app.ui.mask_target, app.ui.vector_mask_target);
            jump_back(&mut app, 0)?;
            assert_eq!(targets(&app), thumbnail);
            for step in steps {
                app.run(step, json!({}))?;
            }
            jump_back(&mut app, 2)?;
            assert_eq!(targets(&app), if kept { thumbnail } else { (false, false) }, "{kind}, back over {steps:?}");
        }
    }
    Ok(())
}

/// The mask that is the target is there in the state reached too, but another layer with a mask is active in it. Without the
/// colours the mask is the picture, too.
#[test]
fn a_jump_that_makes_another_layer_active_targets_its_pixels() -> Result<(), String> {
    for colors in [true, false] {
        let mut app = mask_targeted()?;
        let active = |app: &PhotocraftApp| app.session.active().and_then(|st| st.active_layer).map(|id| id.0);
        let first = active(&app);
        app.run("layer.new.layer", json!({}))?;
        app.run("layer.layerMask.revealAll", json!({}))?;
        let second = active(&app);
        app.run("select.all", json!({}))?;
        app.run("layer.select", json!({"layer": first}))?;
        click_mask_thumbnail(&mut app);
        for channel in ["red", "green", "blue"] {
            app.run("channel.setVisible", json!({"channel": channel, "visible": colors}))?;
        }
        assert!(app.layer_mask_targeted());
        jump_back(&mut app, 1)?;
        assert_eq!((active(&app), app.layer_mask_targeted()), (second, false), "colours shown: {colors}");
    }
    Ok(())
}

/// So does a smart object's filter mask, which can be the target before anything is painted on it, and its view.
#[test]
fn a_jump_keeps_the_filter_mask_the_target_unless_a_channel_was() -> Result<(), String> {
    // The last one shows the mask over a colour channel as the target, which the document before the step does not have.
    for (step, channel, painted, kept) in [
        ("select.all", None, false, true),
        ("select.all", None, true, true),
        ("channel.new", None, false, false),
        ("channel.new", None, true, false),
        ("image.mode.cmyk", Some("cyan"), true, false),
    ] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 40, "height": 30, "background": "white"}))?;
        app.run("layer.duplicate", json!({}))?;
        app.run("layer.smartObjects.convertToSmartObject", json!({}))?;
        app.run("filter.blur.gaussianBlur", json!({"radius": 2}))?;
        let layer = app.session.active().and_then(|st| st.active_layer).map(|id| id.0);
        app.select_filter_mask_target(layer);
        if painted {
            app.run("edit.fill", json!({"color": "#000000", "target": "filterMask"}))?;
            app.run("view.layerMask", json!({"mode": "gray", "mask": "filter"}))?;
        }
        let shown = |app: &PhotocraftApp| app.session.active().is_some_and(|st| photocraft_engine::mask_view_cmds::current(st).is_some());
        assert_eq!((app.filter_mask_targeted(), shown(&app)), (true, painted));
        app.run(step, json!({}))?;
        if let Some(channel) = channel {
            app.run("channel.target", json!({"channel": channel}))?;
            app.run("view.layerMask", json!({"mode": "gray", "mask": "filter"}))?;
            assert!(app.filter_mask_targeted(), "{step}: the mask shown over {channel} is the target");
        }
        jump_back(&mut app, 1)?;
        assert_eq!((app.filter_mask_targeted(), shown(&app)), (kept, kept && painted), "{step}, painted: {painted}");
    }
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
