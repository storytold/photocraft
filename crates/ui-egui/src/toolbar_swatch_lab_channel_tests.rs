//! #28562: in a Lab 8-bit document the toolbar chips draw each colour's grey in the Gray working space (measured with
//! Gray Gamma 2.2: 220,30,30 as 115) with one channel, a layer mask or an alpha channel targeted. The composite, two
//! channels and the cases that were not measured draw as before; the stored colours keep their RGB values.

use serde_json::json;

use super::{QUICK_MASK, chip_colors, grey_equivalent};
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
        // A non-grey background: its converted grey differs from its stored value, so a missing conversion shows.
        let colors = json!({"foreground": "#dc1e1e", "background": "#1e78dc"});
        app.run("tools.setColors", colors.clone())?;
        let stored = [app.session.tools.foreground, app.session.tools.background];
        assert_eq!(chip_colors(&app), stored, "{depth} bit: composite");
        // The colour target with two channels selected: the chips keep the stored colours.
        app.run("channel.target", json!({"colors": [1, 2]}))?;
        assert!(photocraft_engine::color_channels::selected(&app.session).is_some_and(|c| c.len() == 2), "{depth} bit: two channels targeted");
        app.run("tools.setColors", colors.clone())?;
        assert_eq!(chip_colors(&app), stored, "{depth} bit: two channels");
        for channel in [json!({"color": 0}), json!("mask"), json!({"alpha": 0})] {
            app.run("channel.target", json!({"channel": channel}))?;
            // After the target: a mask and an alpha channel bring their own pair of colours.
            app.run("tools.setColors", colors.clone())?;
            let chips = chip_colors(&app);
            let [fg, bg] = chips.map(|c| egui::Color32::from(crate::panels::color::srgba(c)));
            let is_grey = |c: egui::Color32| c.r() == c.g() && c.g() == c.b();
            if depth == 8 {
                // Measured with Gray Gamma 2.2: 220,30,30 is grey 115; the background converts the same way.
                assert!(is_grey(fg) && fg.r().abs_diff(115) <= 2, "{depth} bit, {channel}: {fg:?}");
                let expected_bg = grey_equivalent(&app.session, stored[1]).ok_or("no conversion")?;
                assert_eq!(chips[1], expected_bg, "{depth} bit, {channel}: background {bg:?}");
                assert!(is_grey(bg) && bg != egui::Color32::from(crate::panels::color::srgba(stored[1])), "{depth} bit, {channel}: background {bg:?}");
            } else if channel == json!({"color": 0}) {
                // A single colour channel at 16 bit keeps the stored colours.
                assert_eq!(chips, stored, "{depth} bit, {channel}");
            } else {
                // A mask and an alpha channel at 16 bit keep the plain level of each colour.
                let plain = stored.map(|c| {
                    let g = photocraft_color::convert::rgb_to_gray([c[0], c[1], c[2]]).clamp(0.0, 1.0);
                    [g, g, g, c[3]]
                });
                assert_eq!(chips, plain, "{depth} bit, {channel}");
            }
            assert_eq!([app.session.tools.foreground, app.session.tools.background], stored, "{depth} bit, {channel}: the stored colours keep their RGB");
        }
        // Quick Mask in Lab was not measured and keeps the plain level.
        app.run("channel.target", json!({"channel": "composite"}))?;
        app.run(QUICK_MASK, json!({}))?;
        app.run("tools.setColors", colors)?;
        assert!(app.session.tools.quick_mask_on);
        assert_eq!(egui::Color32::from(crate::panels::color::srgba(chip_colors(&app)[0])).r(), 87, "{depth} bit: Quick Mask");
    }
    Ok(())
}
