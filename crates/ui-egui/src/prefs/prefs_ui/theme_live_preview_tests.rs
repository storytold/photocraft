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
    let h = prefs_harness(&files, "interface", vec2(1400.0, 1000.0), save_start);
    assert_shows(&h, &AppTheme::pro_medium());
    h
}

/// The saved appearance every case starts from.
fn save_start(app: &mut PhotocraftApp) {
    let values = json!({
        "interface.language": "en",
        "interface.appearanceMode": "dark",
        "interface.lightTheme": "craft.classic",
        "interface.darkTheme": AppTheme::pro_medium().id().as_str(),
    });
    app.run("prefs.set", json!({"values": values})).unwrap();
}

/// Takes the app back to where [`window`] starts it, for the next case.
fn start_again(h: &mut H) {
    if window_open(h.state()) {
        crate::dialogs::testing::cancel(h.state_mut(), preferences()).unwrap();
    }
    save_start(h.state_mut());
    h.run_steps(3);
    open_preferences(h.state_mut(), "interface");
    h.run_steps(2);
    assert_shows(h, &AppTheme::pro_medium());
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
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(!window_open(h.state()));
    assert_shows(&h, &AppTheme::pro_medium());
    assert_eq!(h.state().session.prefs.rev(), revision, "Cancel writes nothing");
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

/// #11120: the preview covers only what was picked in the window. With nothing picked, a choice made outside it shows at
/// once. One made during a preview starts from the saved theme and shows after Cancel: the unsaved mode and theme must
/// not reach the settings through it.
#[test]
fn a_choice_from_elsewhere_shows_at_once_and_starts_from_the_saved_theme() {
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

    type Choose = fn(&mut PhotocraftApp, &egui::Context);
    // From the saved Medium Gray, Darken Interface goes to the darkest theme, and its reply names that one, not the
    // pick on screen.
    let darken: Choose = |app, ctx| {
        let reply = crate::menus::invoke(app, ctx, "view.darkenInterface", json!({})).unwrap();
        assert_eq!(reply["theme"], AppTheme::pro().id().as_str());
    };
    // A theme id set over the control port goes to the saved mode.
    let set_id: Choose = |app, ctx| {
        let (request, _rx) = crate::control::ControlRequest::new("ui.set", json!({"theme": "craft.studio"}));
        assert!(matches!(crate::control::handle(app, ctx, &request), crate::control::Reply::Done(reply) if reply["ok"] == true));
    };
    for (choose, chosen) in [(darken, AppTheme::pro()), (set_id, studio)] {
        start_again(&mut h);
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
        assert_shows(&h, &chosen);
    }
}

/// Installs a theme called `name`: no app uses it yet, so it is in the suite's library but not loaded.
fn install(h: &mut H, name: &str) -> craft::theme::ThemeId {
    use craft::theme_store::Op;
    use craft::theme_store::testing::{SAMPLE_THEME_ID, SAMPLE_THEME_JSON};
    let id = format!("sample.{name}");
    let theme = SAMPLE_THEME_JSON.replace(SAMPLE_THEME_ID, &id);
    h.state().framework.suite().watch().request(Op::Import { bytes: Arc::from(theme.as_bytes()), as_copy: false, show_in_apps: true });
    h.run_steps(3);
    let id = craft::theme::ThemeId::parse(&id).unwrap();
    assert_eq!(h.state().framework.theme_availability(&id), Err(crate::app::framework::ThemeUnavailable::NotPicked));
    id
}

/// A case of its own: Preferences open with the light mode and Pro Light Gray picked, beside an installed theme the
/// suite has not loaded. Each case names its own theme, as the suite keeps one it loaded.
fn light_gray_picked_beside_an_installed_theme(h: &mut H, name: &str) -> (AppTheme, craft::theme::ThemeId) {
    start_again(h);
    let sample = install(h, name);
    let [_, _, light_gray, _] = AppTheme::brightnesses();
    assert!(set_draft(h.state_mut(), "interface.lightTheme", PrefValue::Text(light_gray.id().as_str().into())));
    assert!(set_draft(h.state_mut(), "interface.appearanceMode", PrefValue::Text("light".into())));
    h.run_steps(2);
    assert_shows(h, &light_gray);
    (light_gray, sample)
}

fn assert_loading(h: &H, theme: &craft::theme::ThemeId) {
    assert_eq!(h.state().framework.theme_availability(theme), Err(crate::app::framework::ThemeUnavailable::Loading));
}

/// A theme saved from elsewhere that the suite is still loading keeps the look on screen, but not a pick that no longer
/// applies: the theme then shows as far as the suite has it.
#[test]
fn a_pick_that_no_longer_applies_does_not_stay_while_a_saved_theme_loads() {
    let mut h = window();
    let ctx = h.ctx.clone();
    let assert_gone = |h: &H, light_gray: &AppTheme, sample: &craft::theme::ThemeId, case: &str| {
        assert_loading(h, sample);
        assert_ne!(h.state().ui.theme, *light_gray, "the pick stays on screen: {case}");
        assert!(h.state().ui.theme.is_dark(), "the saved dark slot shows: {case}");
    };

    // After Cancel; with the mode set back while the other slot's pick stays in the window; and with the mode switched
    // to Sync with system on a dark desktop, where the saved dark slot is the one in use.
    for case in ["cancel", "dark", "auto"] {
        let (light_gray, sample) = light_gray_picked_beside_an_installed_theme(&mut h, case);
        h.state_mut().pick_theme(&ctx, &sample, true);
        assert_loading(&h, &sample);
        if case == "cancel" {
            crate::dialogs::testing::cancel(h.state_mut(), preferences()).unwrap();
        } else {
            assert!(set_draft(h.state_mut(), "interface.appearanceMode", PrefValue::Text(case.into())));
        }
        crate::prefs_ui::sync_appearance(h.state_mut(), &ctx);
        assert_gone(&h, &light_gray, &sample, case);
    }

    // The saved mode is light, as the pick: the pick is a theme of the slot in use. Then another writer saves only the
    // dark slot, the suite loads it, and the window's mode switches to it.
    let (light_gray, sample) = light_gray_picked_beside_an_installed_theme(&mut h, "other-slot");
    h.state_mut().run("prefs.set", json!({"values": {"interface.appearanceMode": "light"}})).unwrap();
    h.run_steps(3);
    assert_shows(&h, &light_gray);
    h.state_mut().run("prefs.set", json!({"values": {"interface.darkTheme": sample.as_str()}})).unwrap();
    let app = h.state_mut();
    app.framework.sync_theme(&mut app.session);
    assert_loading(&h, &sample);
    assert_shows(&h, &light_gray);
    assert!(set_draft(h.state_mut(), "interface.appearanceMode", PrefValue::Text("dark".into())));
    crate::prefs_ui::sync_appearance(h.state_mut(), &ctx);
    assert_gone(&h, &light_gray, &sample, "the other slot loads");

    // Another writer saves a theme for the light slot and the window's pick follows it, over the earlier pick.
    let (light_gray, sample) = light_gray_picked_beside_an_installed_theme(&mut h, "replaced");
    h.state_mut().run("prefs.set", json!({"values": {"interface.lightTheme": sample.as_str()}})).unwrap();
    let app = h.state_mut();
    app.framework.sync_theme(&mut app.session);
    assert_loading(&h, &sample);
    assert!(set_draft(h.state_mut(), "interface.lightTheme", PrefValue::Text(sample.as_str().into())));
    crate::prefs_ui::sync_appearance(h.state_mut(), &ctx);
    assert_ne!(h.state().ui.theme, light_gray, "the superseded pick stays on screen");
    assert_eq!(h.state().ui.theme.id(), &sample, "the pick that replaced it shows");
    assert!(!h.state().ui.theme.is_dark(), "in its light look");
}

/// Once it is the saved look, a pick is what a loading theme keeps on screen, like any other saved theme.
#[test]
fn a_pick_that_became_the_saved_look_stays_while_the_next_theme_loads() {
    let mut h = window();
    let ctx = h.ctx.clone();

    // OK and Apply hand the look over at once: a theme chosen right after them, before a frame starts, keeps it, and so
    // does one chosen some frames after OK.
    for case in ["right-after-ok", "right-after-apply", "after-ok"] {
        let (light_gray, sample) = light_gray_picked_beside_an_installed_theme(&mut h, case);
        if case == "right-after-apply" {
            apply_window(h.state_mut()).unwrap();
        } else {
            crate::dialogs::testing::confirm(h.state_mut(), preferences()).unwrap();
        }
        if case == "after-ok" {
            h.run_steps(3);
            assert_shows(&h, &light_gray);
        }
        h.state_mut().pick_theme(&ctx, &sample, false);
        assert_loading(&h, &sample);
        if case == "after-ok" {
            crate::prefs_ui::sync_appearance(h.state_mut(), &ctx);
        }
        assert_shows(&h, &light_gray);
    }

    // An outside write saves the theme being previewed.
    let (light_gray, sample) = light_gray_picked_beside_an_installed_theme(&mut h, "saved-outside");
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

    // The desktop's mode makes the saved appearance select the look the pick shows, and the window's end does not
    // repaint it.
    start_again(&mut h);
    let sample = install(&mut h, "desktop");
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
    h.state_mut().pick_theme(&ctx, &sample, false);
    assert_loading(&h, &sample);
    crate::prefs_ui::sync_appearance(h.state_mut(), &ctx);
    assert_shows(&h, &AppTheme::classic());
}

/// A theme picked in the window shows at once, before the suite loads it and while it does, over a saved look and over
/// another pick, goes with Cancel, and stays while it loads after OK.
#[test]
fn a_picked_theme_shows_before_and_while_the_suite_loads_it() {
    let mut h = window();
    let ctx = h.ctx.clone();
    let sample = install(&mut h, "not-loaded");
    assert!(set_draft(h.state_mut(), "interface.darkTheme", PrefValue::Text(sample.as_str().into())));
    h.run_steps(2);
    assert_eq!(h.state().ui.theme.id(), &sample, "the draft shows before OK");
    crate::dialogs::testing::cancel(h.state_mut(), preferences()).unwrap();
    h.run_steps(2);
    assert_shows(&h, &AppTheme::pro_medium());
    open_preferences(h.state_mut(), "interface");
    assert!(set_draft(h.state_mut(), "interface.darkTheme", PrefValue::Text(sample.as_str().into())));
    h.run_steps(2);
    crate::dialogs::testing::confirm(h.state_mut(), preferences()).unwrap();
    for _ in 0..4 {
        h.step();
        assert_eq!(h.state().ui.theme.id(), &sample, "the saved theme stays on screen while the suite loads it");
    }

    for over_saved in [true, false] {
        let (light_gray, sample) = light_gray_picked_beside_an_installed_theme(&mut h, if over_saved { "over-saved" } else { "over-pick" });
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
