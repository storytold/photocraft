use craft::behavior::{Cursor, CursorBadge, PaintedCursor};
use craft::draw::ui::VectorMode;
use craft::ui::primitives::painted_image;
use craft::ui::runtime::env::Env;
use craft::ui::runtime::windows::WindowHost;
use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

fn canvas_cursor(app: &mut Harness<'static, Box<PhotocraftApp>>) -> Option<Cursor> {
    hover(app, 100.0, 150.0, Modifiers::NONE);
    app.state().canvas_tools.last_response.as_ref()?.cursor.clone()
}

#[test]
fn freeform_hover_switches_between_its_nib_and_the_precise_crosshair() {
    let mut app = harness(Tool::FreeformPen);
    let nib = Some(Cursor::Painted(PaintedCursor::tool(crate::icons::tool_icon(Tool::FreeformPen), egui::vec2(3.0, 5.0), None)));
    let crosshair = Some(Cursor::Painted(PaintedCursor::Crosshair));
    assert_eq!(canvas_cursor(&mut app), nib);

    WindowHost::of(&app.ctx).set_caps_lock(Some(true));
    assert_eq!(canvas_cursor(&mut app), crosshair);
    WindowHost::of(&app.ctx).set_caps_lock(Some(false));
    assert_eq!(canvas_cursor(&mut app), nib);

    app.state_mut().run("prefs.set", json!({"path": "cursors.other", "value": "precise"})).unwrap();
    assert_eq!(canvas_cursor(&mut app), crosshair);
}

/// The cursor's window image at 2 pixels per point: its hotspot pixel, that pixel's alpha, and the drawn pixel nearest
/// the image's upper left, the tip of the nib, which points up and to the left in the `pen_freeform` icon.
fn hotspot_and_nib_tip(app: &Harness<'static, Box<PhotocraftApp>>, cursor: &Cursor) -> ([usize; 2], u8, [usize; 2]) {
    let Cursor::Painted(painted) = cursor else { panic!("the Freeform Pen paints its cursor, got {cursor:?}") };
    let bitmap = painted_image(&Env::of_root(&app.ctx), painted, 2.0).expect("the Freeform Pen cursor has a window image");
    let width = usize::from(bitmap.size[0]);
    let pixels = bitmap.rgba.as_chunks::<4>().0;
    let tip = pixels.iter().enumerate().filter(|(_, px)| px[3] >= 128).map(|(i, _)| [i % width, i / width]).min_by_key(|[x, y]| x + y);
    let hotspot = bitmap.hotspot.map(usize::from);
    let alpha = pixels.get(hotspot[1] * width + hotspot[0]).map_or(0, |px| px[3]);
    (hotspot, alpha, tip.expect("the cursor image draws the icon"))
}

/// #16990: the plain cursor and the Continue cursor over a selected path end both put the click point on the nib of
/// the icon they draw: the hotspot pixel is drawn, and it lies at the nib's tip.
#[test]
fn freeform_cursors_put_the_hotspot_on_the_nib() {
    let mut app = harness(Tool::FreeformPen);
    WindowHost::of(&app.ctx).set_caps_lock(Some(false));
    let plain = canvas_cursor(&mut app).expect("the plain Freeform Pen cursor");

    let state: &mut PhotocraftApp = app.state_mut();
    state.ui.tool_options.vector_mode = VectorMode::Path;
    state.ui.extras.snap = false;
    testing::press(state, [60.0, 250.0], Modifiers::NONE);
    for i in 1..=20 {
        testing::move_to(state, [60.0 + 14.0 * f64::from(i), 250.0], Modifiers::NONE);
    }
    testing::release(state, [340.0, 250.0], Modifiers::NONE);
    testing::click(state, [120.0, 250.0], Modifiers::COMMAND);
    testing::move_to(state, [340.0, 250.0], Modifiers::NONE);
    let continued = state.canvas_tools.last_response.as_ref().and_then(|response| response.cursor.clone()).expect("the cursor over the path end");
    assert!(matches!(&continued, Cursor::Painted(PaintedCursor::Tool { badge: Some(CursorBadge::Continue), .. })), "got {continued:?}");

    for (name, cursor) in [("plain", &plain), ("Continue", &continued)] {
        let ([hx, hy], alpha, tip) = hotspot_and_nib_tip(&app, cursor);
        assert!(alpha >= 128, "{name}: the hotspot pixel ({hx}, {hy}) is drawn, alpha {alpha}");
        // Two points at 2 pixels per point: the nib's stroke and halo around the tip.
        assert!(hx.abs_diff(tip[0]) <= 4 && hy.abs_diff(tip[1]) <= 4, "{name}: the hotspot ({hx}, {hy}) sits at the nib tip {tip:?}");
    }
}
