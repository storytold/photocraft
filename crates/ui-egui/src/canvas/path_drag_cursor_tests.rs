//! #27047: a drag with a path tool keeps the cursor of its press; the keys choose the cursor again after the release.

use craft::behavior::Cursor;
use egui::{Event, Modifiers, PointerButton};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover, screen};
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

fn cursor(h: &mut H, at: [f32; 2], mods: Modifiers) -> Option<Cursor> {
    hover(h, at[0], at[1], mods);
    craft::ui::runtime::cursor::current(&h.ctx)
}

fn button(h: &mut H, at: [f32; 2], pressed: bool, modifiers: Modifiers) {
    let pos = screen(h, at[0], at[1]);
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers });
    h.run_steps(1);
}

#[test]
fn keys_pressed_during_a_path_drag_change_its_cursor_only_after_the_release() {
    let (alt, cmd) = (Modifiers::ALT, Modifiers::COMMAND);
    let (anchor, segment) = ([160.0, 60.0], [110.0, 60.0]);
    for (tool, from, during) in [
        (Tool::AddAnchorPoint, segment, alt),
        (Tool::DeleteAnchorPoint, segment, alt),
        (Tool::ConvertPoint, anchor, cmd),
        (Tool::DirectSelection, anchor, cmd),
        (Tool::DirectSelection, segment, cmd),
    ] {
        let case = format!("{tool:?} from {from:?}");
        let mut h = harness(tool);
        let knots = json!([[60, 60], [160, 60], [340, 160]]);
        h.state_mut().run("path.set", json!({"name": "Path 1", "path": {"subpaths": [{"closed": false, "knots": knots}]}})).unwrap();
        h.state_mut().ui.selected_path = Some("Path 1".into());
        h.run_steps(3);
        let path = |h: &H| h.state().session.active().unwrap().doc.paths[0].path.clone();
        let before = path(&h);

        let hovered = cursor(&mut h, from, Modifiers::NONE);
        let to = [from[0] - 20.0, from[1] + 30.0];
        button(&mut h, from, true, Modifiers::NONE);
        assert_eq!(cursor(&mut h, to, Modifiers::NONE), hovered, "{case}: the drag starts");
        assert_eq!(cursor(&mut h, to, during), hovered, "{case}: a key goes down");
        button(&mut h, to, false, during);
        assert_ne!(path(&h), before, "{case}: it was a drag");

        // Direct Selection shows no cursor of its own here, whatever keys are held.
        if tool != Tool::DirectSelection {
            let empty = [320.0, 250.0];
            assert_ne!(cursor(&mut h, empty, during), cursor(&mut h, empty, Modifiers::NONE), "{case}: released");
        }
    }
}
