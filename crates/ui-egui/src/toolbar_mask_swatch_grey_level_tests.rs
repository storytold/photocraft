//! #27758: with a layer mask targeted or in Quick Mask, the toolbar chips draw each colour's grey level as the Gray
//! working space shows it. The stored colours keep their RGB values. An alpha channel and documents that are not
//! RGB 8-bit keep drawing the plain level.

use serde_json::json;

use super::{QUICK_MASK, chip_colors};
use crate::PhotocraftApp;

fn app_with_mask(depth: u32) -> Result<Box<PhotocraftApp>, String> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 8, "height": 8, "mode": "rgb", "depth": depth}))?;
    app.run("layer.new.layer", json!({"name": "Top"}))?;
    app.run("layer.layerMask.revealAll", json!({}))?;
    app.run("channel.new", json!({"name": "Alpha 1"}))?;
    Ok(app)
}

/// The 8-bit greys or colours the chips draw with `channel` targeted, for these two stored colours.
fn drawn(app: &mut PhotocraftApp, channel: serde_json::Value, fg: &str, bg: &str) -> Result<[egui::Color32; 2], String> {
    app.run("channel.target", json!({"channel": channel}))?;
    app.run("tools.setColors", json!({"foreground": fg, "background": bg}))?;
    let stored = [app.session.tools.foreground, app.session.tools.background];
    let chips = chip_colors(app).map(|c| egui::Color32::from(crate::panels::color::srgba(c)));
    assert_eq!([app.session.tools.foreground, app.session.tools.background], stored, "the stored colours do not change");
    Ok(chips)
}

#[test]
fn a_layer_mask_and_quick_mask_draw_the_greys_of_one_colour_channel() -> Result<(), String> {
    let (fg, bg) = ("#c81e28", "#1478c8");
    let mut app = app_with_mask(8)?;
    let channel = drawn(&mut app, json!("red"), fg, bg)?;
    let plain = drawn(&mut app, json!({"alpha": 0}), fg, bg)?;
    assert_ne!(channel, plain);
    assert_eq!(drawn(&mut app, json!("mask"), fg, bg)?, channel, "layer mask");
    let ends = [egui::Color32::WHITE, egui::Color32::BLACK];
    assert_eq!(drawn(&mut app, json!("mask"), "#ffffff", "#000000")?, ends, "layer mask");
    app.run("channel.target", json!({"channel": "composite"}))?;
    app.run(QUICK_MASK, json!({}))?;
    assert!(app.session.tools.quick_mask_on);
    app.run("tools.setColors", json!({"foreground": fg, "background": bg}))?;
    let quick = chip_colors(&app).map(|c| egui::Color32::from(crate::panels::color::srgba(c)));
    assert_eq!(quick, channel, "Quick Mask");
    // An alpha channel targeted while Quick Mask is on keeps the plain level.
    app.run("channel.target", json!({"channel": {"alpha": 0}}))?;
    assert!(app.session.tools.quick_mask_on);
    assert!(crate::panels::color::alpha_target(&app));
    let quick_alpha = chip_colors(&app).map(|c| egui::Color32::from(crate::panels::color::srgba(c)));
    assert_eq!(quick_alpha, plain, "Quick Mask with an alpha channel");
    Ok(())
}

#[test]
fn a_mask_in_a_16_bit_document_draws_as_an_alpha_channel_does() -> Result<(), String> {
    let (fg, bg) = ("#c81e28", "#1478c8");
    let mut app = app_with_mask(16)?;
    let plain = drawn(&mut app, json!({"alpha": 0}), fg, bg)?;
    assert_eq!(drawn(&mut app, json!("mask"), fg, bg)?, plain);
    Ok(())
}
