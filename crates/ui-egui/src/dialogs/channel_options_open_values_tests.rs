//! #27469: the channel dialogs show the channel's own values, or for a new channel the next free name, and OK without a
//! change changes nothing. These tests read the drawn widgets and press Enter or OK; the dialog's fields were right all
//! along.

use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{AlphaChannel, Color};
use photocraft_engine::channel_cmds::QuickMaskOptions;
use photocraft_engine::jobs::JobCtx;
use serde_json::{Value, json};

use super::{ColorIndicates, open, open_new_channel, open_new_spot};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The dialog host over a document that `commands` prepared.
fn harness(commands: &[(&str, Value)]) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    for (command, params) in commands {
        app.run(command, params.clone()).unwrap();
    }
    let harness = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(900.0, 750.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if ui.ctx().fonts(|fonts| fonts.families().contains(&egui::FontFamily::Name("medium".into()))) {
                crate::dialogs::run(app, ui);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&harness.ctx, Default::default());
    harness
}

/// "Mine" with Selected Areas, blue, 80 %, and the spot channel "Ink", green at 40 %.
fn mine_and_ink() -> H {
    harness(&[
        ("channel.new", json!({"name": "Mine", "indicates": "selected", "color": "#0000ff", "opacity": 80})),
        ("channel.newSpot", json!({"name": "Ink", "color": "#00ff00", "solidity": 40})),
    ])
}

fn channels(h: &H) -> Vec<AlphaChannel> {
    h.state().session.active().unwrap().doc.channels.clone()
}

/// The channel called `name`: its reference for the dialog and its values.
fn channel(h: &H, name: &str) -> (Value, AlphaChannel) {
    let at = channels(h).iter().position(|c| c.name == name).unwrap();
    (json!(at), channels(h).swap_remove(at))
}

fn open_options(h: &mut H, channel: &Value) {
    open(h.state_mut(), channel).unwrap();
    h.run_steps(4);
}

/// What the dialog draws: its name, the chosen Color Indicates, the caption and value of the percent field.
fn drawn(h: &H) -> (Option<String>, Option<String>, String, f64) {
    let name = h.query_all_by_role(Role::TextInput).find(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with("Name")));
    let chosen = h.query_all_by_role(Role::RadioButton).find(|n| n.accesskit_node().toggled() == Some(Toggled::True));
    let percent = h.get_by_role(Role::SpinButton);
    let percent = percent.accesskit_node();
    (
        name.map(|n| n.accesskit_node().value().unwrap_or_default()),
        chosen.and_then(|n| n.accesskit_node().label()),
        percent.label().unwrap_or_default().trim_end_matches(':').to_owned(),
        percent.numeric_value().unwrap(),
    )
}

/// The colour of the drawn swatch, read from the picker it opens.
fn swatch(h: &mut H) -> [f32; 3] {
    h.get_by_role(Role::ColorWell).click();
    h.run_steps(4);
    let picker = crate::color_picker_ui::top(h.state()).expect("the swatch opens a picker");
    let color = crate::color_picker_ui::testing::current(h.state(), picker).expect("the picker has a starting color");
    crate::dialogs::testing::cancel(h.state_mut(), picker).unwrap();
    h.run_steps(4);
    color.color.to_rgb_array()
}

fn shows(name: Option<&str>, indicates: Option<&str>, caption: &str, percent: f64) -> (Option<String>, Option<String>, String, f64) {
    (name.map(Into::into), indicates.map(Into::into), caption.into(), percent)
}

fn press_ok(h: &mut H) {
    h.get_by_label("OK").click();
    h.run_steps(4);
    assert!(h.state().framework.dialogs.is_empty());
}

fn press_enter(h: &mut H) {
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(h.state().framework.dialogs.is_empty());
}

fn cancel(h: &mut H) {
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(h.state().framework.dialogs.is_empty());
}

#[test]
fn an_alpha_channels_options_show_its_own_values() {
    let mut h = mine_and_ink();
    let (at, _) = channel(&h, "Mine");
    open_options(&mut h, &at);
    assert_eq!(drawn(&h), shows(Some("Mine"), Some("Selected Areas"), "Opacity", 80.0));
    assert_eq!(swatch(&mut h), [0.0, 0.0, 1.0]);
}

#[test]
fn a_spot_channels_options_show_its_ink_and_solidity() {
    let mut h = mine_and_ink();
    let (at, _) = channel(&h, "Ink");
    open_options(&mut h, &at);
    assert_eq!(drawn(&h), shows(Some("Ink"), None, "Solidity", 40.0));
    assert_eq!(swatch(&mut h), [0.0, 1.0, 0.0]);
}

/// Also where the dialog shows a rounded value: an opacity of 33.3 % and colours between two 8-bit steps.
#[test]
fn ok_without_a_change_keeps_every_value_and_pixel() {
    let mut h = mine_and_ink();
    h.state_mut()
        .session
        .edit("Uneven values", |doc, _| {
            for c in &mut doc.channels {
                (c.color, c.opacity) = (Color::rgb(0.1234, 0.5, 0.777), 0.333);
                c.spot = c.spot.map(|_| (Color::rgb(0.1234, 0.5, 0.777), 0.333));
            }
            Ok(())
        })
        .unwrap();
    let before = channels(&h);
    for name in ["Mine", "Ink"] {
        for press in [press_ok, press_enter] {
            let (at, _) = channel(&h, name);
            open_options(&mut h, &at);
            press(&mut h);
            assert!(channels(&h) == before, "{name}");
        }
    }
}

#[test]
fn only_the_edited_value_changes() {
    let mut h = mine_and_ink();
    for (name, renamed) in [("Mine", "Yours"), ("Ink", "Varnish")] {
        let (at, before) = channel(&h, name);
        open_options(&mut h, &at);
        h.event(egui::Event::Text(renamed.into()));
        h.run_steps(2);
        press_enter(&mut h);
        assert!(channel(&h, renamed).1 == AlphaChannel { name: renamed.into(), ..before }, "{name}");
    }
}

/// The two kinds keep their colours apart, so the colour the spot channel shows has to go along. A spot channel's
/// options no longer offer Color Indicates (#32122), so this is the automation path: `channel.options` with `indicates`
/// and the values the dialog used to send.
#[test]
fn a_spot_channel_turned_into_an_alpha_channel_takes_the_color_shown() {
    let mut h = mine_and_ink();
    h.state_mut().run("channel.options", json!({"channel": 1, "indicates": "masked", "color": "#00ff00", "opacity": 40})).unwrap();
    let (_, ink) = channel(&h, "Ink");
    assert_eq!((ink.spot, ink.indicates, ink.color.to_rgb()), (None, ColorIndicates::MaskedAreas, [0.0, 1.0, 0.0]));
    assert!((ink.opacity - 0.4).abs() < 1e-6);
}

#[test]
fn new_channel_opens_with_the_next_free_name_and_enter_uses_it() {
    let mut h = harness(&[("channel.new", json!({})), ("channel.new", json!({}))]);
    open_new_channel(h.state_mut()).unwrap();
    h.run_steps(4);
    assert_eq!(drawn(&h), shows(Some("Alpha 3"), Some("Masked Areas"), "Opacity", 50.0));
    press_enter(&mut h);
    assert_eq!(channels(&h).last().unwrap().name, "Alpha 3");
}

#[test]
fn new_spot_channel_opens_with_the_next_free_name_and_enter_uses_it() {
    let mut h = harness(&[]);
    open_new_spot(h.state_mut()).unwrap();
    h.run_steps(4);
    assert_eq!(drawn(&h), shows(Some("Spot Color 1"), None, "Solidity", 0.0));
    press_enter(&mut h);
    let made = channel(&h, "Spot Color 1").1;
    assert_eq!(made.spot.map(|(ink, solidity)| (ink.to_rgb(), solidity)), Some(([1.0, 0.0, 0.0], 0.0)));
}

#[test]
fn the_opening_name_is_selected_so_typing_replaces_it() {
    let mut h = mine_and_ink();
    let (mine, _) = channel(&h, "Mine");
    for dialog in ["Channel Options", "New Channel", "New Spot Channel"] {
        let app = h.state_mut();
        match dialog {
            "Channel Options" => open(app, &mine).unwrap(),
            "New Channel" => open_new_channel(app).unwrap(),
            _ => open_new_spot(app).unwrap(),
        };
        h.run_steps(4);
        h.event(egui::Event::Text("Sky".into()));
        h.run_steps(2);
        assert_eq!(drawn(&h).0.as_deref(), Some("Sky"), "{dialog}");
        cancel(&mut h);
    }
}

#[test]
fn new_spot_channel_keeps_the_last_ink_and_a_custom_name() {
    let mut h = harness(&[]);
    let id = open_new_spot(h.state_mut()).unwrap();
    h.run_steps(4);
    let ctx = h.ctx.clone();
    for (field, value) in [("name", json!("PMS 300")), ("color", json!([0.0, 0.0, 1.0])), ("solidity", json!(60.0))] {
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, field, value).unwrap();
    }
    h.run_steps(2);
    press_ok(&mut h);
    open_new_spot(h.state_mut()).unwrap();
    h.run_steps(4);
    // #32126: a custom name is kept with the ink (an automatic one is not: see spot_channel_memory_tests).
    assert_eq!(drawn(&h), shows(Some("PMS 300"), None, "Solidity", 60.0));
    assert_eq!(swatch(&mut h), [0.0, 0.0, 1.0]);
}

#[test]
fn a_second_channel_and_a_second_document_show_their_own_values() {
    let mut h = mine_and_ink();
    for name in ["Mine", "Ink"] {
        let (at, _) = channel(&h, name);
        open_options(&mut h, &at);
        assert_eq!(drawn(&h).0.as_deref(), Some(name));
        press_ok(&mut h);
    }
    h.state_mut().run("file.new", json!({"width": 8, "height": 8})).unwrap();
    h.state_mut().run("channel.new", json!({"name": "Other", "opacity": 25})).unwrap();
    open_options(&mut h, &json!(0));
    assert_eq!(drawn(&h), shows(Some("Other"), Some("Masked Areas"), "Opacity", 25.0));
}

#[test]
fn quick_mask_options_show_and_keep_the_current_settings() {
    let settings = json!({"channel": "quickMask", "indicates": "selected", "color": "#0000ff", "opacity": 30});
    let mut h = harness(&[("channel.options", settings)]);
    let before = h.state().session.quick_mask_options;
    open_options(&mut h, &json!("quickMask"));
    assert_eq!(drawn(&h), shows(None, Some("Selected Areas"), "Opacity", 30.0));
    assert_eq!(swatch(&mut h), [0.0, 0.0, 1.0]);
    press_ok(&mut h);
    let after = h.state().session.quick_mask_options;
    assert_eq!((after.indicates, after.color, after.opacity), (before.indicates, before.color, before.opacity));
}

/// An undo takes the mask's options back but not the session's, and a mask in another document has its own. OK leaves
/// what was not edited as each of the two has it.
#[test]
fn quick_mask_options_are_those_of_the_mask_that_is_on() {
    let enter = ("select.editInQuickMaskMode", json!({"on": true}));
    let blue = ("channel.options", json!({"channel": "quickMask", "indicates": "selected", "color": "#0000ff", "opacity": 30}));
    let undone = [enter.clone(), blue.clone(), ("edit.undo", json!({}))];
    let elsewhere = [enter.clone(), ("file.new", json!({"width": 8, "height": 8})), enter, blue];
    let mask = |h: &H| {
        let mask = h.state().session.active().unwrap().doc.quick_mask.clone().unwrap();
        (mask.indicates, mask.color.to_rgb(), mask.opacity)
    };
    for (case, commands) in [("after an undo", &undone[..]), ("in the first of two documents", &elsewhere[..])] {
        for edited in [None, Some(40.0)] {
            let mut h = harness(commands);
            assert!(h.state_mut().session.set_active(0));
            assert_eq!(mask(&h), (ColorIndicates::MaskedAreas, [1.0, 0.0, 0.0], 0.5), "{case}");
            let session = h.state().session.quick_mask_options;
            let id = open(h.state_mut(), &json!("quickMask")).unwrap();
            h.run_steps(4);
            assert_eq!(drawn(&h), shows(None, Some("Masked Areas"), "Opacity", 50.0), "{case}");
            assert_eq!(swatch(&mut h), [1.0, 0.0, 0.0], "{case}");
            if let Some(percent) = edited {
                let ctx = h.ctx.clone();
                h.state_mut().framework.dialogs.set_json_field(&ctx, id, "opacity", json!(percent)).unwrap();
                h.run_steps(2);
            }
            press_ok(&mut h);
            let opacity = if edited.is_some() { 0.4 } else { 0.5 };
            assert_eq!(mask(&h), (ColorIndicates::MaskedAreas, [1.0, 0.0, 0.0], opacity), "{case}, opacity edited to {edited:?}");
            let kept = QuickMaskOptions { opacity: if edited.is_some() { opacity } else { session.opacity }, ..session };
            assert_eq!(h.state().session.quick_mask_options, kept, "{case}, opacity edited to {edited:?}");
        }
    }
}

#[test]
fn quick_mask_options_that_fail_change_nothing() {
    let mut h = harness(&[("select.editInQuickMaskMode", json!({"on": true}))]);
    let options = |h: &H| {
        let mask = h.state().session.active().unwrap().doc.quick_mask.clone().unwrap();
        (h.state().session.quick_mask_options, QuickMaskOptions { color: mask.color, opacity: mask.opacity, indicates: mask.indicates })
    };
    let before = options(&h);
    let cancelled = JobCtx::new();
    cancelled.cancel();
    let session = &mut h.state_mut().session;
    session.set_inline_job_ctx(Some(cancelled));
    let blue = json!({"channel": "quickMask", "indicates": "selected", "color": "#0000ff", "opacity": 30});
    session.execute("channel.options", blue).expect_err("the edit is cancelled");
    assert_eq!(options(&h), before);
}

/// OK sends a name only when it was edited: the command would trim this one. (A spot channel's options have no Color
/// Indicates since #32122, so the channel stays a spot channel here.)
#[test]
fn a_channel_ok_without_a_name_edit_keeps_its_name_as_it_is() {
    let mut h = mine_and_ink();
    let (at, _) = channel(&h, "Ink");
    h.state_mut()
        .session
        .edit("Spaces", |doc, _| {
            doc.channels[1].name = " Ink ".into();
            Ok(())
        })
        .unwrap();
    open_options(&mut h, &at);
    press_ok(&mut h);
    assert_eq!((channels(&h)[1].name.as_str(), channels(&h)[1].spot.is_some()), (" Ink ", true));
}
