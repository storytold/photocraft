//! #32133: the picker of a spot channel's ink is titled Color Picker (Spot Color).

use craft::ui::dialog::DialogId;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::{open, open_new_channel, open_new_spot};
use crate::PhotocraftApp;

/// The titles of the open dialogs after a click on the Color swatch of the dialog `opener` opens, with the radio button
/// `choose` clicked before that.
fn titles(opener: impl FnOnce(&mut PhotocraftApp) -> DialogId, choose: Option<&str>) -> Vec<String> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app.run("channel.new", json!({"name": "Alpha"})).unwrap();
    // The spot channel is above the alpha channel.
    app.run("channel.newSpot", json!({"name": "Ink"})).unwrap();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(900.0, 750.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if ui.ctx().fonts(|fonts| fonts.families().contains(&egui::FontFamily::Name("medium".into()))) {
                crate::dialogs::run(app, ui);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    opener(h.state_mut());
    h.run_steps(4);
    if let Some(choice) = choose {
        h.get_by_role_and_label(Role::RadioButton, choice).click();
        h.run_steps(4);
        let toggled = h.get_by_role_and_label(Role::RadioButton, choice).accesskit_node().toggled();
        assert_eq!(toggled, Some(egui::accesskit::Toggled::True), "{choice} is chosen");
    }
    h.get_by_role_and_label(Role::ColorWell, "Color").click();
    h.run_steps(4);
    h.query_all_by_role(Role::Dialog).filter_map(|node| node.accesskit_node().label()).collect()
}

fn has(titles: &[String], title: &str) -> bool {
    titles.iter().any(|t| t == title)
}

#[test]
fn a_spot_channels_ink_names_the_picker() {
    let new_spot = titles(|app| open_new_spot(app).unwrap(), None);
    assert!(has(&new_spot, "Color Picker (Spot Color)"), "New Spot Channel: {new_spot:?}");
    let options = titles(|app| open(app, &json!(0)).unwrap(), None);
    assert!(has(&options, "Color Picker (Spot Color)"), "a spot channel's options: {options:?}");
}

#[test]
fn new_and_alpha_channels_name_the_picker_even_before_converting_to_spot() {
    let new_channel = titles(|app| open_new_channel(app).unwrap(), None);
    assert!(has(&new_channel, "Color Picker (Channel Color)"), "New Channel: {new_channel:?}");
    let alpha = titles(|app| open(app, &json!(1)).unwrap(), None);
    assert!(has(&alpha, "Color Picker (Channel Color)"), "an alpha channel's options: {alpha:?}");
    let turning_spot = titles(|app| open(app, &json!(1)).unwrap(), Some("Spot Color"));
    assert!(has(&turning_spot, "Color Picker (Channel Color)"), "Spot Color chosen, not a spot channel yet: {turning_spot:?}");
}
