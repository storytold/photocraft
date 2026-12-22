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
    assert_eq!(cursor_at(&mut h, [136.0, 124.0], Modifiers::NONE), Some(Cursor::System(CursorIcon::Move)));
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
        let (width, [hot_x, hot_y]) = (usize::from(image.size[0]), image.hotspot.map(usize::from));
        // Offsets are in points from the arrow's tip.
        let arrow_body = image.rgba.as_chunks::<4>().0[(hot_y + 14) * width + hot_x + 6];
        assert_eq!(arrow_body, [0, 0, 0, 255], "{id:?}: the arrowhead is filled black");
        let (mut arrow_edge, mut target_core, mut target_edge) = (0, 0, 0);
        for (i, pixel) in image.rgba.as_chunks::<4>().0.iter().enumerate().filter(|(_, pixel)| pixel[3] > 0) {
            assert!(pixel[0] == pixel[1] && pixel[1] == pixel[2], "{id:?}: a tinted pixel {pixel:?}");
            let light = pixel[3] > 200 && pixel[0] > 225;
            // The target lies right of the arrow, whose right corner is 12 points from the tip.
            let beside = i % width > hot_x + 24;
            arrow_edge += usize::from(!beside && light);
            target_core += usize::from(beside && *pixel == [0, 0, 0, 255]);
            target_edge += usize::from(beside && light);
        }
        assert!(arrow_edge > 0, "{id:?}: the arrow has a light outline");
        // The outline runs along both sides of the target's lines, so it covers more than they do.
        assert!(target_core > 0 && target_edge > target_core, "{id:?}: {target_core} black and {target_edge} light pixels in the target");
    }
    assert!(accents.iter().any(|accent| *accent != accents[0]), "the themes differ in their accent: {accents:?}");
}
