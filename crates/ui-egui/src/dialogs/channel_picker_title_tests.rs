//! #31191: the picker of a new or alpha channel's color is titled Color Picker (Channel Color).

use serde_json::json;

use super::super::{open, open_new_channel};
use super::{has, titles};

#[test]
fn new_and_alpha_channels_name_the_picker_even_before_converting_to_spot() {
    let new_channel = titles(|app| open_new_channel(app).unwrap(), None);
    assert!(has(&new_channel, "Color Picker (Channel Color)"), "New Channel: {new_channel:?}");
    let alpha = titles(|app| open(app, &json!(1)).unwrap(), None);
    assert!(has(&alpha, "Color Picker (Channel Color)"), "an alpha channel's options: {alpha:?}");
    let turning_spot = titles(|app| open(app, &json!(1)).unwrap(), Some("Spot Color"));
    assert!(has(&turning_spot, "Color Picker (Channel Color)"), "Spot Color chosen, not a spot channel yet: {turning_spot:?}");
}
