//! Delete Anchor Point reports the action available at the targeted path's shown hit.

use craft::behavior::{Cursor, CursorBadge, CursorIcon, PaintedCursor};
use craft::ui::primitives::ToolIcon;
use craft::ui::runtime::windows::WindowHost;
use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover, screen};
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

fn path() -> H {
    let mut h = harness(Tool::DeleteAnchorPoint);
    h.state_mut()
        .run(
            "path.set",
            json!({"name": "Cursor path", "path": {"subpaths": [{"closed": false, "knots": [
                [60, 60], [160, 60], {"anchor": [260, 60], "in": [230, 20], "out": [290, 100]}, [340, 160]
            ]}]}}),
        )
        .unwrap();
    h.state_mut().ui.selected_path = Some("Cursor path".into());
    h.run_steps(3);
    h
}

fn cursor(h: &mut H, point: [f32; 2], mods: Modifiers) -> Option<Cursor> {
    hover(h, point[0], point[1], mods);
    craft::ui::runtime::cursor::current(&h.ctx)
}

#[test]
fn delete_anchor_cursor_follows_hits_and_modifiers_on_the_real_canvas() {
    let mut h = path();
    let (anchor, segment, handle, empty) = ([160.0, 60.0], [110.0, 60.0], [230.0, 20.0], [320.0, 250.0]);
    assert!(
        matches!(cursor(&mut h, anchor, Modifiers::NONE), Some(Cursor::Painted(PaintedCursor::Tool { icon, badge: Some(CursorBadge::Subtract), .. })) if icon == ToolIcon::Pen.icon())
    );
    for point in [segment, handle, empty] {
        assert_eq!(cursor(&mut h, point, Modifiers::NONE), Some(Cursor::Painted(PaintedCursor::arrow(false))), "{point:?}");
    }
    assert!(
        matches!(cursor(&mut h, segment, Modifiers::ALT), Some(Cursor::Painted(PaintedCursor::Tool { icon, badge: Some(CursorBadge::Add), .. })) if icon == ToolIcon::Pen.icon())
    );
    assert_eq!(cursor(&mut h, anchor, Modifiers::ALT), Some(Cursor::Painted(PaintedCursor::arrow(true))));
    assert_eq!(cursor(&mut h, empty, Modifiers::ALT), Some(Cursor::Painted(PaintedCursor::badged(CursorIcon::Default, CursorBadge::Add))));
    for point in [anchor, segment] {
        assert_eq!(cursor(&mut h, point, Modifiers::COMMAND), Some(Cursor::Painted(PaintedCursor::arrow(false))));
    }
    WindowHost::of(&h.ctx).set_caps_lock(Some(true));
    for point in [anchor, segment, empty] {
        assert_eq!(cursor(&mut h, point, Modifiers::NONE), Some(Cursor::Painted(PaintedCursor::Crosshair)));
    }
}

// On non-Mac platforms the shared modifier adapter maps physical Ctrl to the command modifier.
#[cfg(not(target_os = "macos"))]
#[test]
fn ctrl_over_an_anchor_or_segment_shows_the_black_arrow() {
    let mut h = path();
    for mods in [Modifiers::CTRL, Modifiers { ctrl: true, command: true, ..Modifiers::NONE }] {
        for point in [[160.0, 60.0], [110.0, 60.0]] {
            assert_eq!(cursor(&mut h, point, mods), Some(Cursor::Painted(PaintedCursor::arrow(false))), "{mods:?}, {point:?}");
        }
    }
}

#[test]
fn untargeted_paths_and_locked_shapes_show_the_white_arrow() {
    let mut h = path();
    h.state_mut().ui.selected_path = None;
    for point in [[160.0, 60.0], [110.0, 60.0], [320.0, 250.0]] {
        assert_eq!(cursor(&mut h, point, Modifiers::NONE), Some(Cursor::Painted(PaintedCursor::arrow(true))));
    }
    let shape = h.state_mut().run("shape.create", json!({"kind": "rect", "rect": [40, 40, 120, 100]})).unwrap()["layer"].as_u64().unwrap();
    h.state_mut().run("layer.select", json!({"layer": shape})).unwrap();
    // The first click on the outline of a shape layer only shows its anchors (#33484).
    assert_eq!(cursor(&mut h, [40.0, 40.0], Modifiers::NONE), Some(Cursor::Painted(PaintedCursor::arrow(false))));
    let pos = screen(&h, 40.0, 40.0);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    assert!(
        matches!(cursor(&mut h, [40.0, 40.0], Modifiers::NONE), Some(Cursor::Painted(PaintedCursor::Tool { icon, badge: Some(CursorBadge::Subtract), .. })) if icon == ToolIcon::Pen.icon()),
        "the same anchor is an editable targeted hit before locking"
    );
    h.state_mut().run("layer.lockLayers", json!({"all": true})).unwrap();
    assert_eq!(cursor(&mut h, [40.0, 40.0], Modifiers::NONE), Some(Cursor::Painted(PaintedCursor::arrow(true))));
}
