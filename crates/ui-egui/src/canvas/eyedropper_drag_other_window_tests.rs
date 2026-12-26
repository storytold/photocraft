//! #27171: an Eyedropper drag from one floating document window onto another takes the colour drawn there. The drag's
//! events reach the window it began in, as the OS captures the pointer, and the test answers the app's own requests
//! for a window's frame as the renderer does.

use super::super::close_window;
use super::*;
use photocraft_engine::color_cmds::ColorExt;
use std::sync::Arc;

const RED: [f32; 3] = [220.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0];

/// The colour the stand-in frame of a window shows at its pixel (`x`, `y`): every pixel near another differs, and the
/// blue channel tells the two document windows apart.
fn drawn(b: bool, x: usize, y: usize) -> egui::Color32 {
    egui::Color32::from_rgb((x % 251) as u8, (y % 241) as u8, if b { 200 } else { 90 })
}

impl Desktop {
    /// Answers every frame the app asked for, as the renderer would after the pass.
    fn answer_screenshots(&mut self) {
        self.answer_screenshots_with(drawn);
    }
    /// [`Self::answer_screenshots`] with `pixel` giving each window's colours, told whether the window is B's.
    fn answer_screenshots_with(&mut self, pixel: impl Fn(bool, usize, usize) -> egui::Color32) {
        let asked = std::mem::take(&mut self.host.borrow_mut().screenshots);
        for (id, callback) in asked {
            let info = self.host.borrow().infos()[&id].clone();
            let size = info.inner_rect.unwrap().size() * info.native_pixels_per_point.unwrap();
            let (w, h) = (size.x as usize, size.y as usize);
            let b = id == self.viewport(true);
            let pixels = (0..w * h).map(|i| pixel(b, i % w, i / w)).collect();
            callback.complete(Arc::new(egui::ColorImage::new([w, h], pixels)));
        }
    }
    /// The point `at` of B's window in the coordinates of A's.
    fn in_a(&self, at: Pos2) -> Pos2 {
        let origin = |b| self.host.borrow().windows[&self.viewport(b)].1.min;
        at + (origin(true) - origin(false))
    }
    fn button(&mut self, b: bool, pos: Pos2, pressed: bool) {
        self.event(b, Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    }
    /// Presses on A's red, as the OS does: the press focuses A's window.
    fn press_a(&mut self) {
        let a = self.at(false, [250.0, 200.0]);
        self.event(false, Event::PointerMoved(a));
        let viewport = self.viewport(false);
        self.host.borrow_mut().focused = Some(viewport);
        self.button(false, a, true);
        near(self.h.state().session.tools.foreground, RED);
    }
}

fn shown_in_b(at: Pos2) -> [f32; 3] {
    let c = drawn(true, at.x as usize, at.y as usize);
    [c.r(), c.g(), c.b()].map(|v| f32::from(v) / 255.0)
}

#[test]
fn a_drag_onto_another_floating_window_takes_the_colour_drawn_there_for_every_sample_option() {
    let mut desktop = Desktop::new();
    let before = saved(desktop.h.state());
    for source in SampleSource::ALL {
        let options = &mut desktop.h.state_mut().ui.tool_options.eyedropper;
        options.source = source;
        options.size = SampleSize::ALL[SampleSize::ALL.len() - 1];
        // The last drag scrolled A.
        desktop.h.state_mut().ui.views[0].center = [400.0, 300.0];
        desktop.steps(2);
        // A press averages a large box: only the drag's end matters here.
        let a = desktop.at(false, [250.0, 200.0]);
        let viewport = desktop.viewport(false);
        desktop.host.borrow_mut().focused = Some(viewport);
        desktop.event(false, Event::PointerMoved(a));
        desktop.button(false, a, true);
        let (first, last) = (desktop.at(true, [150.0, 100.0]), desktop.at(true, [180.0, 170.0]));
        for at in [first, last] {
            let from_a = desktop.in_a(at);
            desktop.event(false, Event::PointerMoved(from_a));
            desktop.answer_screenshots();
            desktop.event(false, Event::PointerMoved(from_a));
            near(desktop.h.state().session.tools.foreground, shown_in_b(at));
        }
        let release = desktop.in_a(last);
        desktop.button(false, release, false);
        desktop.steps(2);
        near(desktop.h.state().session.tools.foreground, shown_in_b(last));
        assert_eq!(desktop.h.state().session.active_index(), Some(0), "{source:?}: A stays active");
        assert_eq!(saved(desktop.h.state()), before, "{source:?}: no History state in either document");
    }
}

/// A's image can reach past its window, where B covers it: neither that hidden pixel nor A's frame is taken while B's
/// frame is on its way.
#[test]
fn a_drag_over_another_window_never_takes_the_document_it_covers() {
    let mut desktop = Desktop::new();
    desktop.h.state_mut().ui.views[0].zoom = 4.0;
    desktop.h.state_mut().ui.views[0].center = [250.0, 200.0];
    desktop.steps(2);
    desktop.press_a();
    let b = desktop.at(true, [150.0, 150.0]);
    let from_a = desktop.in_a(b);
    let host = CanvasHost { idx: 0, window: Some(desktop.a), view: 0 };
    let under = ToolHost::shown_space(&desktop.h.ctx, host.canvas_id()).unwrap().view.to_doc(from_a);
    assert!((0.0..800.0).contains(&under.x) && (0.0..600.0).contains(&under.y), "A's image lies under the pointer: {under:?}");
    desktop.event(false, Event::PointerMoved(from_a));
    near(desktop.h.state().session.tools.foreground, RED);
    desktop.answer_screenshots();
    desktop.event(false, Event::PointerMoved(from_a));
    near(desktop.h.state().session.tools.foreground, shown_in_b(b));
    desktop.button(false, from_a, false);
    near(desktop.h.state().session.tools.foreground, shown_in_b(b));
}

/// A window's picture holds the monitor's values. On a Display P3 screen a drag takes the sRGB colour they stand for,
/// whether Color Settings names the profile or only the sampled window's own display has it.
#[test]
fn a_drag_on_a_display_p3_screen_takes_the_colour_in_srgb() {
    use photocraft_engine::display_color::Display;
    // sRGB (200, 100, 60) as Display P3 shows it.
    let in_p3 = |_, _, _| egui::Color32::from_rgb(187, 105, 69);
    let srgb = [200.0 / 255.0, 100.0 / 255.0, 60.0 / 255.0];
    let profile = |name| Some(photocraft_engine::color_cmds::resolve_profile(name, None, None).unwrap().to_bytes());
    let display = |id, x, width, name| Display { id, name: String::new(), frame: [x, 0.0, width, 900.0], profile_name: None, icc: profile(name) };
    for (own_display, quick) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut desktop = Desktop::new();
        let color = desktop.h.state_mut().session.color_mut();
        if own_display {
            // The main window is on the sRGB display, B on the other one.
            color.set_displays(Ok(vec![display(1, 0.0, 750.0, "srgb"), display(2, 750.0, 750.0, "display-p3")]));
        } else {
            color.settings.monitor_profile = "display-p3".into();
        }
        desktop.steps(4);
        desktop.press_a();
        let from_a = desktop.in_a(desktop.at(true, [150.0, 150.0]));
        desktop.event(false, Event::PointerMoved(from_a));
        if !quick {
            desktop.answer_screenshots_with(in_p3);
            desktop.event(false, Event::PointerMoved(from_a));
            near(desktop.h.state().session.tools.foreground, srgb);
        }
        desktop.button(false, from_a, false);
        desktop.answer_screenshots_with(in_p3);
        desktop.steps(2);
        near(desktop.h.state().session.tools.foreground, srgb);
    }
}

/// A quick flick ends before B's frame arrives, or just as it does. A's view fits its window, so the release scrolls
/// nothing.
#[test]
fn a_quick_release_takes_the_other_windows_colour_once_its_frame_arrives() {
    for (frame_first, changed) in [(true, false), (false, false), (false, true)] {
        let mut desktop = Desktop::new();
        desktop.h.state_mut().ui.views[0].zoom = 0.5;
        desktop.steps(2);
        desktop.press_a();
        let b = desktop.at(true, [150.0, 150.0]);
        let from_a = desktop.in_a(b);
        desktop.event(false, Event::PointerMoved(from_a));
        if frame_first {
            desktop.answer_screenshots();
        }
        desktop.button(false, from_a, false);
        if !frame_first {
            desktop.steps(2);
            near(desktop.h.state().session.tools.foreground, RED);
        }
        if changed {
            desktop.h.state_mut().run("tools.setColors", json!({"foreground": "#112233"})).unwrap();
        }
        desktop.answer_screenshots();
        desktop.steps(2);
        let expected = if changed { [17.0 / 255.0, 34.0 / 255.0, 51.0 / 255.0] } else { shown_in_b(b) };
        near(desktop.h.state().session.tools.foreground, expected);
    }
}

/// With Alt the other window's colour goes to the background (#28261), during the drag and also when the release comes
/// before B's frame; a background changed meanwhile stays.
#[test]
fn an_alt_drag_onto_another_window_puts_its_colour_in_the_background() {
    for (quick, changed) in [(false, false), (true, false), (true, true)] {
        let mut desktop = Desktop::new();
        desktop.h.state_mut().ui.views[0].zoom = 0.5;
        desktop.steps(2);
        let foreground = desktop.h.state().session.tools.foreground;
        let a = desktop.at(false, [250.0, 200.0]);
        desktop.event(false, Event::PointerMoved(a));
        let viewport = desktop.viewport(false);
        desktop.host.borrow_mut().focused = Some(viewport);
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::ALT };
        desktop.event(false, button(a, true));
        near(desktop.h.state().session.tools.background, RED);
        let b = desktop.at(true, [150.0, 150.0]);
        let from_a = desktop.in_a(b);
        desktop.event(false, Event::PointerMoved(from_a));
        if !quick {
            desktop.answer_screenshots();
            desktop.event(false, Event::PointerMoved(from_a));
            near(desktop.h.state().session.tools.background, shown_in_b(b));
        }
        desktop.event(false, button(from_a, false));
        // The tool gets the release a pass later: without these passes B's frame would be there first.
        desktop.steps(2);
        if changed {
            desktop.h.state_mut().run("tools.setColors", json!({"background": "#112233"})).unwrap();
        }
        desktop.answer_screenshots();
        desktop.steps(2);
        let expected = if changed { [17.0 / 255.0, 34.0 / 255.0, 51.0 / 255.0] } else { shown_in_b(b) };
        near(desktop.h.state().session.tools.background, expected);
        assert_eq!(desktop.h.state().session.tools.foreground, foreground, "the foreground stays");
    }
}

/// A colour waiting for B's frame belongs to the swatch it was released for: with Quick Mask on by the time the frame
/// arrives, or the colour model the swatch was picked as changed, the same RGBA is another swatch and stays as it is.
#[test]
fn a_waiting_colour_leaves_a_swatch_of_another_bank_or_model_alone() {
    for quick_mask in [false, true] {
        let mut desktop = Desktop::new();
        desktop.h.state_mut().ui.views[0].zoom = 0.5;
        desktop.steps(2);
        let a = desktop.at(false, [250.0, 200.0]);
        desktop.event(false, Event::PointerMoved(a));
        let viewport = desktop.viewport(false);
        desktop.host.borrow_mut().focused = Some(viewport);
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::ALT };
        desktop.event(false, button(a, true));
        let b = desktop.at(true, [150.0, 150.0]);
        let from_a = desktop.in_a(b);
        desktop.event(false, Event::PointerMoved(from_a));
        desktop.event(false, button(from_a, false));
        desktop.steps(2);
        let background = desktop.h.state().session.tools.background;
        if quick_mask {
            desktop.h.state_mut().run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
        } else {
            let [r, g, b, _] = background;
            desktop.h.state_mut().run("tools.setColors", json!({"background": [r, g, b, 1.0], "backgroundHsb": [0.0, 0.0, 50.0]})).unwrap();
        }
        let swatches = |desktop: &Desktop| {
            let tools = &desktop.h.state().session.tools;
            (tools.foreground, tools.background, tools.model_roles)
        };
        let kept = swatches(&desktop);
        desktop.answer_screenshots();
        desktop.steps(2);
        assert_eq!(swatches(&desktop), kept, "the waiting colour is dropped (Quick Mask {quick_mask})");
    }
}

/// In Quick Mask, targeting a layer mask swaps only the pair put aside: the waiting colour still lands.
#[test]
fn a_waiting_colour_lands_in_quick_mask_after_a_layer_mask_is_targeted() {
    let mut desktop = Desktop::new();
    desktop.h.state_mut().ui.views[0].zoom = 0.5;
    let app = desktop.h.state_mut();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    app.ui.mask_target = false;
    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    desktop.steps(2);
    let a = desktop.at(false, [250.0, 200.0]);
    desktop.event(false, Event::PointerMoved(a));
    let viewport = desktop.viewport(false);
    desktop.host.borrow_mut().focused = Some(viewport);
    desktop.button(false, a, true);
    let b = desktop.at(true, [150.0, 150.0]);
    let from_a = desktop.in_a(b);
    desktop.event(false, Event::PointerMoved(from_a));
    desktop.button(false, from_a, false);
    desktop.steps(2);
    let waiting = desktop.h.state().session.tools.foreground;
    assert!(!desktop.h.state().session.tools.mask_swatches_active());
    desktop.h.state_mut().run("channel.target", json!({"channel": "mask"})).unwrap();
    desktop.answer_screenshots();
    desktop.steps(2);
    let tools = &desktop.h.state().session.tools;
    assert!(tools.quick_mask_on && tools.mask_swatches_active(), "the layer mask is still targeted");
    // Quick Mask keeps greys: B's is not A's.
    assert_ne!(tools.foreground, waiting, "B's colour landed");
}

/// A quick release over the drag's own scroll bar comes before any frame of its window: the colour lands once it arrives.
#[test]
fn a_quick_release_outside_the_image_area_takes_the_colour_once_the_frame_arrives() {
    for modifiers in [Modifiers::NONE, Modifiers::ALT] {
        let mut desktop = Desktop::new();
        desktop.h.state_mut().ui.views[0].zoom = 0.5;
        desktop.steps(2);
        let a = desktop.at(false, [250.0, 200.0]);
        desktop.event(false, Event::PointerMoved(a));
        let viewport = desktop.viewport(false);
        desktop.host.borrow_mut().focused = Some(viewport);
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers };
        desktop.event(false, button(a, true));
        let host = CanvasHost { idx: 0, window: Some(desktop.a), view: 0 };
        let rect = ToolHost::shown_space(&desktop.h.ctx, host.canvas_id()).unwrap().view.rect;
        let bar = pos2(rect.center().x, rect.max.y + 4.0);
        desktop.event(false, button(bar, false));
        // The tool gets the release a pass later: without these passes the frame would be there first.
        desktop.steps(2);
        let swatch = |desktop: &Desktop| {
            let tools = &desktop.h.state().session.tools;
            if modifiers.alt { tools.background } else { tools.foreground }
        };
        near(swatch(&desktop), RED);
        desktop.answer_screenshots();
        desktop.steps(2);
        let shown = drawn(false, bar.x as usize, bar.y as usize);
        near(swatch(&desktop), [shown.r(), shown.g(), shown.b()].map(|v| f32::from(v) / 255.0));
    }
}

/// Windows on displays of different scales report their places in different units: B's place in its own points lies
/// inside A's rect here, but off A on the desktop. On a Mac both report the desktop's points.
#[test]
fn a_drag_finds_a_window_on_a_display_of_another_scale() {
    for mac in [false, true] {
        let mut desktop = Desktop::new();
        let os = if mac { craft::host::target::Os::Mac } else { craft::host::target::Os::Linux };
        craft::ui::testing::windows::set_os(&desktop.h.ctx, os);
        let place = if mac { pos2(760.0, 80.0) } else { pos2(400.0, 80.0) };
        desktop.host.borrow_mut().b_display = Some((place, 2.0));
        desktop.steps(4);
        desktop.press_a();
        let b = desktop.at(true, [150.0, 150.0]);
        let to_desktop = if mac { 1.0 } else { 2.0 };
        let from_a = ((place + b.to_vec2()).to_vec2() * to_desktop - vec2(80.0, 80.0)).to_pos2();
        for _ in 0..2 {
            desktop.event(false, Event::PointerMoved(from_a));
            desktop.answer_screenshots();
        }
        desktop.button(false, from_a, false);
        desktop.steps(2);
        near(desktop.h.state().session.tools.foreground, shown_in_b((b.to_vec2() * 2.0).to_pos2()));
    }
}

/// Windows that lie over one another on displays of different scales report rects in different units, so one window's
/// rect can miss the point another window is asked about. The drag's own window keeps the focus while the button is
/// down, so where it lies over B it is the one in front: the pointer reads A, not B.
#[test]
fn a_drag_over_a_window_of_another_scale_under_its_own_window_reads_its_own_document() {
    let mut desktop = Desktop::new();
    // B is drawn at half scale: it covers 450..775 by 40..290 pixels, A 80..730 by 80..580.
    desktop.host.borrow_mut().b_display = Some((pos2(900.0, 80.0), 0.5));
    desktop.steps(4);
    desktop.press_a();
    let from_a = pos2(520.0, 70.0);
    for _ in 0..3 {
        desktop.event(false, Event::PointerMoved(from_a));
        desktop.answer_screenshots();
    }
    // B shows its picture's colour, with blue 200, there; A's white background is what the pointer is over.
    near(desktop.h.state().session.tools.foreground, [1.0, 1.0, 1.0]);
}

/// On a Mac every window's points are the desktop's, so a drag over A's own scroll bar does not find a window at the
/// pointer's doubled place, where a window on a display of another scale lies.
#[test]
fn a_drag_over_a_scroll_bar_with_another_display_scale_reads_its_own_window() {
    let mut desktop = Desktop::new();
    craft::ui::testing::windows::set_os(&desktop.h.ctx, craft::host::target::Os::Mac);
    let host = CanvasHost { idx: 0, window: Some(desktop.a), view: 0 };
    let rect = ToolHost::shown_space(&desktop.h.ctx, host.canvas_id()).unwrap().view.rect;
    let bar = pos2(rect.center().x, rect.max.y + 4.0);
    let doubled = (pos2(80.0, 80.0) + bar.to_vec2()).to_vec2() * 2.0;
    desktop.host.borrow_mut().b_display = Some(((doubled - vec2(100.0, 100.0)).to_pos2(), 2.0));
    desktop.steps(4);
    desktop.press_a();
    for _ in 0..3 {
        desktop.event(false, Event::PointerMoved(bar));
        desktop.answer_screenshots();
    }
    // The bar lies over A's image, whose white background is not B's picture.
    near(desktop.h.state().session.tools.foreground, [1.0, 1.0, 1.0]);
}

/// A document window stays in front of the main window: over a docked document's image it is what the pointer shows.
#[test]
fn a_drag_from_a_docked_document_takes_the_window_floating_over_its_image() {
    let mut desktop = Desktop::new();
    let (a, a_window) = (desktop.a, desktop.viewport(false));
    close_window(desktop.h.state_mut(), a);
    {
        let mut host = desktop.host.borrow_mut();
        host.windows.remove(&a_window);
        host.b_display = Some((pos2(500.0, 250.0), 1.0));
        host.focused = None;
    }
    desktop.steps(6);
    desktop.h.state_mut().ui.views[0].center = [400.0, 300.0];
    desktop.steps(2);
    let host = CanvasHost { idx: 0, window: None, view: 0 };
    let view = ToolHost::shown_space(&desktop.h.ctx, host.canvas_id()).expect("A is docked").view;
    let press = view.to_screen(Point::new(110.0, 110.0));
    let b = pos2(60.0, 250.0);
    let over = b + vec2(500.0, 250.0);
    let under = view.to_doc(over);
    assert!(view.rect.contains(over) && (0.0..800.0).contains(&under.x) && (0.0..600.0).contains(&under.y), "B covers A's image: {under:?}");
    let mut root = |event: Event| {
        desktop.h.input_mut().events.push(event);
        desktop.steps(1);
        desktop.answer_screenshots();
        desktop.h.state().session.tools.foreground
    };
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    root(Event::PointerMoved(press));
    near(root(button(press, true)), RED);
    near(root(Event::PointerMoved(over)), RED);
    near(root(Event::PointerMoved(over)), shown_in_b(b));
    root(button(over, false));
    near(root(Event::PointerMoved(over)), shown_in_b(b));
}

/// Off the floating windows the last colour stays: off every window of the app (the desktop, another application), and
/// over the main window, which another application's window can cover.
#[test]
fn a_drag_off_the_floating_windows_keeps_the_last_colour() {
    for outside in [pos2(300.0, 2000.0), pos2(300.0, 700.0)] {
        let mut desktop = Desktop::new();
        desktop.press_a();
        for _ in 0..2 {
            desktop.event(false, Event::PointerMoved(outside));
            desktop.answer_screenshots();
        }
        desktop.button(false, outside, false);
        desktop.answer_screenshots();
        desktop.steps(2);
        near(desktop.h.state().session.tools.foreground, RED);
    }
}
