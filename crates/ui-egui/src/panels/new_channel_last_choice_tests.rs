//! #27561: Create new channel and New Channel use the Color Indicates, colour and opacity confirmed last in the channel
//! dialogs, for every document and after a restart.

use std::sync::Arc;

use craft::settings::testing::MemoryFiles;
use craft::ui::dialog::DialogId;
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{AlphaChannel, ColorIndicates};
use serde_json::{Value, json};

use super::*;
use crate::channel_options_ui;
use crate::dialogs::new_layer_ui::testing::{fields, set};
use crate::dialogs::testing::{cancel, confirm, show};

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app
}

/// Sets `values` in dialog `id` and presses OK.
fn answer(app: &mut PhotocraftApp, id: DialogId, values: &Value) {
    show(app);
    for (field, value) in values.as_object().unwrap() {
        set(app, id, field, value.clone()).unwrap();
    }
    confirm(app, id).unwrap();
}

/// New Channel answered with `values`.
fn new_channel(app: &mut PhotocraftApp, values: &Value) {
    let id = channel_options_ui::open_new_channel(app).unwrap();
    answer(app, id, values);
}

/// A plain click on the footer's Create new channel: the channel it makes.
fn plain_click(app: &mut PhotocraftApp) -> AlphaChannel {
    let ctx = app.ctx().clone();
    let count = app.session.active().unwrap().doc.channels.len();
    apply_footer(app, &ctx, ChannelsFooterButton::New, &[], Mods::default());
    assert!(app.framework.dialogs.is_empty(), "no dialog");
    let channels = &app.session.active().unwrap().doc.channels;
    assert_eq!(channels.len(), count + 1);
    channels.last().unwrap().clone()
}

/// A channel's Color Indicates, colour as 8-bit values and opacity in percent.
fn settings(channel: &AlphaChannel) -> (ColorIndicates, [u8; 3], u8) {
    let rgb = channel.color.to_rgb().map(|v| (v * 255.0).round() as u8);
    (channel.indicates, rgb, (channel.opacity * 100.0).round() as u8)
}

/// The gray a channel holds everywhere.
fn gray(channel: &AlphaChannel) -> u8 {
    (channel.surface.sample_channel(8, 8, 0) * 255.0).round() as u8
}

const FIRST_USE: (ColorIndicates, [u8; 3], u8) = (ColorIndicates::MaskedAreas, [255, 0, 0], 50);

/// (0, 64, 192) at 80 % and Selected Areas, as the dialog's field values.
fn blue() -> Value {
    json!({"indicates": "selected", "color": [0.0, 64.0 / 255.0, 192.0 / 255.0], "opacity": 80.0})
}

const BLUE: (ColorIndicates, [u8; 3], u8) = (ColorIndicates::SelectedAreas, [0, 64, 192], 80);

#[test]
fn the_button_repeats_the_color_indicates_confirmed_last() {
    let mut app = app();
    let first = plain_click(&mut app);
    assert_eq!((gray(&first), settings(&first)), (0, FIRST_USE));
    new_channel(&mut app, &json!({"indicates": "selected"}));
    let white = plain_click(&mut app);
    assert_eq!((gray(&white), white.indicates), (255, ColorIndicates::SelectedAreas));
    new_channel(&mut app, &json!({"indicates": "masked"}));
    let black = plain_click(&mut app);
    assert_eq!((gray(&black), black.indicates), (0, ColorIndicates::MaskedAreas));
}

#[test]
fn the_button_and_the_dialog_take_colour_and_opacity_too_with_a_fresh_name() {
    let mut app = app();
    new_channel(&mut app, &blue());
    new_channel(&mut app, &json!({"name": "Sky"}));
    app.run("channel.rename", json!({"channel": 0, "name": "Alpha 1"})).unwrap();
    let made = plain_click(&mut app);
    assert_eq!((made.name.as_str(), settings(&made)), ("Alpha 2", BLUE));
    let id = channel_options_ui::open_new_channel(&mut app).unwrap();
    show(&mut app);
    let shown = fields(&app, id);
    let color = shown.color("color").unwrap().map(|v| (v * 255.0).round() as u8);
    assert_eq!((shown.text("indicates"), color, shown.number("opacity")), (Some("selected"), [0, 64, 192], Some(80.0)));
    assert_eq!(shown.text("name"), Some("Alpha 3"), "a fresh name, not the last one");
}

#[test]
fn cancel_keeps_what_was_remembered() {
    let mut app = app();
    new_channel(&mut app, &blue());
    let id = channel_options_ui::open_new_channel(&mut app).unwrap();
    show(&mut app);
    set(&mut app, id, "opacity", json!(10.0)).unwrap();
    set(&mut app, id, "indicates", json!("masked")).unwrap();
    cancel(&mut app, id).unwrap();
    assert_eq!(settings(&plain_click(&mut app)), BLUE);
}

#[test]
fn channel_options_set_it_for_an_alpha_channel_but_not_with_spot_color() {
    let mut app = app();
    plain_click(&mut app);
    let id = channel_options_ui::open(&mut app, &json!(0)).unwrap();
    answer(&mut app, id, &json!({"indicates": "masked", "color": [0.0, 1.0, 0.0], "opacity": 30.0}));
    let green = (ColorIndicates::MaskedAreas, [0, 255, 0], 30);
    assert_eq!(settings(&plain_click(&mut app)), green);
    let id = channel_options_ui::open(&mut app, &json!(0)).unwrap();
    answer(&mut app, id, &json!({"indicates": "spot", "color": [0.0, 0.0, 1.0], "opacity": 100.0}));
    assert_eq!(settings(&plain_click(&mut app)), green, "a spot color is not what an alpha channel gets");
}

/// Not measured, so kept: Quick Mask Options neither set nor use the remembered values.
#[test]
fn quick_mask_options_do_not_change_it() {
    let mut app = app();
    new_channel(&mut app, &blue());
    let id = channel_options_ui::open(&mut app, &json!("quickMask")).unwrap();
    answer(&mut app, id, &json!({"indicates": "masked", "color": [0.0, 1.0, 0.0], "opacity": 30.0}));
    assert_eq!(settings(&plain_click(&mut app)), BLUE);
}

#[test]
fn it_holds_for_another_document() {
    let mut app = app();
    new_channel(&mut app, &blue());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    assert_eq!(settings(&plain_click(&mut app)), BLUE);
}

/// The app launched over the settings in `files`, with a document open.
fn launch(files: &Arc<MemoryFiles>) -> Harness<'static, Box<PhotocraftApp>> {
    let files = Arc::clone(files);
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::testing::services_over(&files));
        app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
        app
    });
    h.run_steps(4);
    h
}

/// Confirms New Channel with [`blue`] in the app's own frames.
fn confirm_blue(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    let id = channel_options_ui::open_new_channel(h.state_mut()).unwrap();
    h.run_steps(4);
    for (field, value) in blue().as_object().unwrap() {
        set(h.state_mut(), id, field, value.clone()).unwrap();
    }
    confirm(h.state_mut(), id).unwrap();
    h.run_steps(4);
}

/// Reads the widgets, not the dialog's fields, which can differ from what is drawn.
#[test]
fn new_channel_draws_the_settings_confirmed_last() {
    let mut h = launch(&Arc::new(MemoryFiles::default()));
    confirm_blue(&mut h);
    channel_options_ui::open_new_channel(h.state_mut()).unwrap();
    h.run_steps(4);
    let selected = h.get_by_role_and_label(Role::RadioButton, "Selected Areas").accesskit_node().toggled();
    assert_eq!(selected, Some(Toggled::True));
    // The Layers panel has an Opacity field too; the new document's layer has 100 % there.
    let opacities = h.query_all_by_role(Role::SpinButton).filter(|node| node.accesskit_node().label().is_some_and(|label| label.starts_with("Opacity")));
    assert!(opacities.into_iter().any(|node| node.accesskit_node().numeric_value() == Some(80.0)));
}

/// Types into the drawn dialog: a form that draws the rows' defaults sends those with the new name.
#[test]
fn renaming_an_alpha_channel_hands_on_the_settings_it_has() {
    let mut h = launch(&Arc::new(MemoryFiles::default()));
    confirm_blue(&mut h);
    channel_options_ui::open(h.state_mut(), &json!(0)).unwrap();
    h.run_steps(4);
    h.event(egui::Event::Text("Sky".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    let renamed = h.state().session.active().unwrap().doc.channels[0].clone();
    assert_eq!((settings(&renamed), renamed.name.as_str()), (BLUE, "Sky"));
    assert_eq!(settings(&plain_click(h.state_mut())), BLUE);
}

#[test]
fn it_holds_after_a_restart() {
    let files = Arc::new(MemoryFiles::default());
    let mut h = launch(&files);
    confirm_blue(&mut h);
    drop(h);
    let mut again = launch(&files);
    assert_eq!(settings(&plain_click(again.state_mut())), BLUE);
    let mut fresh = launch(&Arc::new(MemoryFiles::default()));
    assert_eq!(settings(&plain_click(fresh.state_mut())), FIRST_USE);
}

#[test]
fn save_selection_and_the_bare_command_keep_their_own_defaults() {
    let mut app = app();
    new_channel(&mut app, &blue());
    app.run("select.rect", json!({"x": 2, "y": 2, "width": 4, "height": 4})).unwrap();
    let ctx = app.ctx().clone();
    apply_footer(&mut app, &ctx, ChannelsFooterButton::SaveSelection, &[], Mods::default());
    app.run("channel.new", json!({})).unwrap();
    let channels = &app.session.active().unwrap().doc.channels;
    assert_eq!(channels[1..].iter().map(settings).collect::<Vec<_>>(), [FIRST_USE, FIRST_USE]);
}
