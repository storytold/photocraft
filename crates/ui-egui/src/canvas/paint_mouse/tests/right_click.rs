//! The secondary button on the canvas under the paint tools: the HUD Color Picker's gesture and the
//! Shift+right-click menus of the painting tools.

use super::*;

/// Neither the Brush Preset picker nor a canvas menu (the mode menu included) is open.
fn nothing_opened(h: &Harness<'static, Box<PhotocraftApp>>) -> bool {
    picker_at(h).is_none() && h.state().ui.canvas_tool_menu.is_none()
}

/// One pointer button event in its own frame.
fn button(h: &mut Harness<'static, Box<PhotocraftApp>>, pos: Pos2, button: PointerButton, pressed: bool) {
    h.event(egui::Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE });
    h.run_steps(1);
}

/// A pointer move by `by` from `from`, in `steps` frames; returns where it ends.
fn move_by(h: &mut Harness<'static, Box<PhotocraftApp>>, from: Pos2, by: egui::Vec2, steps: usize) -> Pos2 {
    for i in 1..=steps {
        h.event(egui::Event::PointerMoved(from + by * (i as f32 / steps as f32)));
        h.run_steps(1);
    }
    from + by
}

/// One key going down and up, each in its own frame, with `mods` held.
fn key(h: &mut Harness<'static, Box<PhotocraftApp>>, key: egui::Key, mods: Modifiers) {
    for pressed in [true, false] {
        h.event(egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: mods });
        h.run_steps(1);
    }
}

/// Escape pressed while the Shift+Alt right button is down closes the HUD Color Picker it opened;
/// the release after it paints nothing and opens no menu.
#[test]
fn escape_while_the_right_button_is_down_cancels_the_right_click() {
    let mods = Modifiers::SHIFT | Modifiers::ALT;
    let mut h = harness(None);
    let c = h.state().last_canvas_rect.center();
    h.event(egui::Event::ModifiersChanged(mods));
    h.event(egui::Event::PointerMoved(c));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: c, button: PointerButton::Secondary, pressed: true, modifiers: mods });
    h.run_steps(1);
    assert!(crate::color_hud::is_open(&h.state().ui), "the HUD opens for Shift+Alt");
    let p = move_by(&mut h, c, vec2(8.0, 0.0), 2);
    key(&mut h, egui::Key::Escape, mods);
    assert!(!crate::color_hud::is_open(&h.state().ui), "Escape closes the HUD");
    let p = move_by(&mut h, p, vec2(6.0, 4.0), 2);
    button(&mut h, p, PointerButton::Secondary, false);
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(2);
    assert!(nothing_opened(&h), "Escape cancelled the right-click");
    assert!(strokes(&h).is_empty(), "and nothing paints");
    // The next right-click is one again.
    mode_right_click(&mut h, Modifiers::NONE);
    assert!(!nothing_opened(&h), "the next right-click opens its menu");
}

/// The Shift+Alt+right HUD Color Picker opens with the current colour under the pointer. A press
/// that opened it is the HUD's gesture: released after a small move, on the HUD or just off it
/// on the canvas, it closes the HUD and opens neither the Brush Preset picker nor a canvas menu.
#[test]
fn a_hud_color_picker_press_moved_a_few_pixels_opens_no_menu() {
    let shift_alt = Modifiers::SHIFT | Modifiers::ALT;
    // The harness paints in blue, the HUD square's top-right corner: up is off the HUD, down
    // and left is on it.
    for by in [vec2(0.0, -10.0), vec2(-10.0, 10.0)] {
        let mut h = harness(None);
        let c = h.state().last_canvas_rect.center();
        h.event(egui::Event::ModifiersChanged(shift_alt));
        h.event(egui::Event::PointerMoved(c));
        h.run_steps(1);
        h.event(egui::Event::PointerButton { pos: c, button: PointerButton::Secondary, pressed: true, modifiers: shift_alt });
        h.run_steps(2);
        assert!(crate::color_hud::is_open(&h.state().ui), "{by:?}: the HUD opens");
        let p = move_by(&mut h, c, by, 2);
        h.event(egui::Event::PointerButton { pos: p, button: PointerButton::Secondary, pressed: false, modifiers: shift_alt });
        h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
        h.run_steps(2);
        assert!(!crate::color_hud::is_open(&h.state().ui), "{by:?}: the release closes the HUD");
        assert!(nothing_opened(&h), "{by:?}: and opens no menu");
        assert!(strokes(&h).is_empty(), "{by:?}");
    }
}

/// A plain right-click on the canvas while the Brush Preset picker is open closes it, and does not open it again at
/// the new point (#23076). The right-click after that opens it.
#[test]
fn a_right_click_on_the_canvas_closes_an_open_brush_picker() {
    let mut h = harness(None);
    let canvas = h.state().last_canvas_rect;
    let right_click = |h: &mut Harness<'static, Box<PhotocraftApp>>, p: Pos2| {
        h.event(egui::Event::PointerMoved(p));
        h.run_steps(1);
        button(h, p, PointerButton::Secondary, true);
        button(h, p, PointerButton::Secondary, false);
        h.run_steps(2);
    };
    // The picker hangs from the point it opens at; the second click is on the canvas, above and left of it.
    // Document point (40, 40), on the image near its top-left corner: a right-click off the image opens the pasteboard
    // menu instead.
    let view = h.state().ui.views[0].clone();
    let first = canvas.center();
    let second = first + vec2(40.0 - view.center[0], 40.0 - view.center[1]) * view.zoom;
    right_click(&mut h, first);
    assert!(picker_at(&h).is_some(), "a right-click opens the picker");
    right_click(&mut h, second);
    assert!(nothing_opened(&h), "a right-click while it is open closes it and opens nothing: {:?}", picker_at(&h));
    right_click(&mut h, second);
    assert!(picker_at(&h).is_some(), "the next right-click opens it again");
}

/// A pen tap made with the barrel button held is a right-click on the canvas (#19098): Windows Ink gives the app a
/// left press for it, and the platform's barrel reading (`Services::pen_barrel`) turns it into a right one before egui
/// sees it, so the Brush Preset picker opens and nothing paints. Without the button the same tap paints.
#[test]
fn a_pen_tap_with_the_barrel_button_held_opens_the_brush_picker() {
    let held = std::rc::Rc::new(std::cell::Cell::new(false));
    let mut h = harness(None);
    let read = held.clone();
    let mut was_held = false;
    h.state_mut().services.pen_barrel = Some(Box::new(move || {
        let now = read.get();
        let pressed = now && !was_held;
        was_held = now;
        crate::pen_barrel::BarrelInput { held: now, pressed, clicked: false, tipless: false }
    }));
    let c = h.state().last_canvas_rect.center();
    h.event(egui::Event::PointerMoved(c));
    h.run_steps(1);
    held.set(true);
    button(&mut h, c, PointerButton::Primary, true);
    button(&mut h, c, PointerButton::Primary, false);
    held.set(false);
    h.run_steps(2);
    assert!(picker_at(&h).is_some(), "the barrel tap opens the Brush Preset picker");
    assert!(strokes(&h).is_empty(), "and paints nothing");
    // Close the picker, then the same tap without the button paints.
    key(&mut h, egui::Key::Escape, Modifiers::NONE);
    assert!(picker_at(&h).is_none(), "Escape closes the picker");
    button(&mut h, c, PointerButton::Primary, true);
    button(&mut h, c, PointerButton::Primary, false);
    h.run_steps(2);
    assert!(picker_at(&h).is_none(), "a plain tap opens no picker");
    assert!(!strokes(&h).is_empty(), "a plain tap paints");
}

/// Alt with the pen's barrel button pressed in the air (a driver's Right Click: a contact the tip never pressed) and
/// dragged right resizes the brush as Alt+right-drag with a mouse does (#24831); without Alt the same press in the
/// air stays a click and the brush keeps its size.
#[test]
fn alt_and_the_barrel_button_dragged_in_the_air_resize_the_brush() {
    for (mods, resizes) in [(Modifiers::ALT, true), (Modifiers::NONE, false)] {
        let held = std::rc::Rc::new(std::cell::Cell::new(false));
        let mut h = harness(None);
        let read = held.clone();
        let mut was_held = false;
        h.state_mut().services.pen_barrel = Some(Box::new(move || {
            let now = read.get();
            let pressed = now && !was_held;
            was_held = now;
            crate::pen_barrel::BarrelInput { held: now, pressed, clicked: false, tipless: now }
        }));
        let before = h.state().session.tools.brush.size;
        let c = h.state().last_canvas_rect.center();
        h.event(egui::Event::ModifiersChanged(mods));
        h.event(egui::Event::PointerMoved(c));
        h.run_steps(1);
        held.set(true);
        h.event(egui::Event::PointerButton { pos: c, button: PointerButton::Primary, pressed: true, modifiers: mods });
        h.run_steps(1);
        let p = move_by(&mut h, c, vec2(80.0, 0.0), 8);
        h.event(egui::Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: false, modifiers: mods });
        h.run_steps(1);
        held.set(false);
        h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
        h.run_steps(2);
        let after = h.state().session.tools.brush.size;
        assert_eq!(after > before, resizes, "{mods:?}: size {before} -> {after}");
        assert!(strokes(&h).is_empty(), "{mods:?}: nothing paints");
    }
}

/// On Windows a pen contact is a touch, and the system reports no mouse button held for it: Alt with the barrel button
/// pressed (in the air or with the tip down) and dragged over several frames still resizes the brush (#25086). A right
/// press made of the contact would be let go by the runtime's missed-release check on the first frame without a
/// button event, before any move arrived.
#[test]
fn alt_and_the_barrel_button_dragged_over_frames_resize_the_brush_where_the_system_holds_no_button() {
    use craft::window::system::{FakeSystem, HeldButtons};
    /// `events` in one frame, as the platform batches a pen contact's touch event with the pointer event it makes.
    fn frame(h: &mut Harness<'static, Box<PhotocraftApp>>, events: Vec<egui::Event>) {
        h.input_mut().events.extend(events);
        h.step();
    }
    for tipless in [true, false] {
        let system = std::sync::Arc::new(FakeSystem::new());
        system.set_buttons_held(Some(HeldButtons::NONE));
        let held = std::rc::Rc::new(std::cell::Cell::new(false));
        let mut h = harness_on(None, Some(system));
        let read = held.clone();
        let mut was_held = false;
        h.state_mut().services.pen_barrel = Some(Box::new(move || {
            let now = read.get();
            let pressed = now && !was_held;
            was_held = now;
            crate::pen_barrel::BarrelInput { held: now, pressed, clicked: false, tipless: tipless && now }
        }));
        let before = h.state().session.tools.brush.size;
        let c = h.state().last_canvas_rect.center();
        let touch = |phase, pos| egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(7), phase, pos, force: None };
        frame(&mut h, vec![egui::Event::ModifiersChanged(Modifiers::ALT), egui::Event::PointerMoved(c)]);
        held.set(true);
        frame(
            &mut h,
            vec![
                touch(egui::TouchPhase::Start, c),
                egui::Event::PointerButton { pos: c, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::ALT },
            ],
        );
        // A frame or two pass before the pen's first move.
        frame(&mut h, vec![]);
        frame(&mut h, vec![]);
        let mut p = c;
        for _ in 0..8 {
            p += vec2(10.0, 0.0);
            frame(&mut h, vec![touch(egui::TouchPhase::Move, p), egui::Event::PointerMoved(p)]);
        }
        let during = h.state().session.tools.brush.size;
        frame(
            &mut h,
            vec![
                touch(egui::TouchPhase::End, p),
                egui::Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::ALT },
            ],
        );
        held.set(false);
        frame(&mut h, vec![egui::Event::ModifiersChanged(Modifiers::NONE)]);
        h.run_steps(2);
        let after = h.state().session.tools.brush.size;
        assert!(during > before && after > before, "tipless {tipless}: size {before} -> {during} -> {after}");
        assert!(strokes(&h).is_empty(), "tipless {tipless}: nothing paints");
        assert!(nothing_opened(&h), "tipless {tipless}: no menu opens");
    }
}

/// Without Alt, a tip-down barrel drag across frames still completes (for example Right-click Erases) where Windows
/// reports no mouse button held for a pen contact (#35021).
#[test]
fn the_barrel_button_dragged_without_alt_erases_across_frames_where_the_system_holds_no_button() {
    use craft::window::system::{FakeSystem, HeldButtons};
    fn frame(h: &mut Harness<'static, Box<PhotocraftApp>>, events: Vec<egui::Event>) {
        h.input_mut().events.extend(events);
        h.step();
    }
    let system = std::sync::Arc::new(FakeSystem::new());
    system.set_buttons_held(Some(HeldButtons::NONE));
    let held = std::rc::Rc::new(std::cell::Cell::new(false));
    let mut h = harness_on(Some("erase"), Some(system));
    let read = held.clone();
    let mut was_held = false;
    h.state_mut().services.pen_barrel = Some(Box::new(move || {
        let now = read.get();
        let pressed = now && !was_held;
        was_held = now;
        crate::pen_barrel::BarrelInput { held: now, pressed, clicked: false, tipless: false }
    }));
    // Fill the active layer first, then erase across it with the side button.
    h.state_mut().run("edit.fill", json!({"color": "#0000ff"})).unwrap();
    h.run_steps(2);
    let c = h.state().last_canvas_rect.center();
    let start = c - vec2(80.0, 0.0);
    let end = c + vec2(80.0, 0.0);
    assert!(alpha_at(&h, end) > 0.9, "layer starts filled at end");

    let touch = |phase, pos| egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(9), phase, pos, force: None };
    frame(&mut h, vec![egui::Event::PointerMoved(start)]);
    held.set(true);
    frame(
        &mut h,
        vec![
            touch(egui::TouchPhase::Start, start),
            egui::Event::PointerButton { pos: start, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE },
        ],
    );
    // Frames with no button event before the pen's moves arrive must not release the side-button drag.
    frame(&mut h, vec![]);
    frame(&mut h, vec![]);
    let mut p = start;
    for _ in 0..8 {
        p += vec2(20.0, 0.0);
        frame(&mut h, vec![touch(egui::TouchPhase::Move, p), egui::Event::PointerMoved(p)]);
    }
    frame(
        &mut h,
        vec![
            touch(egui::TouchPhase::End, p),
            egui::Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE },
        ],
    );
    held.set(false);
    h.run_steps(2);
    assert!(alpha_at(&h, start) < 0.05, "erased at the start: {}", alpha_at(&h, start));
    assert!(alpha_at(&h, c) < 0.05, "erased at the middle: {}", alpha_at(&h, c));
    assert!(alpha_at(&h, c + vec2(20.0, 0.0)) < 0.05, "erased past the middle: {}", alpha_at(&h, c + vec2(20.0, 0.0)));
    let strokes = strokes(&h);
    assert_eq!(strokes.len(), 1, "one erase stroke");
    assert_eq!(strokes[0]["erase"].as_bool(), Some(true), "committed as erase");
    let points = strokes[0]["points"].as_array().expect("stroke points");
    let first_x = points.first().unwrap()[0].as_f64().unwrap();
    let last_x = points.last().unwrap()[0].as_f64().unwrap();
    assert!(last_x - first_x >= 159.0, "stroke spanned the whole 160 px drag: {first_x} -> {last_x}");
    assert!(alpha_at(&h, end) >= 0.0, "end point reachable");
    assert!(nothing_opened(&h), "erasing opens no menu or picker");
}
