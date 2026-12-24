//! A theme picked in Preferences shows in the whole app before it is saved, and Cancel takes it back (#25942).

use egui::{Color32, Key, Shape, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;

use super::*;
use crate::prefs_ui::tests::{app_with_store, prefs_harness};
use crate::theme::{AppTheme, Tokens};

type H = Harness<'static, Box<PhotocraftApp>>;

/// Preferences open on Interface over a dark app whose light theme is not the one the tests pick.
fn window() -> H {
    let (_, files) = app_with_store();
    let h = prefs_harness(&files, "interface", vec2(1400.0, 1000.0), |app| {
        let values = json!({"interface.language": "en", "interface.appearanceMode": "dark", "interface.lightTheme": "craft.classic"});
        app.run("prefs.set", json!({"values": values})).unwrap();
    });
    assert_shows(&h, &AppTheme::pro_medium());
    h
}

fn preferences() -> DialogId {
    dialog_id("photocraft.preferences")
}

fn assert_shows(h: &H, theme: &AppTheme) {
    assert_eq!(h.state().ui.theme, *theme);
    assert_eq!(Tokens::get(&h.ctx), theme.tokens());
}

/// The colours of the big opaque rectangles of the last frame: the app's areas and the dialog's own ground.
fn grounds(h: &H) -> Vec<Color32> {
    fn collect(shape: &Shape, out: &mut Vec<Color32>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, out)),
            Shape::PaintChunk(shapes) => shapes.iter().for_each(|shape| collect(&shape.shape, out)),
            Shape::Rect(rect) if rect.fill.is_opaque() && rect.rect.width() > 400.0 && rect.rect.height() > 20.0 => out.push(rect.fill),
            _ => {}
        }
    }
    let mut out = Vec::new();
    h.output().shapes.iter().for_each(|shape| collect(&shape.shape, &mut out));
    out
}

#[test]
fn a_clicked_theme_repaints_app_and_dialog_together_and_cancel_restores_it() {
    let mut h = window();
    let saved = h.state().session.prefs().interface.clone();
    let revision = h.state().session.prefs.rev();
    let dark = grounds(&h);
    assert!(dark.len() > 1, "the app and the dialog paint their grounds: {dark:?}");
    let [_, _, light_gray, _] = AppTheme::brightnesses();
    for escape in [false, true] {
        h.get_by_label("Pro Light Gray").click();
        let mut frames = Vec::new();
        for _ in 0..6 {
            h.step();
            frames.push(grounds(&h));
        }
        assert_shows(&h, &light_gray);
        // No frame mixes the two themes. A hovered row's own colour is in neither set.
        let light = grounds(&h);
        assert!(light.len() > 1 && light.iter().all(|color| !dark.contains(color)), "{light:?} against {dark:?}");
        for frame in frames {
            let has = |set: &[Color32]| frame.iter().any(|color| set.contains(color));
            assert!(!(has(&dark) && has(&light)), "a frame shows both themes: {frame:?}");
        }
        assert_eq!(h.state().session.prefs().interface, saved, "a preview saves nothing");
        if escape {
            h.key_press(Key::Escape);
        } else {
            crate::dialogs::testing::cancel(h.state_mut(), preferences()).unwrap();
        }
        h.run_steps(3);
        assert!(!window_open(h.state()));
        assert_shows(&h, &AppTheme::pro_medium());
        assert_eq!(h.state().session.prefs.rev(), revision, "Cancel writes nothing");
        open_preferences(h.state_mut(), "interface");
        h.run_steps(4);
    }
}

#[test]
fn the_mode_previews_and_apply_and_ok_keep_what_shows() {
    let mut h = window();
    assert!(set_draft(h.state_mut(), "interface.appearanceMode", PrefValue::Text("light".into())));
    h.run_steps(2);
    assert_shows(&h, &AppTheme::classic());
    apply_window(h.state_mut()).unwrap();
    h.run_steps(2);
    assert_shows(&h, &AppTheme::classic());
    assert_eq!(h.state().session.prefs().interface.appearance_mode, AppearanceMode::Light);

    // A name from before theme ids, as a control client may set it, previews the theme it saves as.
    assert!(set_draft(h.state_mut(), "interface.lightTheme", PrefValue::Text("studioLight".into())));
    h.run_steps(2);
    assert_shows(&h, &AppTheme::studio_light());

    assert!(set_draft(h.state_mut(), "interface.lightTheme", PrefValue::Text("craft.adwaita".into())));
    h.run_steps(2);
    assert_shows(&h, &AppTheme::adwaita());
    crate::dialogs::testing::confirm(h.state_mut(), preferences()).unwrap();
    assert_shows(&h, &AppTheme::adwaita());
    h.run_steps(3);
    assert_shows(&h, &AppTheme::adwaita());
    assert_eq!(h.state().session.prefs().interface.light_theme, "craft.adwaita");
}

/// #11120: the preview covers only what was picked in the window.
#[test]
fn a_theme_change_from_elsewhere_shows_at_once_and_survives_an_unrelated_apply() {
    let mut h = window();
    let ctx = h.ctx.clone();
    let studio = AppTheme::studio();
    assert_eq!(h.state_mut().pick_theme(&ctx, studio.id(), true), None);
    crate::prefs_ui::sync_appearance(h.state_mut(), &ctx);
    assert_shows(&h, &studio);
    h.run_steps(2);
    assert!(set_draft(h.state_mut(), "interface.showMenuColors", PrefValue::Bool(false)));
    apply_window(h.state_mut()).unwrap();
    h.run_steps(2);
    assert_shows(&h, &studio);
    assert_eq!(h.state().session.prefs().interface.dark_theme, studio.id().as_str());
    crate::dialogs::testing::cancel(h.state_mut(), preferences()).unwrap();
    h.run_steps(2);
    assert_shows(&h, &studio);
}

/// A choice made outside the window while it previews starts from the saved theme: the unsaved mode and theme must not
/// reach the settings through it, so Cancel still finds the saved mode.
fn assert_a_choice_starts_from_the_saved_theme(choose: impl FnOnce(&mut PhotocraftApp, &egui::Context), chosen: &AppTheme) {
    let mut h = window();
    let ctx = h.ctx.clone();
    let light = h.state().session.prefs().interface.light_theme.clone();
    assert!(set_draft(h.state_mut(), "interface.appearanceMode", PrefValue::Text("light".into())));
    h.run_steps(2);
    assert_shows(&h, &AppTheme::classic());
    choose(h.state_mut(), &ctx);
    h.run_steps(2);
    let saved = &h.state().session.prefs().interface;
    assert_eq!((saved.appearance_mode, saved.light_theme.as_str()), (AppearanceMode::Dark, light.as_str()));
    crate::dialogs::testing::cancel(h.state_mut(), preferences()).unwrap();
    h.run_steps(2);
    assert_shows(&h, chosen);
}

/// From the saved Medium Gray, Darken Interface goes to the darkest theme, and its reply names that one, not the pick on
/// screen.
#[test]
fn darken_interface_during_a_preview_steps_from_the_saved_theme() {
    let darken = |app: &mut PhotocraftApp, ctx: &egui::Context| {
        let reply = crate::menus::invoke(app, ctx, "view.darkenInterface", json!({})).unwrap();
        assert_eq!(reply["theme"], AppTheme::pro().id().as_str());
    };
    assert_a_choice_starts_from_the_saved_theme(darken, &AppTheme::pro());
}

#[test]
fn a_theme_id_set_during_a_preview_goes_to_the_saved_mode() {
    let set = |app: &mut PhotocraftApp, ctx: &egui::Context| {
        let (request, _rx) = crate::control::ControlRequest::new("ui.set", json!({"theme": "craft.studio"}));
        assert!(matches!(crate::control::handle(app, ctx, &request), crate::control::Reply::Done(reply) if reply["ok"] == true));
    };
    assert_a_choice_starts_from_the_saved_theme(set, &AppTheme::studio());
}

/// An installed theme no app uses yet is in the suite's library but not loaded.
#[test]
fn an_installed_theme_previews_before_the_suite_loads_it() {
    use craft::theme_store::Op;
    use craft::theme_store::testing::{SAMPLE_THEME_ID, SAMPLE_THEME_JSON};
    let mut h = window();
    h.state().framework.suite().watch().request(Op::Import { bytes: Arc::from(SAMPLE_THEME_JSON.as_bytes()), as_copy: false, show_in_apps: true });
    h.run_steps(3);
    assert!(set_draft(h.state_mut(), "interface.darkTheme", PrefValue::Text(SAMPLE_THEME_ID.into())));
    h.run_steps(2);
    assert_eq!(h.state().ui.theme.id().as_str(), SAMPLE_THEME_ID);
    crate::dialogs::testing::cancel(h.state_mut(), preferences()).unwrap();
    h.run_steps(2);
    assert_shows(&h, &AppTheme::pro_medium());

    open_preferences(h.state_mut(), "interface");
    assert!(set_draft(h.state_mut(), "interface.darkTheme", PrefValue::Text(SAMPLE_THEME_ID.into())));
    h.run_steps(2);
    assert_eq!(h.state().ui.theme.id().as_str(), SAMPLE_THEME_ID, "the draft shows before OK");
    crate::dialogs::testing::confirm(h.state_mut(), preferences()).unwrap();
    for _ in 0..4 {
        h.step();
        assert_eq!(h.state().ui.theme.id().as_str(), SAMPLE_THEME_ID, "the saved theme stays on screen while the suite loads it");
    }
}

/// Preferences open with the light mode and Pro Light Gray picked, and an installed theme the suite has not loaded.
fn light_gray_picked_beside_an_installed_theme() -> (H, AppTheme, craft::theme::ThemeId) {
    use craft::theme_store::Op;
    use craft::theme_store::testing::{SAMPLE_THEME_ID, SAMPLE_THEME_JSON};
    let mut h = window();
    h.state().framework.suite().watch().request(Op::Import { bytes: Arc::from(SAMPLE_THEME_JSON.as_bytes()), as_copy: false, show_in_apps: true });
    h.run_steps(3);
    let [_, _, light_gray, _] = AppTheme::brightnesses();
    assert!(set_draft(h.state_mut(), "interface.lightTheme", PrefValue::Text(light_gray.id().as_str().into())));
    assert!(set_draft(h.state_mut(), "interface.appearanceMode", PrefValue::Text("light".into())));
    h.run_steps(2);
    assert_shows(&h, &light_gray);
    (h, light_gray, craft::theme::ThemeId::parse(SAMPLE_THEME_ID).unwrap())
}

fn assert_loading(h: &H, theme: &craft::theme::ThemeId) {
    assert_eq!(h.state().framework.theme_availability(theme), Err(crate::app::framework::ThemeUnavailable::Loading));
}

/// A theme saved from elsewhere that the suite is still loading keeps the look on screen, but not a pick that no longer
/// applies: after Cancel, or with the mode set back while the other slot's pick stays in the window.
#[test]
fn a_pick_that_no_longer_applies_does_not_stay_while_a_saved_theme_loads() {
    for cancel in [true, false] {
        let (mut h, light_gray, sample) = light_gray_picked_beside_an_installed_theme();
        let ctx = h.ctx.clone();
        h.state_mut().pick_theme(&ctx, &sample, true);
        assert_loading(&h, &sample);
        if cancel {
            crate::dialogs::testing::cancel(h.state_mut(), preferences()).unwrap();
        } else {
            assert!(set_draft(h.state_mut(), "interface.appearanceMode", PrefValue::Text("dark".into())));
        }
        crate::prefs_ui::sync_appearance(h.state_mut(), &ctx);
        assert_loading(&h, &sample);
        assert_ne!(h.state().ui.theme, light_gray, "the pick stays on screen (cancel: {cancel})");
        assert!(h.state().ui.theme.is_dark(), "the saved dark slot shows (cancel: {cancel})");
    }
}

/// Once OK saved it, a pick is the look a loading theme keeps on screen, like any other saved theme.
#[test]
fn a_saved_pick_stays_while_the_next_theme_loads() {
    let (mut h, light_gray, sample) = light_gray_picked_beside_an_installed_theme();
    let ctx = h.ctx.clone();
    crate::dialogs::testing::confirm(h.state_mut(), preferences()).unwrap();
    h.run_steps(3);
    assert_shows(&h, &light_gray);
    h.state_mut().pick_theme(&ctx, &sample, false);
    assert_loading(&h, &sample);
    crate::prefs_ui::sync_appearance(h.state_mut(), &ctx);
    assert_shows(&h, &light_gray);
}

/// OK hands the look on screen over to the saved appearance at once: a theme chosen right after it, before a frame
/// starts, that the suite is still loading finds the saved look on screen and keeps it.
#[test]
fn a_theme_chosen_right_after_ok_keeps_the_saved_look_while_it_loads() {
    let (mut h, light_gray, sample) = light_gray_picked_beside_an_installed_theme();
    let ctx = h.ctx.clone();
    crate::dialogs::testing::confirm(h.state_mut(), preferences()).unwrap();
    h.state_mut().pick_theme(&ctx, &sample, false);
    assert_loading(&h, &sample);
    assert_shows(&h, &light_gray);
}

/// Apply hands the look over as OK does, with the window still open.
#[test]
fn a_theme_chosen_right_after_apply_keeps_the_saved_look_while_it_loads() {
    let (mut h, light_gray, sample) = light_gray_picked_beside_an_installed_theme();
    let ctx = h.ctx.clone();
    apply_window(h.state_mut()).unwrap();
    h.state_mut().pick_theme(&ctx, &sample, false);
    assert_loading(&h, &sample);
    assert_shows(&h, &light_gray);
}

/// With the mode switched to Sync with system on a dark desktop, the saved dark slot is the one in use: a light pick
/// left in the window shows nothing, so it does not keep the look while the saved dark theme loads.
#[test]
fn a_mode_pick_that_selects_the_saved_theme_does_not_keep_the_look() {
    let (mut h, light_gray, sample) = light_gray_picked_beside_an_installed_theme();
    let ctx = h.ctx.clone();
    h.state_mut().pick_theme(&ctx, &sample, true);
    assert_loading(&h, &sample);
    assert!(set_draft(h.state_mut(), "interface.appearanceMode", PrefValue::Text("auto".into())));
    crate::prefs_ui::sync_appearance(h.state_mut(), &ctx);
    assert_loading(&h, &sample);
    assert_ne!(h.state().ui.theme, light_gray, "the light pick stays on screen");
    assert!(h.state().ui.theme.is_dark(), "the saved dark slot shows in dark mode");
}

/// A theme picked in the window shows at once also while the suite is loading it, over a saved look and over another
/// pick.
#[test]
fn a_picked_theme_shows_while_the_suite_loads_it() {
    for over_saved in [true, false] {
        let (mut h, light_gray, sample) = light_gray_picked_beside_an_installed_theme();
        let ctx = h.ctx.clone();
        if over_saved {
            crate::dialogs::testing::confirm(h.state_mut(), preferences()).unwrap();
            h.run_steps(3);
        }
        // Saved for the dark mode from outside, the theme starts to load; the window picks it for the light one.
        h.state_mut().pick_theme(&ctx, &sample, true);
        assert_shows(&h, &light_gray);
        if over_saved {
            open_preferences(h.state_mut(), "interface");
        }
        assert!(set_draft(h.state_mut(), "interface.appearanceMode", PrefValue::Text("light".into())));
        assert!(set_draft(h.state_mut(), "interface.lightTheme", PrefValue::Text(sample.as_str().into())));
        crate::prefs_ui::sync_appearance(h.state_mut(), &ctx);
        assert_loading(&h, &sample);
        assert_eq!(h.state().ui.theme.id(), &sample, "the pick waits for the suite (over a saved look: {over_saved})");
        assert!(!h.state().ui.theme.is_dark());
    }
}

/// An outside write that saves the theme being previewed makes it the saved look: the next theme to load, picked
/// outside as well, keeps it on screen.
#[test]
fn a_pick_saved_from_outside_is_the_saved_look_while_the_next_theme_loads() {
    let (mut h, light_gray, sample) = light_gray_picked_beside_an_installed_theme();
    let ctx = h.ctx.clone();
    let values = json!({"interface.lightTheme": light_gray.id().as_str(), "interface.appearanceMode": "light"});
    h.state_mut().run("prefs.set", json!({"values": values})).unwrap();
    // The suite follows the write before the window's document has taken it over.
    let app = h.state_mut();
    if app.framework.sync_theme(&mut app.session) {
        crate::prefs_ui::show_selected_theme(app, &ctx);
    }
    crate::prefs_ui::sync_appearance(app, &ctx);
    h.run_steps(3);
    assert_shows(&h, &light_gray);
    h.state_mut().pick_theme(&ctx, &sample, false);
    assert_loading(&h, &sample);
    crate::prefs_ui::sync_appearance(h.state_mut(), &ctx);
    assert_shows(&h, &light_gray);
}

/// The window's pick stays on screen only while it is what the window selects: the draft switched to the slot of a
/// theme that another writer saved and the suite still loads shows that theme as far as the suite has it.
#[test]
fn a_pick_the_window_no_longer_selects_does_not_stay_when_the_other_slot_loads() {
    let (mut h, light_gray, sample) = light_gray_picked_beside_an_installed_theme();
    let ctx = h.ctx.clone();
    // The saved mode is light, as the pick: the pick is a theme of the slot in use.
    h.state_mut().run("prefs.set", json!({"values": {"interface.appearanceMode": "light"}})).unwrap();
    h.run_steps(3);
    assert_shows(&h, &light_gray);
    // Another writer saves only the dark slot; the suite loads it.
    h.state_mut().run("prefs.set", json!({"values": {"interface.darkTheme": sample.as_str()}})).unwrap();
    let app = h.state_mut();
    app.framework.sync_theme(&mut app.session);
    assert_loading(&h, &sample);
    assert_shows(&h, &light_gray);
    assert!(set_draft(h.state_mut(), "interface.appearanceMode", PrefValue::Text("dark".into())));
    crate::prefs_ui::sync_appearance(h.state_mut(), &ctx);
    assert_loading(&h, &sample);
    assert_ne!(h.state().ui.theme, light_gray, "the pick stays on screen");
    assert!(h.state().ui.theme.is_dark(), "the dark slot shows in dark mode");
}

/// A theme the suite still loads, picked in the window over another pick on screen, does not leave the earlier pick
/// there: here another writer saved that theme for the light slot and the window's pick follows it.
#[test]
fn a_pick_replaced_by_a_loading_theme_does_not_stay() {
    let (mut h, light_gray, sample) = light_gray_picked_beside_an_installed_theme();
    let ctx = h.ctx.clone();
    h.state_mut().run("prefs.set", json!({"values": {"interface.lightTheme": sample.as_str()}})).unwrap();
    let app = h.state_mut();
    app.framework.sync_theme(&mut app.session);
    assert_loading(&h, &sample);
    assert!(set_draft(h.state_mut(), "interface.lightTheme", PrefValue::Text(sample.as_str().into())));
    crate::prefs_ui::sync_appearance(h.state_mut(), &ctx);
    assert_ne!(h.state().ui.theme, light_gray, "the superseded pick stays on screen");
}

/// The desktop's mode can make the saved appearance select the look a window pick shows: it is the saved look then,
/// and the next saved theme to load keeps it, as the window's end does not repaint it.
#[test]
fn a_pick_the_desktop_made_the_saved_look_is_kept_while_the_next_theme_loads() {
    use craft::theme_store::Op;
    use craft::theme_store::testing::{SAMPLE_THEME_ID, SAMPLE_THEME_JSON};
    let mut h = window();
    let ctx = h.ctx.clone();
    h.state().framework.suite().watch().request(Op::Import { bytes: Arc::from(SAMPLE_THEME_JSON.as_bytes()), as_copy: false, show_in_apps: true });
    craft::ui::testing::style::report_os_theme(&ctx, true);
    h.state_mut().run("prefs.set", json!({"values": {"interface.appearanceMode": "auto"}})).unwrap();
    h.run_steps(3);
    assert!(set_draft(h.state_mut(), "interface.appearanceMode", PrefValue::Text("light".into())));
    h.run_steps(2);
    assert_shows(&h, &AppTheme::classic());
    craft::ui::testing::style::report_os_theme(&ctx, false);
    h.run_steps(2);
    assert_shows(&h, &AppTheme::classic());
    crate::dialogs::testing::cancel(h.state_mut(), preferences()).unwrap();
    h.run_steps(2);
    assert_shows(&h, &AppTheme::classic());
    let sample = craft::theme::ThemeId::parse(SAMPLE_THEME_ID).unwrap();
    h.state_mut().pick_theme(&ctx, &sample, false);
    assert_loading(&h, &sample);
    crate::prefs_ui::sync_appearance(h.state_mut(), &ctx);
    assert_shows(&h, &AppTheme::classic());
}
