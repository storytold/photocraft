//! #13243: ⇧ while dragging with the Line tool snaps to multiples of 45° as Photoshop does: a
//! diagonal line ends at the shorter of the drag's two distances on both axes, a horizontal or
//! vertical one keeps the full distance along its axis (and its 0.5 px centring on the pixel).
//! ⇧ pressed after the start gives the same line as ⇧ held from the press.

use egui::Modifiers;
use photocraft_doc::{LayerContent, LiveShape};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

/// The five measured drags from 400,300 and the line Photoshop draws for each: a flat line's
/// ends move 0.5 px across it, onto the middle of the pixel.
const CASES: [([f64; 2], [[f64; 2]; 2]); 5] = [
    ([600.0, 400.0], [[400.0, 299.5], [600.0, 299.5]]),
    ([600.0, 480.0], [[400.0, 300.0], [580.0, 480.0]]),
    ([600.0, 520.0], [[400.0, 300.0], [600.0, 500.0]]),
    ([300.0, 420.0], [[400.0, 300.0], [300.0, 400.0]]),
    ([450.0, 500.0], [[399.5, 300.0], [399.5, 500.0]]),
];

const START: [f64; 2] = [400.0, 300.0];

/// A new 800 × 600 document with the Line tool picked.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.sync_views();
    // Each line is the drag's own, not pulled onto the ones before it, whose task bar would take its press.
    app.ui.extras.snap = false;
    app.ui.panels.context_task_bar = false;
    app.ui.tool = Tool::Line;
    app
}

/// A drag from `from` to `to`, with `at_press` held at the press and `later` from the first move.
fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], at_press: Modifiers, later: Modifiers) {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, at_press);
    tool_event(app, ToolEvent::Move { x: (from[0] + to[0]) / 2.0, y: (from[1] + to[1]) / 2.0, pressure: 1.0 }, later);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, later);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, later);
}

/// The active layer's shape: its live line's ends, and its outline.
fn line(app: &PhotocraftApp) -> ([f64; 2], [f64; 2], photocraft_doc::vector::Path) {
    let st = app.session.active().unwrap();
    match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
        LayerContent::Shape(s) => match &s.live {
            Some(LiveShape::Line { from, to, .. } | LiveShape::ArrowLine { from, to, .. }) => (*from, *to, s.path.clone()),
            other => panic!("a live line, got {other:?}"),
        },
        _ => panic!("a shape layer"),
    }
}

/// ⇧ held from the press ends the measured drags where the reference application ends them, up-left, up-right and
/// down-left ones mirrored, and ⇧ pressed after the start gives the same line.
#[test]
fn shift_snaps_the_line_in_every_direction() {
    let mut app = app();
    let mirrored = [([200.0, 180.0], [280.0, 180.0]), ([520.0, 100.0], [520.0, 180.0]), ([380.0, 100.0], [399.5, 100.0]), ([200.0, 310.0], [200.0, 299.5])];
    let mut shift_drag = |to, at_press| {
        // A pixel layer active: ⇧ at the press on a line would add to it (#13250).
        app.run("layer.new.layer", json!({})).unwrap();
        drag(&mut app, START, to, at_press, Modifiers::SHIFT);
        line(&app)
    };
    for (to, want) in CASES {
        let held = shift_drag(to, Modifiers::SHIFT);
        assert_eq!([held.0, held.1], want, "⇧-drag 400,300 → {to:?}");
        assert_eq!(shift_drag(to, Modifiers::NONE), held, "⇧ at the press or after it, → {to:?}");
    }
    for (to, want) in mirrored {
        assert_eq!(shift_drag(to, Modifiers::SHIFT).1, want, "⇧-drag 400,300 → {to:?}");
    }
}
