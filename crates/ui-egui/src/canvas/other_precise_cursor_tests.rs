//! The Other Cursors preference changes the Eyedropper over the document canvas. The cursor is read from the canvas's
//! tool host, without the rest of the window.

use craft::behavior::{Cursor, IconId, PaintedCursor};
use craft::ui::primitives::painted_image;
use craft::ui::runtime::{env::Env, windows::WindowHost};
use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{self, ToolEvent, tool_event, tool_event_response};
use crate::state::Tool;

/// A 400 × 300 document at 100 % with `tool` chosen and Caps Lock off.
pub(crate) fn canvas(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = tool;
    app.sync_views();
    zoom(&mut app, 1.0);
    caps_lock(&app, false);
    app
}

fn zoom(app: &mut PhotocraftApp, zoom: f32) {
    let v = &mut app.ui.views[0];
    v.zoom = zoom;
    v.center = [200.0, 150.0];
    v.clear_pending();
}

pub(super) fn caps_lock(app: &PhotocraftApp, on: bool) {
    WindowHost::of(app.ctx()).set_caps_lock(Some(on));
}

pub(super) fn other_cursor(app: &mut PhotocraftApp, value: &str) {
    app.run("prefs.set", json!({"path": "cursors.other", "value": value})).unwrap();
}

/// The tool cursor at document point (`x`, 150) with `mods` held.
pub(crate) fn pointer_at(app: &mut PhotocraftApp, x: f64, mods: Modifiers) -> Cursor {
    tool_event_response(app, ToolEvent::Move { x, y: 150.0, pressure: 1.0 }, mods).cursor.expect("the tool cursor over the canvas")
}

pub(super) fn pointer(app: &mut PhotocraftApp, mods: Modifiers) -> Cursor {
    pointer_at(app, 100.0, mods)
}

/// The precise circle with a crosshair.
pub(super) fn is_target(cursor: &Cursor) -> bool {
    matches!(cursor, Cursor::Painted(PaintedCursor::Circle { centre: true, .. }))
}

pub(super) fn is_icon(cursor: &Cursor, name: &'static str) -> bool {
    matches!(cursor, Cursor::Painted(PaintedCursor::Tool { icon, .. }) if *icon == IconId::new(name))
}

#[test]
fn precise_eyedropper_draws_a_centred_target() {
    let mut app = canvas(Tool::Eyedropper);
    other_cursor(&mut app, "precise");
    let cursor = pointer(&mut app, Modifiers::NONE);
    let Cursor::Painted(painted @ PaintedCursor::Circle { centre: true, .. }) = cursor else {
        panic!("Precise Eyedropper should show a circle and crosshair, got {cursor:?}");
    };
    let bitmap = painted_image(&Env::of_root(app.ctx()), &painted, 2.0).expect("the target has a cursor bitmap");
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
    let mut app = canvas(Tool::Eyedropper);
    let standard = pointer(&mut app, Modifiers::NONE);
    assert!(is_icon(&standard, "eyedropper"), "got {standard:?}");
    caps_lock(&app, true);
    let caps = pointer(&mut app, Modifiers::NONE);
    assert!(is_target(&caps), "Caps Lock alone gives the target, got {caps:?}");
    caps_lock(&app, false);

    for tool in [Tool::Move, Tool::Type, Tool::Hand, Tool::Zoom] {
        app.ui.tool = tool;
        other_cursor(&mut app, "standard");
        let standard = pointer(&mut app, Modifiers::NONE);
        caps_lock(&app, true);
        assert_eq!(pointer(&mut app, Modifiers::NONE), standard, "{tool:?} keeps its cursor under Caps Lock");
        caps_lock(&app, false);
        other_cursor(&mut app, "precise");
        assert_eq!(pointer(&mut app, Modifiers::NONE), standard, "{tool:?} keeps its cursor");
    }
}

/// #11748: with ⇧ held a click places a colour sampler, so the Eyedropper shows the Color Sampler
/// tool's eyedropper with the target; precise Other Cursors keeps its target. #22807: that cursor is a crosshair, so
/// its hotspot is the crosshair's centre, not a corner of the icon.
#[test]
fn shift_shows_the_sampler_cursor() {
    let mut app = canvas(Tool::Eyedropper);
    let shift = pointer(&mut app, Modifiers::SHIFT);
    assert!(is_icon(&shift, "sampler"), "got {shift:?}");
    assert_hotspot_on_drawn_centre(&app, &shift, 2.0);
    let plain = pointer(&mut app, Modifiers::NONE);
    assert!(is_icon(&plain, "eyedropper"), "without Shift again, got {plain:?}");
    other_cursor(&mut app, "precise");
    assert!(is_target(&pointer(&mut app, Modifiers::SHIFT)), "precise keeps the target");
    app.ui.tool = Tool::Brush;
    other_cursor(&mut app, "standard");
    assert!(is_icon(&pointer(&mut app, Modifiers::SHIFT | Modifiers::ALT), "eyedropper"), "the Alt stand-in keeps its cursor");
}

/// #22062: the Other Cursors preference changes only the pointer: a press with the Precise target shows the sampling
/// ring as the Standard pointer does.
#[test]
fn precise_other_cursors_keeps_the_sampling_ring() {
    use super::ring_drawn_tests::{RED, app, ring_with};
    let mut app = app(Tool::Eyedropper);
    other_cursor(&mut app, "precise");
    tool_event(&mut app, ToolEvent::Down { x: 100.0, y: 100.0, pressure: 1.0 }, Modifiers::NONE);
    let at = testing::to_screen(&app, [100.0, 100.0]);
    assert!(ring_with(&mut app, at, RED), "a press shows the sampling ring");
}

/// The bitmap of the tool pointer `cursor`, drawn at `scale` device pixels per point, aims with the centre of its ink.
fn assert_hotspot_on_drawn_centre(app: &PhotocraftApp, cursor: &Cursor, scale: f32) {
    let Cursor::Painted(painted @ PaintedCursor::Tool { .. }) = cursor else {
        panic!("the sampler icon should be the cursor, got {cursor:?}");
    };
    let bitmap = painted_image(&Env::of_root(app.ctx()), painted, scale).expect("the sampler cursor has a bitmap");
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

/// #27042: the Color Sampler tool aims with its crosshair's centre at every display scaling, and a click places the
/// point on the pixel under it at any zoom.
#[test]
fn color_sampler_places_its_point_at_the_crosshair_centre() {
    let mut app = canvas(Tool::ColorSampler);
    let idle = pointer(&mut app, Modifiers::NONE);
    for scale in [1.0, 1.5, 2.0] {
        assert_hotspot_on_drawn_centre(&app, &idle, scale);
    }
    for (scale, x) in [(0.5, 120.5), (1.0, 160.5), (3.0, 240.5)] {
        zoom(&mut app, scale);
        testing::click(&mut app, [x, 150.5], Modifiers::NONE);
        let points = &app.session.active().unwrap().color_samplers;
        assert_eq!(points.last(), Some(&[x, 150.5]), "at zoom {scale} the point is on the clicked pixel");
    }
}
