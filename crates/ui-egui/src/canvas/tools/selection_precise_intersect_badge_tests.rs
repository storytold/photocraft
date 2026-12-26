//! #19885: under the precise cursor (Caps Lock), Shift+Alt with the Lasso or the Rectangular Marquee shows the
//! crosshair with a small eight-armed star, inside and outside the selection, as in the reference application; without
//! Caps Lock it is the cross. "+" and "−" look the same in both. Driven through real egui input on the real canvas;
//! the assertions read the cursor the tool asked the tool host for.

use craft::behavior::{Cursor, CursorBadge, CursorIcon, PaintedCursor};
use craft::ui::primitives::painted_image;
use craft::ui::runtime::{env::Env, windows::WindowHost};
use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

/// Points away from the harness's guide at x = 200: one outside the selection the tests make, one inside it.
const OUTSIDE: [f32; 2] = [100.0, 150.0];
const INSIDE: [f32; 2] = [320.0, 40.0];

const SHIFT_ALT: Modifiers = Modifiers { shift: true, alt: true, ..Modifiers::NONE };

/// The options bar's Intersect button (`ui.set_selection_mode`).
const INTERSECT: u8 = 3;

fn with_selection(tool: Tool, caps_lock: bool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = harness(tool);
    WindowHost::of(&h.ctx).set_caps_lock(Some(caps_lock));
    h.state_mut().run("select.rect", json!({"x": 300, "y": 20, "width": 50, "height": 50})).unwrap();
    h
}

fn cursor(h: &mut Harness<'static, Box<PhotocraftApp>>, at: [f32; 2], mods: Modifiers) -> Option<Cursor> {
    hover(h, at[0], at[1], mods);
    h.state().canvas_tools.last_response.as_ref().and_then(|r| r.cursor.clone())
}

fn crosshair(badge: CursorBadge) -> Option<Cursor> {
    Some(Cursor::Painted(PaintedCursor::badged(CursorIcon::Crosshair, badge)))
}

/// Only the Lasso and the Rectangular Marquee were measured, so the other selection tools keep the cross.
#[test]
fn shift_alt_shows_the_star_only_under_caps_lock_and_only_with_the_measured_tools() {
    let mut h = with_selection(Tool::Lasso, true);
    assert_eq!(cursor(&mut h, OUTSIDE, SHIFT_ALT), crosshair(CursorBadge::IntersectStar), "Lasso, outside");
    assert_eq!(cursor(&mut h, OUTSIDE, Modifiers::SHIFT), crosshair(CursorBadge::Add), "Lasso: plus");
    assert_eq!(cursor(&mut h, OUTSIDE, Modifiers::ALT), crosshair(CursorBadge::Subtract), "Lasso: minus");
    h.state_mut().ui.set_selection_mode(INTERSECT);
    assert_eq!(cursor(&mut h, OUTSIDE, Modifiers::NONE), crosshair(CursorBadge::IntersectStar), "Lasso, Intersect mode");
    h.state_mut().ui.set_selection_mode(0);
    for (tool, badge) in
        [(Tool::RectMarquee, CursorBadge::IntersectStar), (Tool::PolygonLasso, CursorBadge::Intersect), (Tool::EllipseMarquee, CursorBadge::Intersect)]
    {
        h.state_mut().ui.tool = tool;
        assert_eq!(cursor(&mut h, INSIDE, SHIFT_ALT), crosshair(badge), "{tool:?}, inside");
    }
    h.state_mut().ui.tool = Tool::RectMarquee;
    assert_eq!(cursor(&mut h, OUTSIDE, Modifiers::SHIFT), crosshair(CursorBadge::Add), "Rectangular Marquee: plus");
    WindowHost::of(&h.ctx).set_caps_lock(Some(false));
    assert_ne!(cursor(&mut h, OUTSIDE, SHIFT_ALT), crosshair(CursorBadge::IntersectStar), "Rectangular Marquee without Caps Lock");
    h.state_mut().ui.tool = Tool::Lasso;
    let cross = cursor(&mut h, OUTSIDE, SHIFT_ALT);
    assert!(
        matches!(cross, Some(Cursor::Painted(PaintedCursor::PointerTool { badge: Some(CursorBadge::Intersect), .. }))),
        "without Caps Lock the lasso icon with the cross: {cross:?}"
    );
    the_star_is_drawn_apart_from_the_cross_with_the_hotspot_on_the_crosshair(&h);
}

fn the_star_is_drawn_apart_from_the_cross_with_the_hotspot_on_the_crosshair(h: &Harness<'static, Box<PhotocraftApp>>) {
    let env = Env::of_root(&h.ctx);
    let draw = |badge| painted_image(&env, &PaintedCursor::badged(CursorIcon::Crosshair, badge), 2.0).expect("a cursor bitmap");
    // How far the drawing reaches left of and above the hotspot: the crosshair's arms, as the badge lies below right.
    let reach = |bitmap: &craft::ui::runtime::cursor::CursorBitmap| {
        let width = usize::from(bitmap.size[0]);
        let [hx, hy] = bitmap.hotspot.map(usize::from);
        let opaque = bitmap.rgba.as_chunks::<4>().0.iter().enumerate().filter(|(_, px)| px[3] > 0).map(|(i, _)| (i % width, i / width));
        opaque.fold([0, 0], |[left, up], (x, y)| [left.max(hx.saturating_sub(x)), up.max(hy.saturating_sub(y))])
    };
    let (star, cross) = (draw(CursorBadge::IntersectStar), draw(CursorBadge::Intersect));
    assert_eq!(reach(&star), reach(&cross), "the hotspot stays on the crosshair's centre");
    assert!(star.size != cross.size || star.rgba != cross.rgba, "the star looks different from the cross");
}
