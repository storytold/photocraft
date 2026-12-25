//! Free Transform opts in to the shared reference-point cursor on the editor's actual canvas.

use craft::behavior::{Cursor, CursorBadge, CursorIcon, PaintedCursor};
use craft::ui::primitives::painted_image;
use craft::ui::runtime::env::Env;
use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;
use crate::theme::AppTheme;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn cursor_at(h: &mut AppHarness, at: [f32; 2], mods: Modifiers) -> Option<Cursor> {
    hover(h, at[0], at[1], mods);
    craft::ui::runtime::cursor::current(&h.ctx)
}

/// Free Transform open on a 112x80 rectangle, its reference point shown.
fn transforming() -> AppHarness {
    let mut h = harness(Tool::Move);
    let app = h.state_mut();
    // Test the canvas outside the box without the contextual task bar taking the pointer.
    app.ui.panels.context_task_bar = false;
    app.run("shape.create", json!({"kind": "rect", "rect": [112, 96, 112, 80], "fill": "#ff0000"})).unwrap();
    app.run("prefs.set", json!({"path": "tools.showReferencePoint", "value": true})).unwrap();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);
    h
}

#[test]
fn alt_points_to_the_reference_point_without_replacing_scale_handles() {
    let mut h = transforming();
    let session = &h.state().ui.transform.as_ref().unwrap().session;
    let pivot = session.pivot();
    assert!(session.reference_point());

    let target = Some(PaintedCursor::badged_arrow(CursorBadge::Target).into());
    for (where_at, point) in [
        ("inside", [136.0, 124.0]),
        ("rotation zone", [234.0, 186.0]),
        ("outside", [280.0, 212.0]),
        ("shown reference point", [pivot.x as f32, pivot.y as f32]),
    ] {
        assert_eq!(cursor_at(&mut h, point, Modifiers::ALT), target, "{where_at}");
    }
    // #28312: with no key held the inside shows the black arrow; Ctrl held keeps the move pointer.
    assert_eq!(cursor_at(&mut h, [136.0, 124.0], Modifiers::NONE), Some(Cursor::Painted(PaintedCursor::BlackArrow)));
    assert_eq!(cursor_at(&mut h, [136.0, 124.0], Modifiers::COMMAND), Some(Cursor::System(CursorIcon::Move)));
    for handle in [[224.0, 176.0], [224.0, 136.0]] {
        let plain = cursor_at(&mut h, handle, Modifiers::NONE);
        assert!(matches!(plain, Some(Cursor::System(_))));
        assert_ne!(plain, target);
        assert_eq!(cursor_at(&mut h, handle, Modifiers::ALT), plain);
    }
}

/// #12587: the arrowhead and its target are black with a light outline under every theme, whatever the theme's
/// accent is.
#[test]
fn the_reference_point_pointer_is_black_with_a_light_outline_in_every_theme() {
    const SCALE: f32 = 2.0;
    const BLACK: [u8; 4] = [0, 0, 0, 255];
    const WHITE: [u8; 4] = [255; 4];
    let mut h = transforming();
    let mut accents = Vec::new();
    for theme in [AppTheme::pro(), AppTheme::pro_light(), AppTheme::solarized_dark()] {
        let id = theme.id().clone();
        let ctx = h.ctx.clone();
        h.state_mut().set_theme(&ctx, theme);
        h.run_steps(4);
        let Some(Cursor::Painted(pointer)) = cursor_at(&mut h, [136.0, 124.0], Modifiers::ALT) else { panic!("{id:?}: a painted pointer") };
        let env = Env::of_root(&h.ctx);
        accents.push(env.tokens.color.overlay.line);
        let image = painted_image(&env, &pointer, SCALE).expect("the arrow and its target are one cursor image");
        let pixels = image.rgba.as_chunks::<4>().0;
        for pixel in pixels.iter().filter(|pixel| pixel[3] > 0) {
            assert!(pixel[0] == pixel[1] && pixel[1] == pixel[2], "{id:?}: a tinted pixel {pixel:?}");
        }
        // Offsets are in pixels at SCALE from the arrow's tip.
        let at = |[x, y]: [i32; 2]| {
            let [hot_x, hot_y] = image.hotspot.map(i32::from);
            pixels[((hot_y + y) * i32::from(image.size[0]) + hot_x + x) as usize]
        };
        assert_eq!(at([6, 14]), BLACK, "{id:?}: the arrowhead's body");
        // The middle of each of the arrow's seven sides.
        for side in [[0, 16], [11, 11], [18, 23], [16, 29], [16, 37], [10, 31], [4, 28]] {
            assert_eq!(at(side), WHITE, "{id:?}: the arrow's outline at {side:?}");
        }
        // The target's ring and the outline round it, between its four ticks.
        let [x, y] = [30, 33];
        for [right, down] in [[-1, -1], [1, -1], [1, 1], [-1, 1]] {
            assert_eq!(at([x + 3 * right, y + 3 * down]), BLACK, "{id:?}: the target's ring toward {right}, {down}");
            assert_eq!(at([x + 5 * right, y + 4 * down]), WHITE, "{id:?}: the target's outline toward {right}, {down}");
        }
    }
    assert!(accents.iter().any(|accent| *accent != accents[0]), "the themes differ in their accent: {accents:?}");
}
