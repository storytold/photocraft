//! The Color Picker reads a targeted Multichannel alpha channel's tone as Gray (#25359).

use crate::PhotocraftApp;
use crate::canvas::testing::{clear_of_dialogs, click, frame};
use crate::color_picker_ui::{open_for_target, rgb_hex, testing::current};
use photocraft_doc::{AlphaChannel, Color, ColorMode, Document, PixelFormat, SampleType};
use photocraft_geom::{Rect, Size};
use photocraft_raster::Surface;
use serde_json::json;

#[test]
fn the_color_picker_samples_a_targeted_multichannel_alpha_channel_as_gray() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let mut doc = Document::new("Spot and alpha", Size::new(200, 100), ColorMode::Multichannel, SampleType::U8);
    let format = PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false);
    let spot = Surface::with_default(format, &[1.0]);
    doc.channels.push(AlphaChannel { spot: Some((Color::BLACK, 0.0)), ..AlphaChannel::new("Spot ink", spot) });
    let mut tone = Surface::with_default(format, &[0.0]);
    tone.fill_rect(Rect::new(0, 0, 100, 100), &[1.0]);
    doc.channels.push(AlphaChannel::new("Alpha 1", tone));
    assert!(doc.is_multichannel_inks_only(), "the document has no process pixels");
    app.session.add_document(doc, None);
    app.run("channel.target", json!({"channel": 1})).expect("target the alpha channel");

    let id = open_for_target(&mut app, "foreground", "Foreground Color", [0.0; 3]).expect("open the Color Picker");
    frame(&mut app);
    for (point, expected, percent) in [([50.0, 25.0], "#ffffff", 0.0), ([150.0, 25.0], "#000000", 100.0)] {
        clear_of_dialogs(&mut app, point);
        click(&mut app, point, egui::Modifiers::NONE);
        let color = current(&app, id).expect("the sampled color");
        let model = color.model.expect("the sampled tone retains its Gray value");
        assert_eq!(model.model, "gray");
        assert!((model.values[0] - percent).abs() < 0.01);
        assert_eq!(rgb_hex(color.color), expected);
    }
}
