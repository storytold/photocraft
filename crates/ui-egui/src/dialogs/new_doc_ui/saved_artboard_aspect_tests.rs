//! #28329: a saved New Document preset brings back Artboards and Pixel Aspect Ratio.

use super::*;
use photocraft_engine::presets::PresetsExt;

fn options(edit: impl FnOnce(&mut DocumentOptions)) -> DocumentOptions {
    let mut options = DocumentOptions::default();
    edit(&mut options);
    options
}

fn saved(name: &str, options: &DocumentOptions) -> (photocraft_engine::Session, DocumentSettings) {
    let mut s = photocraft_engine::Session::new();
    s.execute("document.presets.save", json!({"name": name, "settings": to_settings(options)})).unwrap();
    let settings = s.presets().documents.first().unwrap().settings.clone();
    (s, settings)
}

#[test]
fn a_saved_preset_brings_back_artboards_and_a_non_square_pixel_aspect() {
    let picked = options(|o| {
        o.artboard = true;
        o.pixel_aspect = "d1DvPal".into();
    });
    let (mut s, settings) = saved("Video", &picked);
    let back = to_options(&settings);
    assert!(back.artboard);
    assert_eq!(back.pixel_aspect, "d1DvPal");
    // After a restart the presets are read from their stored JSON.
    let stored = serde_json::to_value(&settings).unwrap();
    let reread: DocumentSettings = serde_json::from_value(stored).unwrap();
    assert_eq!(to_options(&reread), back);
    // `document.presets.get` carries both, and its params still make a document with artboards.
    let got = s.execute("document.presets.get", json!({"name": "Video"})).unwrap();
    assert_eq!(got["preset"]["settings"]["artboard"], json!(true));
    assert_eq!(got["preset"]["settings"]["pixelAspect"], json!("d1DvPal"));
    assert!(got["params"].get("pixelAspect").is_none(), "file.new does not take it");
    s.execute("file.new", got["params"].clone()).unwrap();
    assert_eq!(s.active().unwrap().doc.artboards().len(), 1);
}

#[test]
fn a_preset_stored_without_the_two_values_loads_as_today() {
    let stored =
        json!({"width": 800, "height": 600, "resolution": 72.0, "mode": "rgb", "depth": 8, "background": "white", "unit": "px", "resolutionUnit": "in"});
    let settings: DocumentSettings = serde_json::from_value(stored).unwrap();
    let options = to_options(&settings);
    assert!(!options.artboard);
    assert_eq!(options.pixel_aspect, SQUARE_PIXELS);
    assert!(settings.command_params().get("artboard").is_none());
}

#[test]
fn artboards_off_and_square_pixels_save_and_restore_as_they_were() {
    let (_, settings) = saved("Plain", &options(|_| {}));
    let back = to_options(&settings);
    assert!(!back.artboard);
    assert_eq!(back.pixel_aspect, SQUARE_PIXELS);
}
