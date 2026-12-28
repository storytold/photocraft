//! Redo of Add Layer Mask targets the mask again, as adding it does (#31478).

use serde_json::json;

use crate::PhotocraftApp;

const ADD: [&str; 4] = ["layer.layerMask.revealAll", "layer.layerMask.hideAll", "layer.layerMask.revealSelection", "layer.layerMask.hideSelection"];

/// A white document with a transparent layer, a selection and its own pair of layer colours.
fn layer_targeted() -> Result<Box<PhotocraftApp>, String> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 40, "height": 30, "background": "white"}))?;
    app.run("layer.new.layer", json!({}))?;
    app.run("tools.setColors", json!({"foreground": "#c81e28", "background": "#1478c8"}))?;
    app.run("select.rect", json!({"x": 5, "y": 5, "width": 20, "height": 20}))?;
    Ok(app)
}

fn swatches(app: &PhotocraftApp) -> [[f32; 4]; 2] {
    [app.session.tools.foreground, app.session.tools.background]
}

/// The mask's sample and the layer's alpha at a point.
fn mask_and_alpha(app: &PhotocraftApp) -> Result<(f32, f32), String> {
    let st = app.session.active().ok_or("no document")?;
    let layer = st.doc.layer(st.active_layer.ok_or("no active layer")?).ok_or("missing layer")?;
    let mask = layer.mask.as_ref().ok_or("missing layer mask")?.surface.sample_channel(10, 10, 0);
    Ok((mask, layer.surface().ok_or("missing layer pixels")?.rgba(10, 10)[3]))
}

/// Fills with the opposite of what the mask holds: whether it reached the mask, and whether the pixels.
fn fill_hits(app: &mut PhotocraftApp) -> Result<(bool, bool), String> {
    let before = mask_and_alpha(app)?;
    app.run("edit.fill", json!({"color": if before.0 > 0.5 { "#000000" } else { "#ffffff" }}))?;
    let after = mask_and_alpha(app)?;
    Ok(((after.0 - before.0).abs() > 0.5, (after.1 - before.1).abs() > 0.5))
}

#[test]
fn redo_of_add_layer_mask_targets_the_mask_again() -> Result<(), String> {
    for id in ADD {
        let mut app = layer_targeted()?;
        let layer_pair = swatches(&app);
        app.run(id, json!({}))?;
        let mask_pair = swatches(&app);
        assert_ne!(mask_pair, layer_pair, "{id}");
        for round in 0..2 {
            app.run("edit.undo", json!({}))?;
            assert!(!app.layer_mask_targeted() && !app.ui.mask_target, "{id}, {round}: undo targets the pixels");
            assert_eq!(swatches(&app), layer_pair, "{id}, {round}");
            app.run("edit.redo", json!({}))?;
            assert!(app.layer_mask_targeted() && app.ui.mask_target, "{id}, {round}: redo targets the mask");
            assert_eq!(swatches(&app), mask_pair, "{id}, {round}");
        }
        assert_eq!(fill_hits(&mut app)?, (true, false), "{id}: Fill changes the mask only");
    }
    Ok(())
}

/// Adding a mask takes the Channels panel off a colour row; undo leaves the composite, as before, with every eye on.
#[test]
fn a_colour_channel_targeted_before_or_after_the_undo_gives_way_to_the_mask() -> Result<(), String> {
    for (before, after) in [(Some("red"), None), (None, Some("green"))] {
        let mut app = layer_targeted()?;
        if let Some(channel) = before {
            app.run("channel.target", json!({"channel": channel}))?;
        }
        app.run(ADD[0], json!({}))?;
        app.run("edit.undo", json!({}))?;
        if let Some(channel) = after {
            app.run("channel.target", json!({"channel": channel}))?;
        }
        app.run("edit.redo", json!({}))?;
        assert!(app.layer_mask_targeted(), "{before:?}, {after:?}");
        let view = &app.session.active().ok_or("no document")?.channel_view;
        assert_eq!(view.visible_colors(3), 3, "{before:?}, {after:?}");
    }
    Ok(())
}

/// Adding a mask leaves a targeted alpha channel the target, and so does redo.
#[test]
fn redo_keeps_an_alpha_channel_that_adding_the_mask_kept() -> Result<(), String> {
    use photocraft_engine::channel_cmds::ChannelTarget;
    let mut app = layer_targeted()?;
    app.run("channel.new", json!({}))?;
    let target = |app: &PhotocraftApp| app.session.active().map(|st| st.channel_view.target);
    app.run(ADD[0], json!({}))?;
    assert_eq!(target(&app), Some(ChannelTarget::Alpha(0)));
    app.run("edit.undo", json!({}))?;
    app.run("edit.redo", json!({}))?;
    assert_eq!(target(&app), Some(ChannelTarget::Alpha(0)));
    assert!(!app.layer_mask_targeted());
    Ok(())
}

/// A mask added to a layer that is not active is not targeted, by adding or by redo.
#[test]
fn redo_of_a_mask_on_another_layer_keeps_the_pixels_the_target() -> Result<(), String> {
    let mut app = layer_targeted()?;
    let other = app.session.active().and_then(|st| st.active_layer).ok_or("no active layer")?;
    app.run("layer.new.layer", json!({}))?;
    app.run(ADD[0], json!({"layer": other.0}))?;
    assert!(!app.layer_mask_targeted());
    app.run("edit.undo", json!({}))?;
    app.run("edit.redo", json!({}))?;
    assert!(!app.layer_mask_targeted());
    Ok(())
}
