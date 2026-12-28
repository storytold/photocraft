use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use craft::color_ui::ui::{CaptureResult, CaptureSource, StillCapture};
use craft::keymap::{Binding, CommandRef, Policy};
use craft::platform::screen::{Capture, ScreenError};
use egui::{Key, Modifiers, pos2};

use super::*;
use crate::screen_picker::tests::{App, click, monitor};
use crate::shortcut_dispatch::tests::{app_harness, tap};

/// The key the tests give the command: its Alt must not read as an Alt-click.
const KEY: &str = "Alt+Shift+F12";
const KEY_MODS: Modifiers = Modifiers { alt: true, shift: true, ..Modifiers::NONE };

/// The whole app over a 64 × 64 document, its screen captures answered by `capture`, with the captures it was asked
/// for counted. With `key`, the command has [`KEY`], given to it in Edit › Keyboard Shortcuts.
fn harness(key: bool, capture: impl Fn() -> CaptureResult + Send + Sync + 'static) -> (App, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let asked = calls.clone();
    let services = crate::Services {
        screen_capture: Some(Arc::new(move || -> Box<dyn CaptureSource> {
            asked.fetch_add(1, Ordering::Relaxed);
            Box::new(StillCapture::new(capture()))
        })),
        ..Default::default()
    };
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    let mut app = PhotocraftApp::new(session, services);
    if key {
        use crate::prefs_ui::shortcuts::{assign, press_ok};
        let ctx = app.ctx().clone();
        crate::prefs_ui::open_shortcuts(&mut app, 0);
        assign(&mut app, &CommandRef::new(ID), Binding::parse(KEY).unwrap(), Policy::Refuse).expect("the dialog's keymap has the command, and the key is free");
        press_ok(&mut app, &ctx);
    }
    (app_harness(app), calls)
}

/// A capture that picks `rgb` (sRGB) at once with no capture windows, as the browser's and the portal's pickers do.
fn color(rgb: [f32; 3]) -> impl Fn() -> CaptureResult + Send + Sync + 'static {
    move || Ok(Capture::Color(rgb))
}

fn press_key(h: &mut App) {
    tap(h, Key::F12, KEY_MODS);
    h.run_steps(3);
}

fn hex(c: [f32; 4]) -> String {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", byte(c[0]), byte(c[1]), byte(c[2]))
}

fn colors(h: &App) -> (String, String) {
    (hex(h.state().session.tools.foreground), hex(h.state().session.tools.background))
}

/// Edit › Keyboard Shortcuts lists the command under Tools with no key, so it can be given one; a `.kys` file and
/// the conflict check know it too (the engine's bindable list).
#[test]
fn keyboard_shortcuts_list_it_under_tools_without_a_key() {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let keymap = crate::prefs_ui::shortcuts::draft_keymap(&app);
    let row = keymap.catalog().iter().find(|row| row.command.id == ID).expect("listed");
    assert_eq!(row.label, "Pick Screen Color");
    assert_eq!(row.paths, [["Tools", "Pick Screen Color"]], "filed under Tools");
    assert!(row.defaults.is_empty() && keymap.bindings(&row.command).is_empty(), "no key until one is assigned");
    assert!(photocraft_engine::prefs::bindable_items().any(|item| item.0 == ID && item.3.is_none()));
}

/// The key the person gave it in Edit › Keyboard Shortcuts picks a screen colour into the foreground, with no
/// dialog, in the RGB working space: sRGB red is red 219 in Adobe RGB, not 255. Alt in the key itself does not make
/// it the background (only an Alt-click in the capture does).
#[test]
fn an_assigned_key_picks_into_the_foreground_in_the_working_space() {
    let (mut h, calls) = harness(true, color([1.0, 0.0, 0.0]));
    h.state_mut().run("edit.colorSettings", json!({"workingRgb": "adobe-rgb-compat"})).unwrap();
    let background = h.state().session.tools.background;
    press_key(&mut h);
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert!(h.state().framework.dialogs.stack().is_empty() && !crate::prefs_ui::shortcuts_open(h.state()), "no dialog");
    let [r, g, b, _] = h.state().session.tools.foreground;
    assert_eq!((r * 255.0).round(), 219.0, "{}", hex(h.state().session.tools.foreground));
    assert!(g <= 2.5 / 255.0 && b <= 2.5 / 255.0, "{}", hex(h.state().session.tools.foreground));
    assert_eq!(h.state().session.tools.background, background);
    assert!(!crate::screen_picker::busy(h.state()));
}

/// In the capture windows a click picks the foreground and an Alt-click the background, as the Eyedropper does.
#[test]
fn an_alt_click_in_the_capture_picks_the_background() {
    let (mut h, _) = harness(true, || Ok(Capture::Images(vec![monitor()])));
    let (red, blue) = (pos2(100.0, 150.0), pos2(300.0, 150.0));
    let (_, background) = colors(&h);
    press_key(&mut h);
    assert!(crate::screen_picker::busy(h.state()), "the capture is up");
    click(&mut h, blue, false, false);
    assert_eq!(colors(&h), ("#0000ff".into(), background), "a click picks the foreground");
    press_key(&mut h);
    click(&mut h, red, true, true);
    assert_eq!(colors(&h), ("#0000ff".into(), "#ff0000".into()), "an Alt-click picks the background");
    assert!(!crate::screen_picker::busy(h.state()) && !h.state().ui.status_error, "{}", h.state().ui.status);
}

/// Where the screen can't be sampled (a desktop that answers a capture as unsupported, a browser without the
/// EyeDropper API), the command is greyed and its key says why on the status bar.
#[test]
fn where_the_screen_cannot_be_sampled_the_key_says_why() {
    let (mut h, calls) = harness(true, || Err(ScreenError::Unsupported));
    let before = colors(&h);
    assert!(crate::menus::is_enabled(h.state(), ID));
    // The first press finds out.
    press_key(&mut h);
    assert!(!crate::menus::is_enabled(h.state(), ID), "greyed once the capture said it is unsupported");
    h.state_mut().ui.status.clear();
    h.state_mut().ui.status_error = false;
    press_key(&mut h);
    assert!(h.state().ui.status_error && h.state().ui.status.contains(UNAVAILABLE), "{}", h.state().ui.status);
    assert_eq!((calls.load(Ordering::Relaxed), colors(&h)), (1, before), "no second capture, no colour");
    let ctx = h.ctx.clone();
    assert!(invoke(h.state_mut(), &ctx, &Value::Null).is_err());
}

/// `target` fixes the colour the pick goes to; bad params and a second pick while one is open are errors, not a
/// second picker.
#[test]
fn target_param_and_errors() {
    let (mut h, calls) = harness(false, color([0.0, 0.0, 1.0]));
    let ctx = h.ctx.clone();
    for bad in [json!({"target": "sideways"}), json!({"target": 1}), json!({"target": true})] {
        assert!(invoke(h.state_mut(), &ctx, &bad).is_err(), "{bad}");
    }
    let (foreground, _) = colors(&h);
    invoke(h.state_mut(), &ctx, &json!({"target": "background"})).unwrap();
    assert!(invoke(h.state_mut(), &ctx, &Value::Null).is_err(), "a pick is already queued");
    h.run_steps(4);
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert_eq!(colors(&h), (foreground, "#0000ff".into()), "sRGB is the default working space");
    // Through the menus' entry point (the control channel's and the search's) as well.
    crate::menus::invoke(h.state_mut(), &ctx, ID, json!({"target": "foreground"})).unwrap();
    h.run_steps(4);
    assert_eq!(colors(&h), ("#0000ff".into(), "#0000ff".into()));
}

/// A cancelled pick (Esc, a right-click, the portal's Cancel) leaves both colours alone.
#[test]
fn a_cancelled_pick_changes_nothing() {
    let (mut h, calls) = harness(false, || Err(ScreenError::Cancelled));
    let before = colors(&h);
    let ctx = h.ctx.clone();
    invoke(h.state_mut(), &ctx, &Value::Null).unwrap();
    h.run_steps(4);
    assert_eq!((calls.load(Ordering::Relaxed), colors(&h)), (1, before));
    assert!(!h.state().ui.status_error && !crate::screen_picker::busy(h.state()));
}

#[test]
fn srgb_converts_to_the_working_space() {
    let mut s = photocraft_engine::Session::new();
    let same = srgb_to_working(&s, [0.2, 0.4, 0.6]).unwrap();
    for (got, want) in same.iter().zip([0.2, 0.4, 0.6]) {
        assert!((got - want).abs() < 1e-3, "{same:?}");
    }
    s.execute("edit.colorSettings", json!({"workingRgb": "adobe-rgb-compat"})).unwrap();
    // sRGB and Adobe RGB share their red primary, so this is 219, 0, 0 exactly; the CMS leaves about 2/255 of green,
    // as Edit › Convert to Profile does with the same pixel.
    let red = srgb_to_working(&s, [1.0, 0.0, 0.0]).unwrap();
    assert!((red[0] * 255.0 - 219.0).abs() < 0.5 && red[1] <= 2.5 / 255.0 && red[2] <= 2.5 / 255.0, "{red:?}");
    // Black and white stay put; out-of-range and NaN input is clamped, not passed on.
    for (input, want) in [([0.0; 3], 0.0), ([1.0; 3], 1.0), ([f32::NAN, -1.0, 0.0], 0.0)] {
        let out = srgb_to_working(&s, input).unwrap();
        assert!(out.iter().all(|v| (v - want).abs() < 1e-3), "{input:?} → {out:?}");
    }
}
