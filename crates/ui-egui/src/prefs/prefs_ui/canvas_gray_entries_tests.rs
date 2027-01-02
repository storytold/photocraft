//! #25945: the canvas colour entries Black, Dark Gray, Medium Gray and Light Gray get steadily lighter, Default and
//! Custom keep their behaviour, and the canvas and the pasteboard sampling read the same colour.

use serde_json::json;

use super::*;
use crate::{PhotocraftApp, Services};

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), Services::default())
}

fn set(app: &mut PhotocraftApp, value: &str) {
    app.run("prefs.set", json!({"path": "interface.canvasColor", "value": value})).unwrap();
}

#[test]
fn canvas_greys_get_lighter_from_black_to_light_gray() {
    let mut app = app();
    let mut shades = Vec::new();
    for entry in ["black", "darkGray", "mediumGray", "lightGray"] {
        set(&mut app, entry);
        let color = slot_color(&app, PasteboardSlot::Standard).expect("a grey entry is a colour");
        assert_eq!(pasteboard_color(&app), Some(color), "{entry}: the canvas reads the slot colour");
        assert!(color.r() == color.g() && color.g() == color.b(), "{entry} is a neutral grey");
        shades.push(color.r());
    }
    assert_eq!(shades[0], 0, "Black stays black");
    assert!(shades.windows(2).all(|pair| pair[0] < pair[1]), "Dark < Medium < Light Gray: {shades:?}");
}

#[test]
fn default_and_custom_keep_their_behaviour() {
    let mut app = app();
    set(&mut app, "default");
    assert_eq!(slot_color(&app, PasteboardSlot::Standard), None);
    app.run("prefs.set", json!({"values": {"interface.canvasColor": "custom", "interface.canvasCustomColor": "#123456"}})).unwrap();
    assert_eq!(slot_color(&app, PasteboardSlot::Standard), Some(Color32::from_rgb(0x12, 0x34, 0x56)));
}
