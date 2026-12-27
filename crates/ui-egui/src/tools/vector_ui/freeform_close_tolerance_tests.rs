//! #12830: a Freeform Pen stroke closes only when it is released within 3 screen px of its start
//! on each axis, as in Photoshop. Other zoom levels keep the screen-based scaling.

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;
use craft::draw::ui::VectorMode;

/// A 400 × 400 document shown at `zoom`, with the Freeform Pen in Path mode.
fn app(zoom: f32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 400, "height": 400})).unwrap();
    app.sync_views();
    app.ui.views[0].zoom = zoom;
    // The view keeps this zoom: a pending fit would show the document at the window's fit.
    app.ui.views[0].clear_pending();
    app.ui.tool = Tool::FreeformPen;
    app.ui.tool_options.vector_mode = VectorMode::Path;
    app
}

/// Takes the last stroke back and tells whether it was closed.
fn take_back(app: &mut PhotocraftApp) -> bool {
    let st = app.session.active().unwrap();
    assert_eq!(st.history.undo_label(), Some("Freeform Pen"), "the stroke is the last step");
    let closed = st.doc.work_path.as_ref().unwrap().subpaths[0].closed;
    assert!(app.session.undo());
    assert!(app.session.active().unwrap().doc.work_path.is_none());
    closed
}

/// The measured cases at 100 %, a circle released off its start: within ±3 px on each axis (a square) closes, 4 px off
/// does not. At 200 % the same screen distance is half as many document px.
#[test]
fn a_release_within_3_screen_px_on_each_axis_closes_the_circle() {
    let measured = [
        ([0.0, 0.0], true),
        ([3.0, 0.0], true),
        ([0.0, -3.0], true),
        ([-3.0, 3.0], true),
        ([4.0, 0.0], false),
        ([0.0, 4.0], false),
        ([-4.0, 0.0], false),
        ([5.0, 3.0], false),
    ];
    for zoom in [1.0, 2.0] {
        let mut app = app(zoom);
        for (off, closed) in measured {
            let mut trace: Vec<[f64; 3]> = (0..60)
                .map(|i| {
                    let a = std::f64::consts::TAU * f64::from(i) / 60.0;
                    [200.0 + 100.0 * a.cos(), 200.0 + 100.0 * a.sin(), 1.0]
                })
                .collect();
            trace.push([300.0 + off[0] / f64::from(zoom), 200.0 + off[1] / f64::from(zoom), 1.0]);
            let owner = super::capture_pen_owner(&app).unwrap();
            super::freeform_finish_owned(&mut app, &trace, &[], owner);
            assert_eq!(take_back(&mut app), closed, "released {off:?} screen px off the start at zoom {zoom}");
        }
    }
}

/// On the canvas, where the pointer is released decides, for a freehand trace and (not measured) one with ⌥-clicked
/// straight segments. That one ends in a freehand run: an ⌥-click near the start would be the outline's own grab.
#[test]
fn a_trace_on_the_canvas_closes_by_its_release_point_with_and_without_straight_segments() {
    let mut app = app(1.0);
    // Room around the trace, and no bar over the canvas to take a press.
    testing::window(&mut app, egui::vec2(1400.0, 1000.0));
    app.ui.panels.context_task_bar = false;
    for straight in [false, true] {
        let mods = if straight { Modifiers::ALT } else { Modifiers::NONE };
        for (off, closed) in [([3.0, 3.0], true), ([4.0, 0.0], false)] {
            testing::press(&mut app, [100.0, 100.0], mods);
            let view = testing::view(&app);
            if straight {
                testing::release(&mut app, [100.0, 100.0], mods);
                for at in [[200.0, 100.0], [200.0, 200.0]] {
                    testing::press(&mut app, at, mods);
                    testing::release(&mut app, at, mods);
                }
            } else {
                testing::move_to(&mut app, [200.0, 100.0], mods);
                testing::move_to(&mut app, [200.0, 200.0], mods);
            }
            if straight {
                testing::press(&mut app, [100.0, 200.0], mods);
            } else {
                testing::move_to(&mut app, [100.0, 200.0], mods);
            }
            let end = [100.0 + off[0], 100.0 + off[1]];
            testing::move_to(&mut app, [100.0 + off[0] / 2.0, 150.0], mods);
            assert_eq!(testing::view(&app), view, "the canvas view stays fixed during the stroke");
            // Straight from halfway up to the release point: no move ends there before the release.
            testing::release(&mut app, end, Modifiers::NONE);
            if straight {
                let first = app.session.active().unwrap().doc.work_path.as_ref().unwrap().subpaths[0].knots[0];
                assert_eq!(first.out_ctrl, first.anchor, "the first segment is straight");
            }
            assert_eq!(take_back(&mut app), closed, "released {off:?} off the start, straight segments: {straight}");
        }
    }
}

/// The release decides: a short last run that fitting shortens past the box still closes.
#[test]
fn a_release_in_the_box_closes_even_when_fitting_moves_the_last_anchor() {
    let trace = [[100.0, 100.0], [200.0, 100.0], [200.0, 200.0], [103.01, 100.0], [103.0, 100.0]];
    let (pen, closed) = super::fit_with_straight_segments(&trace, &[1, 2, 3], 2.0, true);
    assert!(closed);
    assert_eq!(pen.triples().len(), 3, "the last anchor became the first one");
}
