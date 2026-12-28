//! The driver's own part of a pick: the pick a command asks for, the Alt of its click, and the keyboard given back.

use std::sync::{Arc, Mutex};

use craft::color_ui::ui::{CaptureResult, CaptureSource};
use craft::platform::screen::{Capture, ScreenError, ScreenImage};
use egui::{Modifiers, PointerButton, Pos2, ViewportCommand, ViewportId, ViewportInfo, pos2};
use egui_kittest::Harness;

use super::*;
use crate::shortcut_dispatch::tests::app_harness;

pub(crate) type App = Harness<'static, Box<PhotocraftApp>>;

/// A capture whose result the test gives when it wants it; until then the capture is under way.
#[derive(Clone, Default)]
struct Later(Arc<Mutex<Option<CaptureResult>>>);

impl Later {
    fn answer(&self, result: CaptureResult) {
        *self.0.lock().unwrap() = Some(result);
    }
}

impl CaptureSource for Later {
    fn poll(&self) -> Option<CaptureResult> {
        self.0.lock().unwrap().take()
    }
}

/// One 400 × 300 monitor at the desktop's origin: red left of x = 200, blue from there.
pub(crate) fn monitor() -> ScreenImage {
    let rgba = (0..300).flat_map(|_| (0..400).flat_map(|x| if x < 200 { [255, 0, 0, 255] } else { [0, 0, 255, 255] })).collect();
    ScreenImage { origin: [0, 0], size: [400, 300], scale: 1.0, rgba: Arc::new(rgba), icc_profile: None, name: "Test".into() }
}

/// A click at `at` in the capture, with Alt held as the button goes down (`press`) and as it comes up (`release`).
pub(crate) fn click(h: &mut App, at: Pos2, press: bool, release: bool) {
    let mods = |alt| Modifiers { alt, ..Modifiers::NONE };
    h.event(egui::Event::PointerMoved(at));
    h.event(egui::Event::ModifiersChanged(mods(press)));
    h.event(egui::Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: mods(press) });
    h.event(egui::Event::ModifiersChanged(mods(release)));
    h.event(egui::Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: mods(release) });
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(3);
}

/// The whole app with its screen captures answered through the returned [`Later`].
fn harness() -> (App, Later) {
    let later = Later::default();
    let source = later.clone();
    let services = crate::Services { screen_capture: Some(Arc::new(move || -> Box<dyn CaptureSource> { Box::new(source.clone()) })), ..Default::default() };
    (app_harness(PhotocraftApp::new(photocraft_engine::Session::new(), services)), later)
}

/// A pick over [`monitor`] asked for as a command does, its capture up.
fn capture_up() -> App {
    let (mut h, later) = harness();
    let ctx = h.ctx.clone();
    assert!(request(h.state_mut(), &ctx, "command"));
    later.answer(Ok(Capture::Images(vec![monitor()])));
    h.run_steps(3);
    assert!(busy(h.state()), "the capture is up");
    h
}

/// The Alt held as the button goes down goes with the pick (the Eyedropper picks the background colour with Alt),
/// whatever the key does by the release. The click itself picks although the app's own UI is disabled meanwhile
/// (#20648).
#[test]
fn the_alt_held_at_the_press_goes_with_the_pick() {
    let red = Srgba::rgb(1.0, 0.0, 0.0);
    for (press, release) in [(true, false), (false, true), (false, false)] {
        let mut h = capture_up();
        click(&mut h, pos2(100.0, 150.0), press, release);
        assert!(!busy(h.state()), "a click ends the pick");
        assert_eq!(take_picked(h.state_mut(), "command"), Some((red, press)), "Alt at the press {press}, at the release {release}");
    }
}

/// An Alt that comes up in the same pass as the press it was held for still goes with the pick: the pass's
/// modifiers are those after its last event. (The harness gives each queued event a pass of its own, so this one
/// runs a bare pass.)
#[test]
fn an_alt_released_in_the_pass_of_its_press_goes_with_the_pick() {
    let at = pos2(100.0, 150.0);
    let alt = Modifiers { alt: true, ..Modifiers::NONE };
    for (pressed_with, expected) in [(alt, Some(true)), (Modifiers::NONE, Some(false))] {
        let ctx = Context::default();
        let mut input = egui::RawInput::default();
        input.viewports.entry(ViewportId::ROOT).or_default();
        input.events = vec![
            egui::Event::PointerMoved(at),
            egui::Event::ModifiersChanged(pressed_with),
            egui::Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: pressed_with },
            egui::Event::ModifiersChanged(Modifiers::NONE),
        ];
        let mut seen = None;
        let mut out = ctx.run_ui(input, |ui| seen = Some(super::pressed_alt(ui.ctx(), &mut Vec::new())));
        out.textures_delta.clear(); // the font atlas: no renderer here
        assert_eq!(seen, Some(expected), "pressed with {pressed_with:?}");
    }
}

/// A pick a command asked for goes to its owner alone, once, with the Alt of its click. A pick that ends with no
/// click of ours (the browser's or the portal's own picker) reports no Alt, whatever the pick before it had.
#[test]
fn a_requested_pick_reports_its_alt_once_and_a_new_pick_starts_without_it() {
    let (mut h, later) = harness();
    let ctx = h.ctx.clone();
    assert!(request(h.state_mut(), &ctx, "command"));
    assert!(!request(h.state_mut(), &ctx, "command") && !request(h.state_mut(), &ctx, "another"), "one pick at a time");
    later.answer(Ok(Capture::Images(vec![monitor()])));
    h.run_steps(3);
    click(&mut h, pos2(300.0, 150.0), true, false);
    assert_eq!(take_picked(h.state_mut(), "another"), None);
    assert_eq!(take_picked(h.state_mut(), "command"), Some((Srgba::rgb(0.0, 0.0, 1.0), true)));
    assert_eq!(take_picked(h.state_mut(), "command"), None);

    assert!(request(h.state_mut(), &ctx, "command"));
    later.answer(Ok(Capture::Color([0.0, 1.0, 0.0])));
    h.run_steps(3);
    assert_eq!(take_picked(h.state_mut(), "command"), Some((Srgba::rgb(0.0, 1.0, 0.0), false)));
}

/// The main window with the keyboard, or with `capture`, a window that opened since, holding it.
fn windows(h: &mut App, capture: Option<ViewportId>) {
    let info = |focused| ViewportInfo { focused: Some(focused), native_pixels_per_point: Some(1.0), ..Default::default() };
    let viewports = &mut h.input_mut().viewports;
    viewports.retain(|id, _| *id == ViewportId::ROOT);
    if let Some(root) = viewports.get_mut(&ViewportId::ROOT) {
        root.focused = Some(capture.is_none());
    }
    viewports.extend(capture.map(|capture| (capture, info(true))));
}

/// Runs `steps` frames; whether one of them asked the operating system to focus the main window.
fn focus_asked(h: &mut App, steps: usize) -> bool {
    let mut asked = false;
    for _ in 0..steps {
        h.run_steps(1);
        asked |= h.output().viewport_output.get(&ViewportId::ROOT).is_some_and(|out| out.commands.contains(&ViewportCommand::Focus));
    }
    asked
}

/// The capture windows take the keyboard, and when they close macOS gives it to no window: keys go nowhere until a
/// click. So a pick that ends with the keyboard in another window of the app than before gives it back to the window
/// that had it, whether it ended in a colour or was cancelled. A pick that moved no keyboard (the browser's or the
/// portal's own picker) asks for no focus.
#[test]
fn closing_the_picker_windows_gives_the_main_window_the_keyboard() {
    let capture = ViewportId::from_hash_of("a capture window");
    for (result, took_keyboard) in [
        (Ok(Capture::Color([1.0, 0.0, 0.0])), true),
        (Err(ScreenError::Cancelled), true),
        (Ok(Capture::Color([1.0, 0.0, 0.0])), false),
        (Err(ScreenError::Cancelled), false),
    ] {
        let (mut h, later) = harness();
        let ctx = h.ctx.clone();
        windows(&mut h, None);
        h.run_steps(2);
        assert!(request(h.state_mut(), &ctx, "command"));
        assert!(!focus_asked(&mut h, 2) && busy(h.state()), "the capture is under way");
        windows(&mut h, took_keyboard.then_some(capture));
        assert!(!focus_asked(&mut h, 2), "no focus is asked for while the pick runs");
        later.answer(result.clone());
        assert_eq!(focus_asked(&mut h, 3), took_keyboard, "{result:?}");
        assert!(!busy(h.state()));
        assert!(!focus_asked(&mut h, 2), "once");
    }
}
