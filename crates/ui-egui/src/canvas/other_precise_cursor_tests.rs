//! The Other Cursors preference changes the Eyedropper over the document canvas.

use craft::behavior::{Cursor, IconId, PaintedCursor};
use craft::ui::primitives::painted_image;
use craft::ui::runtime::{env::Env, windows::WindowHost};
use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover, screen};
use crate::state::Tool;

fn other_cursor(h: &mut Harness<'static, Box<PhotocraftApp>>, value: &str) {
    h.state_mut().run("prefs.set", json!({"path": "cursors.other", "value": value})).unwrap();
}

fn pointer(h: &mut Harness<'static, Box<PhotocraftApp>>, mods: Modifiers) -> Cursor {
    hover(h, 100.0, 150.0, mods);
    h.state().canvas_tools.last_response.as_ref().and_then(|response| response.cursor.clone()).expect("the tool cursor over the canvas")
}

#[test]
fn precise_eyedropper_draws_a_centred_target() {
    let mut h = harness(Tool::Eyedropper);
    WindowHost::of(&h.ctx).set_caps_lock(Some(false));
    other_cursor(&mut h, "precise");
    let cursor = pointer(&mut h, Modifiers::NONE);
    let Cursor::Painted(painted @ PaintedCursor::Circle { centre: true, .. }) = cursor else {
        panic!("Precise Eyedropper should show a circle and crosshair, got {cursor:?}");
    };
    let bitmap = painted_image(&Env::of_root(&h.ctx), &painted, 2.0).expect("the target has a cursor bitmap");
    assert_eq!(bitmap.hotspot, bitmap.size.map(|side| side / 2), "the hotspot is the bitmap's centre");

    let width = usize::from(bitmap.size[0]);
    let [cx, cy] = bitmap.hotspot.map(usize::from);
    let mut light_on_black = false;
    let mut dark_on_white = false;
    for (i, &[r, g, b, a]) in bitmap.rgba.as_chunks::<4>().0.iter().enumerate() {
        // Sample off both axes so the contrast check uses the ring, away from the centre cross.
        if (i % width).abs_diff(cx) <= 2 || (i / width).abs_diff(cy) <= 2 {
            continue;
        }
        let alpha = f32::from(a) / 255.0;
        let lightest = f32::from(r.max(g).max(b));
        let darkest = f32::from(r.min(g).min(b));
        light_on_black |= darkest * alpha >= 100.0;
        dark_on_white |= lightest * alpha + 255.0 * (1.0 - alpha) <= 145.0;
    }
    assert!(light_on_black && dark_on_white, "the ring has a visible stroke on black and on white");
}

#[test]
fn standard_eyedropper_and_unaffected_tools_keep_their_cursors() {
    let mut h = harness(Tool::Eyedropper);
    let window = WindowHost::of(&h.ctx);
    window.set_caps_lock(Some(false));
    let standard = pointer(&mut h, Modifiers::NONE);
    assert!(matches!(&standard, Cursor::Painted(PaintedCursor::Tool { icon, .. }) if *icon == IconId::new("eyedropper")));
    window.set_caps_lock(Some(true));
    assert!(matches!(pointer(&mut h, Modifiers::NONE), Cursor::Painted(PaintedCursor::Circle { centre: true, .. })), "Caps Lock alone gives the target");
    other_cursor(&mut h, "precise");
    assert!(
        matches!(pointer(&mut h, Modifiers::NONE), Cursor::Painted(PaintedCursor::Circle { centre: true, .. })),
        "Caps Lock leaves the Precise target alone (#28262)"
    );
    window.set_caps_lock(Some(false));

    for tool in [Tool::Move, Tool::Type, Tool::Hand, Tool::Zoom] {
        h.state_mut().ui.tool = tool;
        other_cursor(&mut h, "standard");
        let standard = pointer(&mut h, Modifiers::NONE);
        window.set_caps_lock(Some(true));
        assert_eq!(pointer(&mut h, Modifiers::NONE), standard, "{tool:?} keeps its cursor under Caps Lock");
        window.set_caps_lock(Some(false));
        other_cursor(&mut h, "precise");
        assert_eq!(pointer(&mut h, Modifiers::NONE), standard, "{tool:?} keeps its cursor");
    }
    h.state_mut().ui.tool = Tool::Brush;
    assert!(
        matches!(pointer(&mut h, Modifiers::ALT), Cursor::Painted(PaintedCursor::Circle { centre: true, .. })),
        "the Alt stand-in shows the Precise target too (#28263)"
    );
}

/// #11748: with ⇧ held a click places a colour sampler, so the Eyedropper shows the Color Sampler
/// tool's eyedropper with the target; precise Other Cursors keeps its target.
#[test]
fn shift_shows_the_sampler_cursor() {
    let mut h = harness(Tool::Eyedropper);
    WindowHost::of(&h.ctx).set_caps_lock(Some(false));
    let shift = pointer(&mut h, Modifiers::SHIFT);
    assert!(matches!(&shift, Cursor::Painted(PaintedCursor::Tool { icon, .. }) if *icon == IconId::new("sampler")), "got {shift:?}");
    let plain = pointer(&mut h, Modifiers::NONE);
    assert!(matches!(&plain, Cursor::Painted(PaintedCursor::Tool { icon, .. }) if *icon == IconId::new("eyedropper")), "got {plain:?}");
    other_cursor(&mut h, "precise");
    assert!(matches!(pointer(&mut h, Modifiers::SHIFT), Cursor::Painted(PaintedCursor::Circle { centre: true, .. })), "precise keeps the target");
    h.state_mut().ui.tool = Tool::Brush;
    other_cursor(&mut h, "standard");
    assert!(
        !matches!(pointer(&mut h, Modifiers::SHIFT | Modifiers::ALT), Cursor::Painted(PaintedCursor::Tool { icon, .. }) if icon == IconId::new("sampler")),
        "the Alt stand-in keeps its cursor"
    );
}

/// #22062: the Other Cursors preference changes only the pointer: a press with the Precise target shows the sampling
/// ring as the Standard pointer does.
#[test]
fn precise_other_cursors_keeps_the_sampling_ring() {
    use super::ring_drawn_tests::{RED, app, ring_with};
    use crate::canvas::{ToolEvent, testing, tool_event};
    for value in ["standard", "precise"] {
        let mut app = app(Tool::Eyedropper);
        app.run("prefs.set", json!({"path": "cursors.other", "value": value})).unwrap();
        tool_event(&mut app, ToolEvent::Down { x: 100.0, y: 100.0, pressure: 1.0 }, Modifiers::NONE);
        let at = testing::to_screen(&app, [100.0, 100.0]);
        assert!(ring_with(&mut app, at, RED), "Other Cursors {value}: a press shows the sampling ring");
        tool_event(&mut app, ToolEvent::Up { x: 100.0, y: 100.0 }, Modifiers::NONE);
    }
}

/// The bitmap of the tool pointer `cursor`, drawn at `scale` device pixels per point, aims with the centre of its ink.
fn assert_hotspot_on_drawn_centre(h: &Harness<'static, Box<PhotocraftApp>>, cursor: &Cursor, scale: f32) {
    let Cursor::Painted(painted @ PaintedCursor::Tool { .. }) = cursor else {
        panic!("the sampler icon should be the cursor, got {cursor:?}");
    };
    let bitmap = painted_image(&Env::of_root(&h.ctx), painted, scale).expect("the sampler cursor has a bitmap");
    let width = usize::from(bitmap.size[0]);
    let inked: Vec<(usize, usize)> =
        bitmap.rgba.as_chunks::<4>().0.iter().enumerate().filter(|(_, px)| px[3] > 0).map(|(i, _)| (i % width, i / width)).collect();
    let span = |axis: fn(&(usize, usize)) -> usize| {
        let (lo, hi) = (inked.iter().map(axis).min().expect("ink"), inked.iter().map(axis).max().expect("ink"));
        (lo + hi) as f32 / 2.0
    };
    let centre = [span(|p| p.0), span(|p| p.1)];
    let [hx, hy] = bitmap.hotspot.map(f32::from);
    assert!(
        (hx - centre[0]).abs() <= 1.5 && (hy - centre[1]).abs() <= 1.5,
        "at scale {scale} the hotspot {:?} sits on the drawn crosshair's centre {centre:?}",
        bitmap.hotspot
    );
}

/// #22807: the ⇧ sampler cursor is a crosshair, so its hotspot is the crosshair's centre, not a corner of the icon.
#[test]
fn shift_sampler_cursor_samples_at_the_crosshair_centre() {
    let mut h = harness(Tool::Eyedropper);
    WindowHost::of(&h.ctx).set_caps_lock(Some(false));
    let shift = pointer(&mut h, Modifiers::SHIFT);
    assert_hotspot_on_drawn_centre(&h, &shift, 2.0);
}

/// #27042: the Color Sampler tool aims with its crosshair's centre at every display scaling, and a click places the
/// point on the pixel under it at any zoom.
#[test]
fn color_sampler_places_its_point_at_the_crosshair_centre() {
    let mut h = harness(Tool::ColorSampler);
    WindowHost::of(&h.ctx).set_caps_lock(Some(false));
    let idle = pointer(&mut h, Modifiers::NONE);
    for scale in [1.0, 1.5, 2.0] {
        assert_hotspot_on_drawn_centre(&h, &idle, scale);
    }
    for (zoom, x) in [(0.5, 120.5), (1.0, 160.5), (3.0, 240.5)] {
        h.state_mut().ui.views[0].zoom = zoom;
        h.run_steps(2);
        hover(&mut h, x, 150.5, Modifiers::NONE);
        let pos = screen(&h, x, 150.5);
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(2);
        }
        let points = &h.state().session.active().unwrap().color_samplers;
        assert_eq!(points.last(), Some(&[f64::from(x), 150.5]), "at zoom {zoom} the point is on the clicked pixel");
    }
}
