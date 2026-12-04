//! The Color Picker reads a targeted Multichannel spot's working Gray tone (#19722).

use super::PhotocraftApp;
use crate::canvas::testing::{clear_of_dialogs, click, frame};
use crate::color_picker_ui::{open_for_target, rgb_hex, testing::current};
use serde_json::json;

#[test]
fn the_color_picker_samples_the_first_or_targeted_multichannel_ink_as_gray() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 100, "background": "transparent"})).expect("make the RGB source");
    app.run("shape.create", json!({"kind": "rect", "rect": [0, 0, 100, 100], "fill": "#ff8000"})).expect("make the orange patch");
    app.run("shape.create", json!({"kind": "rect", "rect": [100, 0, 100, 100], "fill": "#00ffff"})).expect("make the cyan patch");
    app.run("image.mode.multichannel", json!({})).expect("convert the RGB image to spot inks");

    for (target, samples) in [
        (json!("composite"), vec![([50.0, 25.0], "#ffffff", 0.0), ([150.0, 25.0], "#000000", 100.0)]),
        (json!(1), vec![([50.0, 25.0], "#959595", 100.0 * 127.0 / 255.0)]),
    ] {
        app.run("channel.target", json!({"channel": target})).expect("target the visible inks");
        let id = open_for_target(&mut app, "foreground", "Foreground Color", [0.0; 3]).expect("open the Color Picker");
        frame(&mut app);
        for (point, expected, percent) in samples {
            clear_of_dialogs(&mut app, point);
            click(&mut app, point, egui::Modifiers::NONE);
            let color = current(&app, id).expect("the sampled color");
            assert_eq!(rgb_hex(color.color), expected);
            let model = color.model.expect("the sampled tone retains its Gray value");
            assert_eq!(model.model, "gray");
            assert!((model.values[0] - percent).abs() < 0.01);
        }
        crate::dialogs::testing::cancel(&mut app, id).expect("close the Color Picker");
    }
}

#[test]
fn the_color_picker_keeps_composite_color_in_an_rgb_document() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 80, "height": 60, "background": "transparent"})).expect("make the RGB source");
    app.run("shape.create", json!({"kind": "rect", "rect": [0, 0, 40, 40], "fill": "#ff8000"})).expect("make the orange patch");
    let id = open_for_target(&mut app, "foreground", "Foreground Color", [0.0; 3]).expect("open the Color Picker");
    frame(&mut app);
    clear_of_dialogs(&mut app, [20.0, 20.0]);
    click(&mut app, [20.0, 20.0], egui::Modifiers::NONE);
    let color = current(&app, id).expect("the sampled color");
    assert_eq!(rgb_hex(color.color), "#ff8000");
    assert!(color.model.is_none(), "the ordinary RGB sample has no Gray metadata");
}
