//! Free Transform opts in to the shared reference-point cursor on the editor's actual canvas.

use craft::behavior::{Cursor, CursorBadge, CursorIcon, PaintedCursor};
use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn cursor_at(h: &mut AppHarness, at: [f32; 2], mods: Modifiers) -> Option<Cursor> {
    hover(h, at[0], at[1], mods);
    craft::ui::runtime::cursor::current(&h.ctx)
}

#[test]
fn alt_points_to_the_reference_point_without_replacing_scale_handles() {
    let mut h = harness(Tool::Move);
    let app = h.state_mut();
    // Test the canvas outside the box without the contextual task bar taking the pointer.
    app.ui.panels.context_task_bar = false;
    app.run("shape.create", json!({"kind": "rect", "rect": [112, 96, 112, 80], "fill": "#ff0000"})).unwrap();
    app.run("prefs.set", json!({"path": "tools.showReferencePoint", "value": true})).unwrap();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);
    let session = &h.state().ui.transform.as_ref().unwrap().session;
    let pivot = session.pivot();
    assert!(session.reference_point());

    let target = Some(PaintedCursor::badged(CursorIcon::Default, CursorBadge::Target).into());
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
