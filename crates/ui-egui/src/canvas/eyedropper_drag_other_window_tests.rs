//! #27171: an Eyedropper drag from one floating document window onto another takes the colour drawn there. The drag's
//! events reach the window it began in, as the OS captures the pointer, and the test answers the app's own requests
//! for a window's frame as the renderer does.

use super::*;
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
        let asked = std::mem::take(&mut self.host.borrow_mut().screenshots);
        for (id, callback) in asked {
            let size = self.host.borrow().windows.get(&id).map(|(_, rect)| rect.size()).expect("a document window's frame");
            let (w, h) = (size.x as usize, size.y as usize);
            let b = id == self.viewport(true);
            let pixels = (0..w * h).map(|i| drawn(b, i % w, i / w)).collect();
            callback.complete(Arc::new(egui::ColorImage::new([w, h], pixels)));
        }
    }
    /// The point `at` of B's window in the coordinates of A's.
    fn from_a(&self, at: Pos2) -> Pos2 {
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
            let from_a = desktop.from_a(at);
            desktop.event(false, Event::PointerMoved(from_a));
            desktop.answer_screenshots();
            desktop.event(false, Event::PointerMoved(from_a));
            near(desktop.h.state().session.tools.foreground, shown_in_b(at));
        }
        let release = desktop.from_a(last);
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
    let from_a = desktop.from_a(b);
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

/// A quick flick ends before B's frame arrives.
#[test]
fn a_release_before_the_other_windows_frame_arrives_takes_its_colour_when_it_does() {
    for changed in [false, true] {
        let mut desktop = Desktop::new();
        desktop.press_a();
        let b = desktop.at(true, [150.0, 150.0]);
        let from_a = desktop.from_a(b);
        desktop.button(false, from_a, false);
        // The tool host may hand the tool the release a pass after its move.
        desktop.steps(2);
        near(desktop.h.state().session.tools.foreground, RED);
        if changed {
            desktop.h.state_mut().run("tools.setColors", json!({"foreground": "#112233"})).unwrap();
        }
        desktop.answer_screenshots();
        desktop.steps(2);
        let expected = if changed { [17.0 / 255.0, 34.0 / 255.0, 51.0 / 255.0] } else { shown_in_b(b) };
        near(desktop.h.state().session.tools.foreground, expected);
    }
}

/// Off every window of the app (the desktop, another application) the last colour stays.
#[test]
fn a_drag_off_the_apps_windows_keeps_the_last_colour() {
    let mut desktop = Desktop::new();
    desktop.press_a();
    let outside = pos2(300.0, 2000.0);
    for _ in 0..2 {
        desktop.event(false, Event::PointerMoved(outside));
        desktop.answer_screenshots();
    }
    desktop.button(false, outside, false);
    desktop.answer_screenshots();
    desktop.steps(2);
    near(desktop.h.state().session.tools.foreground, RED);
}
