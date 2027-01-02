//! #17570: with a painting tool that takes Shift+Alt+click for a colour sampler, Shift+Alt over an
//! existing sampler shows the Color Sampler tool's delete (scissors) cursor, and a click or a drag
//! that starts there deletes that sampler, as the Color Sampler tool's Alt+click does: nothing is
//! painted and the foreground stays. Off every sampler the click still adds one (#11890).

use craft::behavior::{Cursor, CursorBadge, CursorIcon, PaintedCursor};
use egui::Modifiers;
use serde_json::json;

use super::other_precise_cursor_tests::{canvas, other_cursor, pointer_at};
use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

const SHIFT_ALT: Modifiers = Modifiers { alt: true, ctrl: false, shift: true, mac_cmd: false, command: false };

fn samplers(app: &PhotocraftApp) -> Vec<[f64; 2]> {
    app.session.active().unwrap().color_samplers.clone()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn gesture(app: &mut PhotocraftApp, points: &[(f64, f64)], mods: Modifiers) {
    let Some((&(x, y), rest)) = points.split_first() else { return };
    tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, mods);
    for &(x, y) in rest {
        tool_event(app, ToolEvent::Move { x, y, pressure: 1.0 }, mods);
    }
    let &(x, y) = points.last().unwrap();
    tool_event(app, ToolEvent::Up { x, y }, mods);
}

#[test]
fn shift_alt_deletes_the_sampler_under_the_press_and_adds_one_elsewhere() {
    let mut app = canvas(Tool::Brush);
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#0000ff"})).unwrap();
    for (x, y) in [(40, 40), (120, 80), (300, 200)] {
        app.run("view.colorSamplers.add", json!({"x": x, "y": y})).unwrap();
    }
    let document = app.session.active().unwrap().doc.clone();
    let (mut left, mut history) = (samplers(&app), steps(&app));
    let foreground = app.session.tools.foreground;
    // A click just off sampler #2's pixel, within the Color Sampler tool's reach, with its jitter; then a drag from #3.
    // The click with the Gradient, which offers its own Alt tool for a colour stop first.
    for (tool, points) in [(Tool::Gradient, &[(121.0, 80.5), (121.3, 80.7)][..]), (Tool::Brush, &[(300.0, 200.0), (280.0, 180.0), (200.0, 100.0)][..])] {
        app.ui.tool = tool;
        gesture(&mut app, points, SHIFT_ALT);
        left.remove(1);
        history += 1;
        assert_eq!((samplers(&app), steps(&app)), (left.clone(), history), "{tool:?}: that sampler deleted, in one step");
        assert_eq!(app.session.tools.foreground, foreground, "{tool:?}: the foreground stays");
    }
    gesture(&mut app, &[(200.5, 150.5)], SHIFT_ALT);
    assert_eq!(samplers(&app).len(), 2, "off every sampler the click adds one");
    assert_eq!(app.session.active().unwrap().doc.as_ref(), document.as_ref(), "nothing painted");

    gesture(&mut app, &[(40.0, 40.0)], Modifiers::ALT);
    assert_eq!(samplers(&app).len(), 2, "Alt alone deletes none");
    assert_eq!(app.session.tools.foreground[..3], [1.0, 0.0, 0.0], "and samples the red under the pointer");
}

/// Also with Precise Other Cursors (#28263): the target must not hide that a click deletes the sampler.
#[test]
fn shift_alt_over_a_sampler_shows_the_scissors() {
    let scissors = Cursor::from(PaintedCursor::badged(CursorIcon::Default, CursorBadge::Scissors));
    let mut app = canvas(Tool::Pencil);
    app.run("view.colorSamplers.add", json!({"x": 100, "y": 150})).unwrap();
    for other in ["standard", "precise"] {
        other_cursor(&mut app, other);
        assert_eq!(pointer_at(&mut app, 100.0, SHIFT_ALT), scissors, "{other}: Shift+Alt over the sampler");
        assert_ne!(pointer_at(&mut app, 300.0, SHIFT_ALT), scissors, "{other}: off the sampler keeps its cursor");
        assert_ne!(pointer_at(&mut app, 100.0, Modifiers::ALT), scissors, "{other}: Alt alone keeps the eyedropper");
    }
}
