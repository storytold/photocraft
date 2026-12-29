//! #32126: New Spot Channel opens with the name, colour and solidity last confirmed in it, an automatic name excepted,
//! and with those of a spot channel whose options were changed; Cancel changes none of it.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog};
use serde_json::{Value, json};

use super::{open, open_new_spot};
use crate::PhotocraftApp;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app
}

fn values(app: &PhotocraftApp, id: DialogId) -> DialogFields {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open").fields().clone()
}

fn set(app: &mut PhotocraftApp, id: DialogId, field: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, field, value).unwrap();
}

/// New Spot Channel opened and shown: its name, colour as hex and solidity. Closed again unconfirmed.
fn opens_with(app: &mut PhotocraftApp) -> (String, String, f64) {
    let id = open_new_spot(app).unwrap();
    crate::dialogs::testing::show(app);
    let f = values(app, id);
    let shown = (f.text("name").unwrap().to_owned(), crate::color_picker_ui::hex(f.color("color").unwrap()), f.number("solidity").unwrap());
    let ctx = app.ctx().clone();
    app.framework.dialogs.cancel_by_id(&ctx, id);
    shown
}

fn confirm_new_spot(app: &mut PhotocraftApp, name: Option<&str>, color: [f32; 3], solidity: f64) {
    let ctx = app.ctx().clone();
    let id = open_new_spot(app).unwrap();
    crate::dialogs::testing::show(app);
    if let Some(name) = name {
        set(app, id, "name", json!(name));
    }
    set(app, id, "color", json!(color));
    set(app, id, "solidity", json!(solidity));
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

#[test]
fn a_custom_name_is_remembered_with_the_ink_also_in_another_document() {
    let mut app = app();
    assert_eq!(opens_with(&mut app), ("Spot Color 1".into(), "#ff0000".into(), 0.0));
    confirm_new_spot(&mut app, Some("Mine"), [0.0, 128.0 / 255.0, 0.0], 100.0);
    assert_eq!(opens_with(&mut app), ("Mine".into(), "#008000".into(), 100.0));
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    assert_eq!(opens_with(&mut app), ("Mine".into(), "#008000".into(), 100.0), "also in another document, with no channel of that name");
}

#[test]
fn an_automatic_name_gives_the_next_automatic_name_with_the_same_ink() {
    let mut app = app();
    confirm_new_spot(&mut app, None, [0.0, 0.0, 1.0], 40.0);
    assert_eq!(opens_with(&mut app), ("Spot Color 2".into(), "#0000ff".into(), 40.0));
    // A custom name followed by an automatic one: the custom name is gone again, and the number goes on after the
    // highest one made.
    confirm_new_spot(&mut app, Some("Mine"), [0.0, 0.0, 1.0], 40.0);
    confirm_new_spot(&mut app, Some("Spot Color 7"), [0.0, 0.0, 1.0], 40.0);
    assert_eq!(opens_with(&mut app).0, "Spot Color 8");
}

#[test]
fn a_spot_channels_options_are_what_new_spot_channel_opens_with() {
    let mut app = app();
    let ctx = app.ctx().clone();
    app.run("channel.newSpot", json!({"name": "Ink", "color": "#ff0000", "solidity": 55})).unwrap();
    let id = open(&mut app, &json!(0)).unwrap();
    crate::dialogs::testing::show(&mut app);
    set(&mut app, id, "name", json!("Red"));
    set(&mut app, id, "color", json!([0.0, 1.0, 0.0]));
    set(&mut app, id, "opacity", json!(20.0));
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(opens_with(&mut app), ("Red".into(), "#00ff00".into(), 20.0));
}

#[test]
fn cancel_in_either_dialog_changes_nothing() {
    let mut app = app();
    let ctx = app.ctx().clone();
    confirm_new_spot(&mut app, Some("Mine"), [0.0, 0.0, 1.0], 40.0);
    let id = open_new_spot(&mut app).unwrap();
    crate::dialogs::testing::show(&mut app);
    set(&mut app, id, "name", json!("Other"));
    set(&mut app, id, "solidity", json!(5.0));
    app.framework.dialogs.cancel_by_id(&ctx, id);
    let id = open(&mut app, &json!(0)).unwrap();
    crate::dialogs::testing::show(&mut app);
    set(&mut app, id, "name", json!("Else"));
    set(&mut app, id, "opacity", json!(90.0));
    app.framework.dialogs.cancel_by_id(&ctx, id);
    assert_eq!(opens_with(&mut app), ("Mine".into(), "#0000ff".into(), 40.0));
}

/// Not measured, so as today: an OK in a spot channel's options without a change keeps nothing, and neither does a
/// command run without the dialog, and `channel.newSpot` without parameters keeps its defaults.
#[test]
fn cases_not_measured_keep_their_behaviour() {
    let mut app = app();
    let ctx = app.ctx().clone();
    app.run("channel.newSpot", json!({"name": "Ink", "color": "#00ff00", "solidity": 20})).unwrap();
    let id = open(&mut app, &json!(0)).unwrap();
    crate::dialogs::testing::show(&mut app);
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(opens_with(&mut app), ("Spot Color 1".into(), "#ff0000".into(), 0.0), "an OK without a change remembers nothing");
    app.run("channel.newSpot", json!({})).unwrap();
    let doc = &app.session.active().unwrap().doc;
    let (ink, solidity) = doc.channels.last().unwrap().spot.unwrap();
    assert_eq!((ink.to_rgba8()[..3].to_vec(), solidity), (vec![255, 0, 0], 0.0));
}

/// An OK with an empty Name made a "Spot Color N" channel: the empty name is not kept, so the next New Spot Channel
/// opens with the next automatic name.
#[test]
fn an_empty_name_is_not_kept() {
    let mut app = app();
    confirm_new_spot(&mut app, Some(""), [0.0, 0.0, 1.0], 40.0);
    assert_eq!(opens_with(&mut app), ("Spot Color 2".into(), "#0000ff".into(), 40.0));
}

/// A spot channel's options ignore a cleared Name, so the channel keeps its name: New Spot Channel opens with that name
/// and the changed ink, not with an automatic name.
#[test]
fn a_name_cleared_in_the_options_keeps_the_channels_name() {
    let mut app = app();
    let ctx = app.ctx().clone();
    app.run("channel.newSpot", json!({"name": "Ink", "color": "#ff0000", "solidity": 55})).unwrap();
    let ink = app.session.active().unwrap().doc.channels.len() - 1;
    let id = open(&mut app, &json!(ink)).unwrap();
    crate::dialogs::testing::show(&mut app);
    set(&mut app, id, "name", json!(""));
    set(&mut app, id, "color", json!([0.0, 1.0, 0.0]));
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(app.session.active().unwrap().doc.channels[ink].name, "Ink", "the command ignores the empty name");
    assert_eq!(opens_with(&mut app), ("Ink".into(), "#00ff00".into(), 55.0));
}

/// A name only padded with spaces is trimmed back to the channel's own name by the command, which changes nothing: the
/// ink New Spot Channel remembered before stays.
#[test]
fn a_name_only_padded_with_spaces_keeps_the_remembered_ink() {
    let mut app = app();
    let ctx = app.ctx().clone();
    confirm_new_spot(&mut app, Some("Mine"), [0.0, 0.0, 1.0], 40.0);
    app.run("channel.newSpot", json!({"name": "Ink", "color": "#ff0000", "solidity": 55})).unwrap();
    let ink = app.session.active().unwrap().doc.channels.len() - 1;
    let id = open(&mut app, &json!(ink)).unwrap();
    crate::dialogs::testing::show(&mut app);
    set(&mut app, id, "name", json!(" Ink "));
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(app.session.active().unwrap().doc.channels[ink].name, "Ink");
    assert_eq!(opens_with(&mut app), ("Mine".into(), "#0000ff".into(), 40.0));
}

/// A spot channel's options trim the name the channel gets; New Spot Channel keeps that trimmed name, and none when it
/// is an automatic one.
#[test]
fn the_options_keep_the_trimmed_name() {
    let mut app = app();
    let ctx = app.ctx().clone();
    app.run("channel.newSpot", json!({"name": "Ink", "color": "#ff0000", "solidity": 55})).unwrap();
    let rename = |app: &mut PhotocraftApp, name: &str| {
        let id = open(app, &json!(0)).unwrap();
        crate::dialogs::testing::show(app);
        set(app, id, "name", json!(name));
        crate::dialogs::confirm(app, &ctx, id).unwrap();
    };
    rename(&mut app, " Mine ");
    assert_eq!(opens_with(&mut app).0, "Mine");
    rename(&mut app, " Spot Color 7 ");
    assert_eq!(opens_with(&mut app).0, "Spot Color 8", "an automatic name is not kept");
}

/// The engine never numbers a spot channel with a leading zero, so "Spot Color 07" is a custom name and is kept.
#[test]
fn a_name_with_a_leading_zero_is_kept() {
    let mut app = app();
    confirm_new_spot(&mut app, Some("Spot Color 07"), [0.0, 0.0, 1.0], 40.0);
    assert_eq!(opens_with(&mut app), ("Spot Color 07".into(), "#0000ff".into(), 40.0));
}

/// The engine numbers spot channels as a `u128` and never past it, so a longer "Spot Color N" is a custom name and is
/// kept.
#[test]
fn a_number_past_u128_is_a_custom_name() {
    let mut app = app();
    let name = format!("Spot Color {}", "9".repeat(40));
    confirm_new_spot(&mut app, Some(&name), [0.0, 0.0, 1.0], 40.0);
    assert_eq!(app.session.active().unwrap().doc.channels.last().unwrap().name, name);
    assert_eq!(opens_with(&mut app), (name, "#0000ff".into(), 40.0));
}

/// New Spot Channel keeps the spaces around a name, so " Spot Color 7 " is the channel's custom name and is kept.
#[test]
fn new_spot_keeps_a_name_with_spaces_around_it() {
    let mut app = app();
    confirm_new_spot(&mut app, Some(" Spot Color 7 "), [0.0, 0.0, 1.0], 40.0);
    assert_eq!(app.session.active().unwrap().doc.channels.last().unwrap().name, " Spot Color 7 ");
    assert_eq!(opens_with(&mut app).0, " Spot Color 7 ");
}

/// Only the colour of the spot channel " Ink " changes: the channel keeps its name as it is, and so does the memory.
#[test]
fn a_colour_change_keeps_the_channels_own_name() {
    let mut app = app();
    let ctx = app.ctx().clone();
    app.run("channel.newSpot", json!({"name": " Ink ", "color": "#ff0000", "solidity": 55})).unwrap();
    let id = open(&mut app, &json!(0)).unwrap();
    crate::dialogs::testing::show(&mut app);
    set(&mut app, id, "color", json!([0.0, 1.0, 0.0]));
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(app.session.active().unwrap().doc.channels[0].name, " Ink ");
    assert_eq!(opens_with(&mut app), (" Ink ".into(), "#00ff00".into(), 55.0));
}
