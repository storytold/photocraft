//! The Color Picker dialog has no screen eyedropper button, as in the reference application (#17017): whichever chip
//! opens it, it samples by a click on the canvas only.

use egui_kittest::{Harness, kittest::Queryable};
use serde_json::json;

use super::*;

const SCREEN_BUTTON: &str = "Sample color from the screen";

/// The picker is drawn in its full layout (Only Web Colors under the field) and has no screen eyedropper button.
fn assert_no_screen_button(h: &mut Harness<'static, Box<PhotocraftApp>>, opener: &str) {
    h.run_steps(4);
    assert!(h.query_by_label("Only Web Colors").is_some(), "{opener}: the full Color Picker is shown");
    assert!(h.query_by_label(SCREEN_BUTTON).is_none(), "{opener}: the Color Picker shows a screen eyedropper button");
}

/// The three places that build the dialog: this module, Layer Style and the text styles.
#[test]
fn no_color_picker_has_a_screen_button() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width":160,"height":120})).unwrap();
    let mut h = super::tests::harness(app);
    let id = open(h.state_mut(), "foreground");
    assert_no_screen_button(&mut h, "foreground");
    crate::dialogs::testing::cancel(h.state_mut(), id).unwrap();

    let parent = crate::layer_style::open(h.state_mut(), Some("colorOverlay")).expect("the Layer Style dialog opens");
    let id = crate::dialogs::layer_style::color_picker::open(h.state_mut(), parent.value(), "fx1", "color", None).expect("the picker opens");
    assert_no_screen_button(&mut h, "Layer Style");
    crate::dialogs::testing::cancel(h.state_mut(), id).unwrap();
    crate::dialogs::testing::cancel(h.state_mut(), parent).unwrap();
    h.run_steps(2);

    let style = h.state_mut().run("type.characterStyle.new", json!({"fromSelection":false,"attrs":{"color":"#ff0000"}})).unwrap()["id"].as_u64().unwrap();
    let kind = crate::type_panels_ui::color_picker::Kind::Character;
    crate::type_panels_ui::color_picker::open(h.state_mut(), kind, u32::try_from(style).unwrap()).expect("the text style picker opens");
    assert_no_screen_button(&mut h, "Character Style Options");
}
