//! #28562: in a Lab 8-bit document the toolbar chips draw each colour's grey in the Gray working space (measured with
//! Gray Gamma 2.2: 220,30,30 as 115) with one channel, a layer mask or an alpha channel targeted. The composite, two
//! channels and the cases that were not measured draw as before; the stored colours keep their RGB values.

use serde_json::json;

use super::{QUICK_MASK, chip_colors};
use crate::PhotocraftApp;

#[test]
fn lab_chips_are_the_working_gray_with_one_channel_a_mask_or_an_alpha_channel_targeted() -> Result<(), String> {
    for depth in [8, 16] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("edit.colorSettings", json!({"workingGray": "gray-gamma-2.2"}))?;
        app.run("file.new", json!({"width": 8, "height": 8, "mode": "lab", "depth": depth}))?;
        app.run("layer.new.layer", json!({"name": "Top"}))?;
        app.run("layer.layerMask.revealAll", json!({}))?;
        app.run("channel.new", json!({"name": "Alpha 1"}))?;
        app.run("channel.target", json!({"channel": "composite"}))?;
        app.run("tools.setColors", json!({"foreground": "#dc1e1e", "background": "#ffffff"}))?;
        let stored = [app.session.tools.foreground, app.session.tools.background];
        assert_eq!(chip_colors(&app), stored, "{depth} bit: composite");
        app.session.active_mut().ok_or("no document")?.channel_view.selected_colors = vec![1, 2];
        assert_eq!(chip_colors(&app), stored, "{depth} bit: two channels");
        for channel in [json!({"color": 0}), json!("mask"), json!({"alpha": 0})] {
            app.run("channel.target", json!({"channel": channel}))?;
            // After the target: a mask and an alpha channel bring their own pair of colours.
            app.run("tools.setColors", json!({"foreground": "#dc1e1e", "background": "#ffffff"}))?;
            let [fg, bg] = chip_colors(&app).map(|c| egui::Color32::from(crate::panels::color::srgba(c)));
            let grey = fg.r() == fg.g() && fg.g() == fg.b();
            let measured = grey && fg.r().abs_diff(115) <= 2;
            assert_eq!(measured, depth == 8, "{depth} bit, {channel}: {fg:?}");
            assert_eq!(bg, egui::Color32::WHITE, "{depth} bit, {channel}");
            assert_eq!([app.session.tools.foreground, app.session.tools.background], stored, "{depth} bit, {channel}: the stored colours keep their RGB");
        }
        // Quick Mask in Lab was not measured and keeps the plain level.
        app.run("channel.target", json!({"channel": "composite"}))?;
        app.run(QUICK_MASK, json!({}))?;
        app.run("tools.setColors", json!({"foreground": "#dc1e1e", "background": "#ffffff"}))?;
        assert!(app.session.tools.quick_mask_on);
        assert_eq!(egui::Color32::from(crate::panels::color::srgba(chip_colors(&app)[0])).r(), 87, "{depth} bit: Quick Mask");
    }
    Ok(())
}
