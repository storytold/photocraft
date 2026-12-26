//! #28545: Space held while the Move tool's layer marquee is dragged moves the box; after Space is let go the drag
//! sizes it again from the moved start corner.

use craft::keymap::Key;
use craft::ui::runtime::windows::{Released, WindowHost};
use egui::Modifiers;
use serde_json::json;

use crate::canvas::{ToolEvent, testing, tool_event};
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

/// The marquee's live selection while it is dragged, declared here so both marquee test files are compiled for tests.
#[path = "move_marquee_live_tests.rs"]
mod move_marquee_live_tests;

/// The Move tool with Auto-Select over a locked Background, with layer A at 10..30 x 10..20 and B at 40..60 x 10..20.
fn app() -> (Box<PhotocraftApp>, [photocraft_doc::LayerId; 2]) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 100, "height": 70})).unwrap();
    let ids = [10, 40].map(|x| {
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("select.rect", json!({"x": x, "y": 10, "width": 20, "height": 10})).unwrap();
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
        app.session.active().unwrap().active_layer.unwrap()
    });
    app.run("select.deselect", json!({})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = true;
    (app, ids)
}

fn mv(app: &mut PhotocraftApp, x: f64, y: f64) {
    tool_event(app, ToolEvent::Move { x, y, pressure: 1.0 }, Modifiers::NONE);
}

/// Space goes down (held) or comes up, through the window as the real key does.
pub(super) fn space(app: &mut PhotocraftApp, down: bool) {
    let host = WindowHost::of(app.ctx());
    if down {
        host.inject_key(egui::ViewportId::ROOT, Key::Space, craft::keymap::Mods::default(), true);
    } else {
        host.inject_release(egui::ViewportId::ROOT, None, Released::Key(Key::Space));
    }
    testing::frame(app);
}

/// The issue's drag at a tenth of its size: a box from (2,6) to (6,9), then on to (42,15) with Space held. Sized, it
/// would touch A and B; moved, it touches B only.
#[test]
fn space_moves_the_box_and_letting_go_sizes_it_again() {
    let (mut app, [a, b]) = app();
    tool_event(&mut app, ToolEvent::Down { x: 2.0, y: 6.0, pressure: 1.0 }, Modifiers::NONE);
    mv(&mut app, 6.0, 9.0);
    let center = testing::view(&app).unwrap().center;
    space(&mut app, true);
    mv(&mut app, 30.0, 12.0);
    // The release's pointer move reaches the tool as a drag step with Space held, so the box is already moved when
    // the button comes up; the release's own Space step has nothing left to take.
    tool_event(&mut app, ToolEvent::Up { x: 42.0, y: 15.0 }, Modifiers::NONE);
    space(&mut app, false);
    assert_eq!(app.session.active().unwrap().selected_layers(), vec![b], "the moved box is 38..42 x 12..15");
    assert_eq!(testing::view(&app).unwrap().center, center, "Space didn't pan");

    // Moved past A to 35..39 x 12..15, then sized back over A's right end from the moved start: A only. A box from the
    // first start (2,6) would touch A only too, so the corners are read as well.
    tool_event(&mut app, ToolEvent::Down { x: 2.0, y: 6.0, pressure: 1.0 }, Modifiers::NONE);
    mv(&mut app, 6.0, 9.0);
    space(&mut app, true);
    mv(&mut app, 39.0, 15.0);
    space(&mut app, false);
    mv(&mut app, 25.0, 18.0);
    let sized = app.layer_box.clone().expect("the marquee is still dragged");
    let near = |p: [f64; 2], q: [f64; 2]| (p[0] - q[0]).abs() < 0.01 && (p[1] - q[1]).abs() < 0.01;
    assert!(near(sized.start, [35.0, 12.0]) && near(sized.end, [25.0, 18.0]), "{sized:?}");
    tool_event(&mut app, ToolEvent::Up { x: 25.0, y: 18.0 }, Modifiers::NONE);
    assert_eq!(app.session.active().unwrap().selected_layers(), vec![a]);
}

/// A pasteboard press moved by Space before the box has a size is a drag, not a click where the box ends up: the
/// layer selection stays. (A press on the locked Background would clear it at the press.)
#[test]
fn a_box_moved_without_a_size_is_no_pasteboard_click() {
    let (mut app, [_, b]) = app();
    assert_eq!(app.session.active().unwrap().selected_layers(), vec![b]);
    tool_event(&mut app, ToolEvent::Down { x: -5.0, y: -5.0, pressure: 1.0 }, Modifiers::NONE);
    space(&mut app, true);
    mv(&mut app, -10.0, -10.0);
    let moved = app.layer_box.as_ref().expect("the marquee is dragged");
    assert!(moved.start == moved.end && moved.start[0] < 0.0, "{moved:?}");
    tool_event(&mut app, ToolEvent::Up { x: -10.0, y: -10.0 }, Modifiers::NONE);
    space(&mut app, false);
    assert_eq!(app.session.active().unwrap().selected_layers(), vec![b]);
}
