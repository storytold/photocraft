//! Disable Touch Drawing on the whole app, with the events egui-winit makes from Windows Ink contacts (touch events and
//! the pointer events of the one contact it follows) and from a WinTab pen (a mouse and the tablet feed).

use egui::{Event, Modifiers, PointerButton, Pos2, TouchDeviceId, TouchId, TouchPhase, Vec2, vec2};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;
use crate::stylus::PenSample;

type App = Harness<'static, Box<PhotocraftApp>>;

const PEN: u64 = 7;
const FINGER: u64 = 20;
const SECOND: u64 = 21;

/// What Windows reports as the pressure of a touch screen without a force sensor.
const NO_SENSOR: Option<f32> = Some(0.5);

/// The pointer egui-winit keeps from touch contacts.
#[derive(Default)]
struct Winit {
    owner: Option<u64>,
    /// Whether it has a pointer position; without one it makes no button events.
    placed: bool,
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
}

impl Winit {
    fn contact(&mut self, id: u64, phase: TouchPhase, pos: Pos2, force: Option<f32>) -> Vec<Event> {
        let mut events = vec![Event::Touch { device_id: TouchDeviceId(1), id: TouchId(id), phase, pos, force }];
        if self.owner.is_none_or(|owner| owner == id) {
            match phase {
                TouchPhase::Start => {
                    self.owner = Some(id);
                    self.placed = true;
                    events.extend([Event::PointerMoved(pos), button(pos, true)]);
                }
                TouchPhase::Move => {
                    self.placed = true;
                    events.push(Event::PointerMoved(pos));
                }
                TouchPhase::End => {
                    self.owner = None;
                    if std::mem::take(&mut self.placed) {
                        events.push(button(pos, false));
                    }
                    events.push(Event::PointerGone);
                }
                TouchPhase::Cancel => {
                    self.owner = None;
                    self.placed = false;
                    events.push(Event::PointerGone);
                }
            }
        }
        events
    }
}

struct Screen {
    app: App,
    winit: Winit,
}

impl Screen {
    /// The Brush on an empty document, on a platform that knows the pen's touch id, with the preference set.
    fn new(disabled: bool) -> Self {
        let services = crate::Services { pen_touches: Some(Box::new(|| vec![TouchId(PEN)])), ..Default::default() };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        app.run("prefs.set", json!({"path": "tools.disableTouchDrawing", "value": disabled})).unwrap();
        app.run("prefs.set", json!({"path": "enhancedControls.rotateViewWithTrackpad", "value": true})).unwrap();
        app.sync_views();
        let ctx = app.ctx().clone();
        let mut app = Harness::builder().with_size(vec2(1440.0, 900.0)).with_context(ctx).with_max_steps(64).build_eframe(move |_| app);
        app.run_steps(4);
        app.state_mut().ui.tool = Tool::Brush;
        app.run_steps(2);
        app.state_mut().run("tools.setBrush", json!({"brush": {"size": 12, "pressureSize": true, "smoothing": {"amount": 0}}})).unwrap();
        app.run_steps(1);
        Self { app, winit: Winit::default() }
    }

    fn center(&self) -> Pos2 {
        self.app.state().last_canvas_rect.center()
    }

    /// Hands `events` to one frame, as egui-winit does (`Harness::event` gives each a frame of its own).
    fn frame(&mut self, events: Vec<Event>) {
        self.app.input_mut().events.extend(events);
        self.app.run_steps(1);
    }

    fn touch(&mut self, id: u64, phase: TouchPhase, pos: Pos2, force: Option<f32>) {
        let events = self.winit.contact(id, phase, pos, force);
        self.frame(events);
    }

    fn drag(&mut self, id: u64, from: Pos2, by: Vec2, force: Option<f32>) {
        self.touch(id, TouchPhase::Start, from, force);
        for step in 1..=6 {
            self.touch(id, TouchPhase::Move, from + by * (step as f32 / 6.0), force);
        }
        self.touch(id, TouchPhase::End, from + by, force);
        self.app.run_steps(3);
    }

    /// Press and release before the app runs a frame.
    fn tap(&mut self, id: u64, pos: Pos2, force: Option<f32>) {
        let mut events = self.winit.contact(id, TouchPhase::Start, pos, force);
        events.extend(self.winit.contact(id, TouchPhase::End, pos, None));
        self.frame(events);
        self.app.run_steps(4);
    }

    fn revision(&self) -> u64 {
        self.app.state().session.active().unwrap().revision
    }

    fn pixels(&self) -> Vec<f32> {
        let doc = &self.app.state().session.active().unwrap().doc;
        photocraft_compose::flatten(doc).px.iter().flatten().copied().collect()
    }

    /// Zoom, rotation and centre of the view.
    fn view(&self) -> (f32, f32, [f32; 2]) {
        let view = &self.app.state().ui.views[0];
        (view.zoom, view.rotation, view.center)
    }
}

#[test]
fn a_finger_never_draws_whatever_force_it_reports() {
    for force in [None, NO_SENSOR] {
        let mut s = Screen::new(true);
        let (at, before) = (s.center(), s.revision());
        s.tap(FINGER, at, force);
        assert_eq!(s.revision(), before, "a tap shorter than a frame, force {force:?}");
        s.touch(FINGER, TouchPhase::Start, at, force);
        s.touch(FINGER, TouchPhase::End, at, None);
        s.app.run_steps(3);
        assert_eq!(s.revision(), before, "a tap over two frames, force {force:?}");
        s.drag(FINGER, at, vec2(80.0, 20.0), force);
        assert_eq!(s.revision(), before, "a drag, force {force:?}");
    }
}

#[test]
fn a_finger_does_not_draw_after_the_pen_did() {
    let mut s = Screen::new(true);
    let at = s.center();
    for round in 0..2 {
        let before = s.revision();
        s.touch(PEN, TouchPhase::Move, at, None);
        s.drag(PEN, at, vec2(60.0, 0.0), Some(0.7));
        let drawn = s.revision();
        assert_ne!(drawn, before, "the pen paints, round {round}");
        s.drag(FINGER, at + vec2(0.0, 40.0), vec2(60.0, 0.0), NO_SENSOR);
        s.tap(FINGER, at + vec2(0.0, 60.0), None);
        assert_eq!(s.revision(), drawn, "the finger does not, round {round}");
    }
    let drawn = s.revision();
    s.tap(PEN, at + vec2(0.0, -40.0), Some(0.4));
    assert_ne!(s.revision(), drawn, "a pen tap still paints its dab");
}

/// Contacts that follow each other within one frame: the canvas gets their presses in later passes.
#[test]
fn quick_contacts_in_one_frame_stay_told_apart() {
    let burst = |ids: &[u64]| {
        let mut s = Screen::new(true);
        let (at, before) = (s.center(), s.revision());
        let mut events = Vec::new();
        for (nr, id) in ids.iter().enumerate() {
            let pos = at + vec2(30.0 * nr as f32, 0.0);
            events.extend(s.winit.contact(*id, TouchPhase::Start, pos, Some(0.3)));
            events.extend(s.winit.contact(*id, TouchPhase::End, pos, None));
        }
        s.frame(events);
        s.app.run_steps(8);
        s.revision() - before
    };
    assert_eq!(burst(&[FINGER, SECOND, FINGER]), 0, "finger taps");
    let pen = burst(&[PEN]);
    assert!(pen > 0);
    assert_eq!(burst(&[PEN, FINGER]), pen, "a finger after the pen");
    assert_eq!(burst(&[FINGER, PEN, SECOND]), pen, "the pen between fingers");
}

/// The next stroke of a quick hatch starts in the frame the last one ends in.
#[test]
fn a_stroke_right_after_another_starts_at_its_own_pressure() {
    let hatch = |together: bool| {
        let mut s = Screen::new(true);
        let (a, b) = (s.center(), s.center() + vec2(0.0, 40.0));
        s.touch(PEN, TouchPhase::Start, a, Some(0.2));
        let mut lift = s.winit.contact(PEN, TouchPhase::End, a, Some(0.2));
        let next = s.winit.contact(PEN, TouchPhase::Start, b, Some(0.2));
        if together {
            lift.extend(next);
            s.frame(lift);
        } else {
            s.frame(lift);
            s.frame(next);
        }
        s.app.run_steps(2);
        s.touch(PEN, TouchPhase::Move, b + vec2(30.0, 0.0), Some(0.2));
        s.touch(PEN, TouchPhase::End, b + vec2(30.0, 0.0), Some(0.2));
        s.app.run_steps(3);
        s.pixels()
    };
    assert!(hatch(true) == hatch(false));
}

#[test]
fn the_pen_keeps_its_pressure() {
    let ink = |force| {
        let mut s = Screen::new(true);
        let (at, before) = (s.center(), s.pixels());
        s.drag(PEN, at, vec2(60.0, 0.0), Some(force));
        s.pixels().iter().zip(&before).filter(|(a, b)| (**a - **b).abs() > 0.1).count()
    };
    let (light, heavy) = (ink(0.2), ink(0.9));
    assert!(light > 0 && heavy > light, "light {light}, heavy {heavy}");
}

/// A pen stroke with `palm` called before and between its moves.
fn stroke_with(palm: impl Fn(&mut Screen, usize)) -> Vec<f32> {
    let mut s = Screen::new(true);
    let at = s.center();
    palm(&mut s, 0);
    s.touch(PEN, TouchPhase::Start, at, Some(0.3));
    for step in 1..=4 {
        palm(&mut s, step);
        s.touch(PEN, TouchPhase::Move, at + vec2(15.0 * step as f32, 0.0), Some(0.3));
    }
    s.touch(PEN, TouchPhase::End, at + vec2(60.0, 0.0), Some(0.3));
    palm(&mut s, 5);
    s.app.run_steps(3);
    s.pixels()
}

#[test]
fn a_resting_hand_does_not_change_the_pens_stroke() {
    let alone = stroke_with(|_, _| {});
    let palm = |s: &Screen| s.center() + vec2(120.0, 90.0);
    let during = stroke_with(|s, step| {
        let at = palm(s) + vec2(4.0 * step as f32, 0.0);
        match step {
            1 => {
                s.touch(FINGER, TouchPhase::Start, at, None);
                s.touch(SECOND, TouchPhase::Start, at + vec2(30.0, 0.0), None);
            }
            2..=4 => {
                s.touch(FINGER, TouchPhase::Move, at, None);
                s.touch(SECOND, TouchPhase::Move, at + vec2(30.0 * step as f32, 0.0), None);
            }
            5 => {
                s.touch(FINGER, TouchPhase::End, at, None);
                s.touch(SECOND, TouchPhase::End, at, None);
            }
            _ => {}
        }
    });
    assert!(alone == during, "fingers that come down during the stroke");
    let before = stroke_with(|s, step| {
        let at = palm(s);
        match step {
            0 => s.touch(FINGER, TouchPhase::Start, at, None),
            5 => s.touch(FINGER, TouchPhase::End, at, None),
            _ => s.touch(FINGER, TouchPhase::Move, at + vec2(step as f32, 0.0), None),
        }
    });
    assert!(alone == before, "a hand that rested before the pen came down");
    // The pen lifts first and the hand after it: the next strokes are whole again.
    let mut s = Screen::new(true);
    let at = s.center();
    s.touch(FINGER, TouchPhase::Start, at + vec2(120.0, 90.0), None);
    s.drag(PEN, at, vec2(60.0, 0.0), Some(0.5));
    s.touch(FINGER, TouchPhase::End, at + vec2(120.0, 90.0), None);
    let drawn = s.revision();
    s.drag(FINGER, at, vec2(0.0, 60.0), None);
    assert_eq!(s.revision(), drawn);
    s.drag(PEN, at, vec2(0.0, 60.0), Some(0.5));
    assert_ne!(s.revision(), drawn);
}

#[test]
fn two_fingers_still_zoom_pan_and_rotate_without_drawing() {
    // Where the two fingers go from 60 points left and right of the centre.
    let gesture = |to: [Vec2; 2]| {
        let mut s = Screen::new(true);
        let (at, revision, before) = (s.center(), s.revision(), s.view());
        let from = [vec2(-60.0, 0.0), vec2(60.0, 0.0)];
        s.touch(FINGER, TouchPhase::Start, at + from[0], NO_SENSOR);
        s.touch(SECOND, TouchPhase::Start, at + from[1], NO_SENSOR);
        for step in 1..=8 {
            let t = step as f32 / 8.0;
            let mut events = Vec::new();
            for (id, from, to) in [(FINGER, from[0], to[0]), (SECOND, from[1], to[1])] {
                events.extend(s.winit.contact(id, TouchPhase::Move, at + from + (to - from) * t, NO_SENSOR));
            }
            s.frame(events);
        }
        s.touch(SECOND, TouchPhase::End, at + to[1], None);
        s.touch(FINGER, TouchPhase::End, at + to[0], None);
        s.app.run_steps(20);
        assert_eq!(s.revision(), revision, "the gesture draws nothing");
        (before, s.view())
    };
    let (before, after) = gesture([vec2(-150.0, 0.0), vec2(150.0, 0.0)]);
    assert!(after.0 > before.0 * 1.2, "spreading zooms in: {before:?} {after:?}");
    let (before, after) = gesture([vec2(-60.0, 90.0), vec2(60.0, 90.0)]);
    assert!((after.2[1] - before.2[1]).abs() > 10.0, "moving together pans: {before:?} {after:?}");
    let (before, after) = gesture([vec2(-42.0, -42.0), vec2(42.0, 42.0)]);
    assert!((after.1 - before.1).abs() > 10.0, "turning rotates: {before:?} {after:?}");
}

#[test]
fn the_mouse_the_ui_and_the_hand_tool_take_input_as_before() {
    use egui_kittest::kittest::Queryable;
    let mut s = Screen::new(true);
    let at = s.center();
    // The mouse paints, also where a finger just tapped.
    s.tap(FINGER, at, None);
    let before = s.revision();
    s.frame(vec![Event::PointerMoved(at), button(at, true)]);
    s.frame(vec![Event::PointerMoved(at + vec2(40.0, 0.0))]);
    s.frame(vec![button(at + vec2(40.0, 0.0), false)]);
    s.app.run_steps(3);
    assert_ne!(s.revision(), before);
    // A finger works a menu.
    let file = s.app.get_by_label("File").rect().center();
    s.tap(FINGER, file, None);
    assert!(s.app.query_by_label_contains("Open…").is_some(), "the finger opens the menu");
    s.tap(FINGER, file, None);
    // And the Hand tool's drag only moves the view.
    s.app.state_mut().ui.tool = Tool::Hand;
    s.app.state_mut().ui.views[0].zoom = 8.0;
    s.app.run_steps(3);
    let (before, view) = (s.revision(), s.view());
    s.drag(FINGER, at, vec2(80.0, 50.0), None);
    assert_ne!(s.view().2, view.2, "the finger pans with the Hand tool");
    assert_eq!(s.revision(), before);
}

#[test]
fn the_preference_turns_it_on_and_off() {
    let mut s = Screen::new(false);
    assert!(!photocraft_engine::prefs::Tools::default().disable_touch_drawing, "off until asked for");
    let (at, before) = (s.center(), s.revision());
    s.drag(FINGER, at, vec2(60.0, 0.0), None);
    let drawn = s.revision();
    assert_ne!(drawn, before, "off: a finger paints");
    s.app.state_mut().run("prefs.set", json!({"path": "tools.disableTouchDrawing", "value": true})).unwrap();
    s.drag(FINGER, at, vec2(0.0, 60.0), None);
    assert_eq!(s.revision(), drawn, "on: it does not");
}

/// WinTab: the pen is a mouse with samples in the tablet feed and has no touch id; only fingers are touches.
#[test]
fn a_wintab_pen_draws_and_fingers_do_not() {
    let stroke = |palm: bool| {
        let mut s = Screen::new(true);
        s.app.state_mut().services.pen_touches = Some(Box::new(Vec::new));
        let feed = s.app.state().stylus.feed.clone();
        let sample = |pressure| Some(PenSample { pressure, ..Default::default() });
        let at = s.center();
        let hand = at + vec2(120.0, 90.0);
        let before = s.revision();
        feed.set(sample(0.0));
        s.drag(FINGER, at, vec2(60.0, 0.0), NO_SENSOR);
        s.tap(FINGER, at, None);
        assert_eq!(s.revision(), before, "a hovering pen's sample is not the finger's");
        feed.set(sample(0.3));
        s.frame(vec![Event::PointerMoved(at), button(at, true)]);
        for step in 1..=4 {
            if palm {
                let phase = if step == 1 { TouchPhase::Start } else { TouchPhase::Move };
                s.touch(FINGER, phase, hand + vec2(step as f32, 0.0), None);
            }
            feed.set(sample(0.3));
            s.frame(vec![Event::PointerMoved(at + vec2(15.0 * step as f32, 0.0))]);
        }
        let end = at + vec2(60.0, 0.0);
        s.frame(vec![button(end, false)]);
        feed.set(None);
        if palm {
            s.touch(FINGER, TouchPhase::End, hand, None);
        }
        s.app.run_steps(3);
        assert_ne!(s.revision(), before, "the pen paints");
        s.pixels()
    };
    assert!(stroke(false) == stroke(true), "a resting hand does not change the stroke");
}

/// A platform that knows no pen ids (the web, Linux): a hover or a force tells the pen, as before.
#[test]
fn without_known_ids_a_forceless_contact_is_a_finger() {
    let mut s = Screen::new(true);
    s.app.state_mut().services.pen_touches = None;
    let (at, before) = (s.center(), s.revision());
    s.drag(FINGER, at, vec2(60.0, 0.0), None);
    s.tap(FINGER, at, None);
    assert_eq!(s.revision(), before);
    s.drag(PEN, at, vec2(60.0, 0.0), Some(0.6));
    assert_ne!(s.revision(), before);
}

/// A pen whose pointer events are made here, because egui-winit still follows the palm, leaves no button held.
#[test]
fn a_pen_over_a_resting_hand_always_releases_its_press() {
    let cases = [
        (true, false, None),
        (false, true, None),
        (true, true, None),
        (true, false, Some(true)),
        (false, false, Some(true)),
        (true, false, Some(false)),
        (false, false, Some(false)),
    ];
    // `hand_first`: the hand lifts before the pen, which then still moves or not.
    for (cancelled, switched_off, hand_first) in cases {
        let mut s = Screen::new(true);
        let at = s.center();
        let held = |s: &Screen| s.app.ctx.input(|input| input.pointer.primary_down());
        s.touch(FINGER, TouchPhase::Start, at + vec2(120.0, 90.0), None);
        s.touch(PEN, TouchPhase::Start, at, Some(0.5));
        s.touch(PEN, TouchPhase::Move, at + vec2(30.0, 0.0), Some(0.5));
        assert!(held(&s), "the pen presses");
        if switched_off {
            s.app.state_mut().run("prefs.set", json!({"path": "tools.disableTouchDrawing", "value": false})).unwrap();
        }
        if let Some(moves) = hand_first {
            s.touch(FINGER, TouchPhase::End, at + vec2(120.0, 90.0), None);
            if moves {
                s.touch(PEN, TouchPhase::Move, at + vec2(40.0, 0.0), Some(0.5));
            }
            assert!(held(&s), "the hand's lift is not the pen's");
        }
        s.touch(PEN, if cancelled { TouchPhase::Cancel } else { TouchPhase::End }, at + vec2(30.0, 0.0), None);
        s.app.run_steps(3);
        assert!(!held(&s), "cancelled {cancelled}, switched off {switched_off}, hand lifted first {hand_first:?}");
    }
}

/// Without known ids a pen that comes down with no force yet is told from a finger at its first force.
#[test]
fn a_pen_that_reports_its_force_late_still_paints() {
    use egui_kittest::kittest::Queryable;
    for palm in [false, true] {
        for together in [false, true] {
            let mut s = Screen::new(true);
            s.app.state_mut().services.pen_touches = None;
            let (at, before) = (s.center(), s.revision());
            if palm {
                s.touch(FINGER, TouchPhase::Start, at + vec2(120.0, 90.0), None);
            }
            let mut events = s.winit.contact(PEN, TouchPhase::Start, at, Some(0.0));
            if !together {
                s.frame(std::mem::take(&mut events));
                s.app.run_steps(2);
                assert_eq!(s.revision(), before);
            }
            events.extend(s.winit.contact(PEN, TouchPhase::Move, at + vec2(10.0, 0.0), Some(0.6)));
            s.frame(events);
            s.touch(PEN, TouchPhase::Move, at + vec2(60.0, 0.0), Some(0.6));
            s.touch(PEN, TouchPhase::End, at + vec2(60.0, 0.0), Some(0.0));
            s.app.run_steps(4);
            assert_ne!(s.revision(), before, "palm {palm}, in one frame {together}");
        }
    }
    // A button took the first press: it gets no second one, which would close the menu again.
    let mut s = Screen::new(true);
    s.app.state_mut().services.pen_touches = None;
    let file = s.app.get_by_label("File").rect().center();
    s.touch(PEN, TouchPhase::Start, file, Some(0.0));
    s.touch(PEN, TouchPhase::Move, file, Some(0.6));
    s.touch(PEN, TouchPhase::End, file, Some(0.0));
    s.app.run_steps(4);
    assert!(s.app.query_by_label_contains("Open…").is_some(), "the menu stays open");
}

/// A busy window can miss its repaint. eframe then runs the app's logic alone, after its input hook, and hands the hook
/// the same input again with the next pass (`update_logic_only`). By then the pen can be gone, or down for its next
/// stroke, which has a new id once it left the tablet's range.
#[test]
fn strokes_that_wait_for_a_late_pass_are_painted_as_ever() {
    use std::sync::{Arc, Mutex};
    const NEXT: u64 = 8;
    let strokes = |palm: bool, waits: bool, apart: f32| {
        let mut s = Screen::new(true);
        let seen: Arc<Mutex<Vec<TouchId>>> = Arc::default();
        let ids = seen.clone();
        s.app.state_mut().services.pen_touches = Some(Box::new(move || std::mem::take(&mut *ids.lock().unwrap())));
        let feed = s.app.state().stylus.feed.clone();
        let at = s.center();
        let line = |s: &mut Screen, id: u64, from: Pos2| {
            let mut events = Vec::new();
            for step in 1..=3 {
                events.extend(s.winit.contact(id, TouchPhase::Move, from + vec2(20.0 * step as f32, 0.0), Some(0.5)));
            }
            events.extend(s.winit.contact(id, TouchPhase::End, from + vec2(60.0, 0.0), Some(0.0)));
            events
        };
        let mut events = Vec::new();
        if palm {
            events.extend(s.winit.contact(FINGER, TouchPhase::Start, at + vec2(120.0, 90.0), None));
        }
        seen.lock().unwrap().push(TouchId(PEN));
        events.extend(s.winit.contact(PEN, TouchPhase::Start, at, Some(0.5)));
        events.extend(line(&mut s, PEN, at));
        if waits {
            let ctx = s.app.ctx.clone();
            let mut raw = egui::RawInput { events, ..Default::default() };
            eframe::App::raw_input_hook(s.app.state_mut(), &ctx, &mut raw);
            events = raw.events;
        }
        let next = at + vec2(0.0, apart);
        seen.lock().unwrap().push(TouchId(NEXT));
        feed.set(Some(PenSample { pressure: 0.5, ..Default::default() }));
        events.extend(s.winit.contact(NEXT, TouchPhase::Start, next, Some(0.5)));
        s.frame(events);
        s.app.run_steps(6);
        feed.set(None);
        let events = line(&mut s, NEXT, next);
        s.frame(events);
        s.app.run_steps(6);
        s.app.state().session.active().unwrap().history.past_len()
    };
    for palm in [false, true] {
        for apart in [0.0, 40.0] {
            let (late, ever) = (strokes(palm, true, apart), strokes(palm, false, apart));
            assert!(ever > 1 && late == ever, "palm {palm}, apart {apart}: {late} of {ever}");
        }
    }
}
