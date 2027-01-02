//! #27642: with a Grayscale document active the Color panel shows Grayscale Slider in place of its slider views and
//! draws its wells in grey; the stored colours, the ramp and the stored view stay, the panel menu greys the other
//! slider views, and an RGB document brings the stored view back.

use craft::color_ui::ui::{ColorPanelCommand, ColorPanelMode, ColorPanelRamp};
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use craft::ui::runtime::commands::CommandSet as _;

use crate::PhotocraftApp;

/// An app with foreground 255,0,0 and background white, the panel on RGB Sliders with the CMYK Spectrum ramp, and one
/// document per `(mode, depth)`, the last one active.
fn app(docs: &[(&str, u32)]) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for (mode, depth) in docs {
        app.run("file.new", json!({"width": 40, "height": 30, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    }
    app.run("tools.setColors", json!({"foreground": "#ff0000", "background": "#ffffff"})).unwrap();
    app.ui.color_panel.panel.mode = ColorPanelMode::RgbSliders;
    app.ui.color_panel.panel.ramp = ColorPanelRamp::CmykSpectrum;
    app
}

/// The Color tab for `app` in a 300 x 200 pt group.
fn color_tab(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(300.0, 200.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                crate::panels::color::panel(app, ui);
            }
        },
        app,
    );
    crate::PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::studio());
    h.run_steps(3);
    h
}

/// The channels of the panel's slider rows, by their accessible names (the K row is named "Gray").
fn letters(h: &Harness<'_, Box<PhotocraftApp>>) -> Vec<String> {
    ["Red", "Green", "Blue", "Gray", "Cyan", "Magenta", "Yellow", "Black"]
        .into_iter()
        .filter(|l| h.query_all_by_role(Role::Slider).any(|n| n.accesskit_node().label().is_some_and(|label| label == *l)))
        .map(str::to_owned)
        .collect()
}

/// The colour the foreground well draws, from its accessible value (its hex).
fn foreground_well(h: &Harness<'_, Box<PhotocraftApp>>) -> [u8; 3] {
    let node =
        h.query_all_by_role(Role::RadioButton).find(|n| n.accesskit_node().label().is_some_and(|l| l == "Foreground color")).expect("the foreground well");
    let hex = node.accesskit_node().value().expect("the well's hex").trim_start_matches('#').to_owned();
    let byte = |i: usize| hex.get(i..i + 2).and_then(|b| u8::from_str_radix(b, 16).ok()).expect("a hex byte");
    [byte(0), byte(2), byte(4)]
}

fn assert_grey(rgb: [u8; 3], what: &str) {
    let [r, g, b] = rgb;
    assert!(r == g && g == b, "{what}: a grey well, got {rgb:?}");
    assert!((120..=140).contains(&r), "{what}: red as about 130,130,130, got {rgb:?}");
}

/// The Color panel menu's states: (enabled, checked) of `command`.
fn menu_state(app: &PhotocraftApp, command: ColorPanelCommand) -> (bool, Option<bool>) {
    let states = crate::panels::registry::color_source_states(app, "color");
    let state = states.iter().find(|(c, _)| ColorPanelCommand::from_ref(c) == Some(command)).map(|(_, s)| s.clone()).expect("the command's state");
    (state.is_enabled(), state.is_checked())
}

#[test]
fn a_grayscale_document_shows_one_k_slider_and_grey_swatches() {
    for depth in [8, 16, 32] {
        let h = color_tab(app(&[("grayscale", depth)]));
        assert_eq!(letters(&h), ["Gray"], "{depth}-bit: Grayscale Slider");
        assert_grey(foreground_well(&h), &format!("{depth}-bit"));
        let app = h.state();
        assert_eq!(app.session.tools.foreground, [1.0, 0.0, 0.0, 1.0], "{depth}-bit: the foreground stays 255,0,0");
        assert_eq!(app.ui.color_panel.panel.mode, ColorPanelMode::RgbSliders, "{depth}-bit: the stored view stays");
        assert_eq!(app.ui.color_panel.panel.ramp, ColorPanelRamp::CmykSpectrum, "{depth}-bit: the ramp is not changed");
    }
}

#[test]
fn the_slider_views_are_greyed_in_a_grayscale_document() {
    let h = color_tab(app(&[("grayscale", 8)]));
    let app = h.state();
    for command in [
        ColorPanelCommand::RgbSliders,
        ColorPanelCommand::HsbSliders,
        ColorPanelCommand::CmykSliders,
        ColorPanelCommand::LabSliders,
        ColorPanelCommand::WebColorSliders,
    ] {
        assert!(!menu_state(app, command).0, "{command:?} is greyed");
    }
    for command in [
        ColorPanelCommand::HueCube,
        ColorPanelCommand::BrightnessCube,
        ColorPanelCommand::ColorWheel,
        ColorPanelCommand::GrayscaleSlider,
        ColorPanelCommand::CopyHtml,
        ColorPanelCommand::CopyHex,
        ColorPanelCommand::RgbSpectrum,
        ColorPanelCommand::CmykSpectrum,
        ColorPanelCommand::GrayscaleRamp,
        ColorPanelCommand::CurrentColors,
        ColorPanelCommand::WebSafeRamp,
    ] {
        assert!(menu_state(app, command).0, "{command:?} is enabled");
    }
    assert_eq!(menu_state(app, ColorPanelCommand::GrayscaleSlider).1, Some(true), "Grayscale Slider is the checked view");
    assert_ne!(menu_state(app, ColorPanelCommand::RgbSliders).1, Some(true), "the stored RGB Sliders is not checked");
}

#[test]
fn a_cube_picked_in_a_grayscale_document_shows_with_grey_swatches() {
    for (command, mode) in [
        (ColorPanelCommand::HueCube, ColorPanelMode::HueCube),
        (ColorPanelCommand::BrightnessCube, ColorPanelMode::BrightnessCube),
        (ColorPanelCommand::ColorWheel, ColorPanelMode::ColorWheel),
    ] {
        let mut h = color_tab(app(&[("grayscale", 8)]));
        assert!(menu_state(h.state(), command).0, "{command:?} can be picked");
        let _ = crate::panels::color::run_menu_command(h.state_mut(), command);
        h.run_steps(3);
        assert_eq!(h.state().ui.color_panel.panel.mode, mode, "{command:?} is stored");
        assert!(letters(&h).is_empty(), "{command:?} is shown, not a slider view");
        assert_eq!(menu_state(h.state(), command).1, Some(true), "{command:?} is checked");
        assert_grey(foreground_well(&h), &format!("{command:?}"));
    }
}

#[test]
fn an_rgb_document_brings_the_earlier_view_back() {
    let mut h = color_tab(app(&[("rgb", 8), ("grayscale", 8)]));
    assert_eq!(letters(&h), ["Gray"], "the Grayscale document");
    h.state_mut().session.set_active(0);
    h.run_steps(3);
    assert_eq!(letters(&h), ["Red", "Green", "Blue"], "the RGB document: RGB Sliders again");
    assert_eq!(foreground_well(&h), [255, 0, 0], "the RGB document: the coloured well");
    assert!(menu_state(h.state(), ColorPanelCommand::RgbSliders).0, "RGB Sliders is enabled again");
    h.state_mut().session.set_active(1);
    h.run_steps(3);
    assert_eq!(letters(&h), ["Gray"], "back to the Grayscale document");
}

#[test]
fn a_grayscale_slider_picked_by_hand_stays_for_rgb_documents() {
    let mut h = color_tab(app(&[("rgb", 8), ("grayscale", 8)]));
    let _ = crate::panels::color::run_menu_command(h.state_mut(), ColorPanelCommand::GrayscaleSlider);
    h.run_steps(3);
    h.state_mut().session.set_active(0);
    h.run_steps(3);
    assert_eq!(h.state().ui.color_panel.panel.mode, ColorPanelMode::GrayscaleSlider);
    assert_eq!(letters(&h), ["Gray"], "the RGB document keeps the picked Grayscale Slider");
    assert_eq!(foreground_well(&h), [255, 0, 0], "with the coloured well");
}

/// Pins behaviour the change must keep: the forced view is never stored nor written to the preferences.
#[test]
fn the_switched_view_is_not_stored() {
    let mut h = color_tab(app(&[("grayscale", 8)]));
    h.run_steps(5);
    crate::color_panel_ui::persist(h.state_mut());
    let app = h.state();
    assert_eq!(app.ui.color_panel.panel.mode, ColorPanelMode::RgbSliders);
    let stored: crate::state::ColorPanelState = serde_json::from_value(app.session.prefs().color_panel.clone()).unwrap();
    assert_eq!(stored.panel.mode, ColorPanelMode::RgbSliders, "the preferences keep RGB Sliders");
    assert_eq!(stored.panel.ramp, ColorPanelRamp::CmykSpectrum);
}

/// Pins behaviour the change must keep: the copy entries copy the stored RGB colour, not its grey.
#[test]
fn copy_hex_copies_the_stored_colour_in_a_grayscale_document() {
    let mut h = color_tab(app(&[("grayscale", 8)]));
    let app = h.state_mut();
    assert_eq!(crate::panels::color::run_menu_command(app, ColorPanelCommand::CopyHex).as_deref(), Some("ff0000"));
    assert_eq!(crate::panels::color::run_menu_command(app, ColorPanelCommand::CopyHtml).as_deref(), Some("color=\"#ff0000\""));
}

/// Pins behaviour the change must keep: CMYK, Lab, no document and a targeted alpha channel keep today's panel.
#[test]
fn other_modes_no_document_and_an_alpha_target_keep_todays_panel() {
    /// The documents of each case, by name.
    type Docs = &'static [(&'static str, u32)];
    let cases: [(&str, Docs); 4] = [("RGB", &[("rgb", 8)]), ("CMYK", &[("cmyk", 8)]), ("Lab", &[("lab", 8)]), ("no document", &[])];
    for (name, docs) in cases {
        let h = color_tab(app(docs));
        assert_eq!(letters(&h), ["Red", "Green", "Blue"], "{name}: the stored view");
        assert_eq!(foreground_well(&h), [255, 0, 0], "{name}: the coloured well");
        assert!(menu_state(h.state(), ColorPanelCommand::RgbSliders).0, "{name}: RGB Sliders enabled");
    }
    // An alpha channel of a Grayscale document: one K slider over the Grayscale Ramp, as today (#17645).
    let mut app = app(&[("grayscale", 8)]);
    app.run("channel.new", json!({"name": "Alpha 1"})).unwrap();
    app.run("channel.target", json!({"channel": {"alpha": 0}})).unwrap();
    let h = color_tab(app);
    assert_eq!(letters(&h), ["Gray"]);
    assert_eq!(h.state().ui.color_panel.shown(true).ramp, ColorPanelRamp::GrayscaleRamp);
    assert!(menu_state(h.state(), ColorPanelCommand::RgbSliders).0, "the alpha target's menu stays as today");
    assert_eq!(h.state().ui.color_panel.panel.mode, ColorPanelMode::RgbSliders);
}

/// The foreground well for red in a Grayscale document tagged `profile`, under the default working gray.
fn red_well_in(profile: &str) -> [u8; 3] {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30, "mode": "grayscale", "profile": profile, "background": "white"})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#ff0000", "background": "#ffffff"})).unwrap();
    foreground_well(&color_tab(app))
}

/// A Grayscale document tagged with its own copy of Dot Gain 20 % draws red as the reference does, 129,129,129: the copy
/// counts as Dot Gain 20 % (the profile's own fitted curve draws 130). A document tagged Gray Gamma 2.2 draws its own
/// grey, not the working gray's.
#[test]
fn the_wells_follow_the_documents_own_profile() {
    let dot_gain = red_well_in("dot-gain-20-compat");
    assert_eq!(dot_gain, [129; 3], "Dot Gain 20 %");
    assert_ne!(red_well_in("gray-gamma-2.2"), dot_gain, "Gray Gamma 2.2 under working Dot Gain 20 %");
}

/// What the live region said since the last call.
fn heard(h: &Harness<'_, Box<PhotocraftApp>>) -> Vec<String> {
    craft::ui::runtime::frame::take_output(&h.ctx).announcements.iter().map(ToString::to_string).collect()
}

/// The view follows the active document away from the panel's focus, so a change is said once through the live region;
/// an RGB to RGB switch and a pick in the panel's own menu say nothing, and neither does an alpha channel taking over.
#[test]
fn a_view_drawn_in_grey_or_given_back_by_the_active_document_is_announced_once() {
    let mut h = color_tab(app(&[("rgb", 8), ("rgb", 8), ("grayscale", 8)]));
    let first = heard(&h);
    assert_eq!(first.iter().filter(|m| m.contains("Grayscale document")).count(), 1, "the Grayscale document is active at the start: {first:?}");
    h.run_steps(3);
    assert!(heard(&h).is_empty(), "nothing more while it stays");
    let _ = crate::panels::color::run_menu_command(h.state_mut(), ColorPanelCommand::HueCube);
    h.run_steps(3);
    assert!(heard(&h).is_empty(), "a pick in the panel menu says nothing");
    h.state_mut().session.set_active(0);
    h.run_steps(3);
    let back = heard(&h);
    assert_eq!(back.len(), 1, "the RGB document gives the colours back: {back:?}");
    h.state_mut().session.set_active(1);
    h.run_steps(3);
    assert!(heard(&h).is_empty(), "RGB to RGB changes nothing");
}

/// A mask target was not measured: the panel keeps today's view, menu and wells, and the greyed views stay runnable.
#[test]
fn a_mask_target_in_a_grayscale_document_keeps_todays_panel() {
    let mut app = app(&[("grayscale", 16)]);
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.ui.mask_target = true;
    assert!(app.layer_mask_targeted());
    app.run("tools.setColors", json!({"foreground": "#ff0000"})).unwrap();
    let mut h = color_tab(app);
    assert_eq!(letters(&h), ["Red", "Green", "Blue"], "the stored RGB Sliders");
    assert_eq!(foreground_well(&h), [255, 0, 0], "the coloured well");
    assert!(menu_state(h.state(), ColorPanelCommand::HsbSliders).0, "HSB Sliders is not greyed");
    assert!(heard(&h).is_empty(), "no grey view to announce");
    let hsb = craft::keymap::CommandRef::from(ColorPanelCommand::HsbSliders).id;
    let ctx = h.ctx.clone();
    assert!(crate::menus::invoke::invoke_typed(h.state_mut(), &ctx, &hsb, json!({})).is_ok(), "HSB Sliders runs");
    assert_eq!(h.state().ui.color_panel.panel.mode, ColorPanelMode::HsbSliders, "and is stored");
}

/// A greyed slider view run by its id is refused with an error to a control-channel client, and the stored view stays.
#[test]
fn a_greyed_view_run_by_its_id_is_an_error_not_a_stored_view() {
    let mut app = app(&[("grayscale", 8)]);
    let id = craft::keymap::CommandRef::from(ColorPanelCommand::HsbSliders).id;
    let ctx = app.ctx().clone();
    let result = crate::menus::invoke::invoke_typed(&mut app, &ctx, &id, json!({}));
    assert!(
        matches!(&result, Err(photocraft_engine::EngineError::Automation { code: photocraft_engine::error::AutomationErrorCode::CommandDisabled, .. })),
        "refused as disabled: {result:?}"
    );
    assert!(app.ui.status_error, "and the status line says so");
    assert_eq!(app.ui.color_panel.panel.mode, ColorPanelMode::RgbSliders, "the stored view is unchanged");
    let ok = crate::menus::invoke::invoke_typed(&mut app, &ctx, &craft::keymap::CommandRef::from(ColorPanelCommand::HueCube).id, json!({}));
    assert!(ok.is_ok(), "an enabled view still runs: {ok:?}");
}

/// A Grayscale document widened to 32 bits keeps the gray its colours are in: the wells draw in that gray, not in the
/// linear tag widening wrote.
#[test]
fn a_widened_document_draws_its_wells_in_the_gray_it_had() {
    let well = |profile: &str, widen: bool| {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 40, "height": 30, "mode": "grayscale", "profile": profile, "background": "white"})).unwrap();
        if widen {
            app.run("image.mode.bits32", json!({})).unwrap();
        }
        app.run("tools.setColors", json!({"foreground": "#ff0000", "background": "#ffffff"})).unwrap();
        foreground_well(&color_tab(app))
    };
    for profile in ["gray-gamma-2.2", "dot-gain-20-compat"] {
        assert_eq!(well(profile, true), well(profile, false), "the same grey as the 8-bit document tagged {profile}");
    }
}

/// A Dot Gain 20 % profile with other bytes (another application's copy: here the creator signature differs) draws the
/// same grey as the built-in one, and a different gray still draws its own.
#[test]
fn a_dot_gain_20_copy_with_other_bytes_counts_as_dot_gain_20() {
    let mut bytes = (*craft::cms::Builtin::DotGain20Compat.profile().to_bytes()).clone();
    bytes[80..84].copy_from_slice(b"TEST");
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30, "mode": "grayscale", "profile": "dot-gain-20-compat", "background": "white"})).unwrap();
    std::sync::Arc::make_mut(app.session.active_mut().unwrap().doc_mut()).icc_profile = Some(std::sync::Arc::new(bytes));
    app.run("tools.setColors", json!({"foreground": "#ff0000", "background": "#ffffff"})).unwrap();
    assert_eq!(foreground_well(&color_tab(app)), red_well_in("dot-gain-20-compat"));
}

/// Only the Dot Gain 20 % colours count as Dot Gain 20 %: the neighbouring dot gains and Gray Gamma 2.2 do not.
#[test]
fn only_dot_gain_20_counts_as_dot_gain_20() {
    use craft::cms::Builtin;
    assert!(crate::panels::toolbar::is_dot_gain_20(Builtin::DotGain20Compat.profile()));
    for other in [Builtin::DotGain15Approx, Builtin::DotGain25Approx, Builtin::GrayGamma22] {
        assert!(!crate::panels::toolbar::is_dot_gain_20(other.profile()), "{other:?}");
    }
}
