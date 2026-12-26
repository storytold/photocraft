//! #12741: a drag that starts on a segment with the Convert Point tool works as a temporary
//! Direct Selection, as in the reference: with nothing selected the straight segment moves
//! ("Drag Segment"), with the whole path selected the whole path moves ("Drag Path").

use egui::Modifiers;
use photocraft_doc::vector::Path;
use photocraft_geom::Point;
use serde_json::json;

use super::convert_point_history_tests::{added, drag};
use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

pub(super) const BOTTOM_EDGE: [f64; 2] = [200.0, 500.0];

/// The reference document: 800×600 px with a saved path, targeted in the Paths panel: a closed
/// corner square, an open straight line and an open S-curve of two smooth points.
pub(super) fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 800, "height": 600})).unwrap();
    let path = json!({"subpaths": [
        {"closed": true, "knots": [[100, 300], [300, 300], [300, 500], [100, 500]]},
        {"knots": [[400, 300], [700, 300]]},
        {"knots": [
            {"anchor": [400, 450], "in": [300, 550], "out": [500, 350], "smooth": true},
            {"anchor": [700, 450], "in": [600, 550], "out": [800, 350], "smooth": true},
        ]},
    ]});
    app.run("path.set", json!({"name": "Path 1", "path": path})).unwrap();
    app.ui.selected_path = Some("Path 1".into());
    app.sync_views();
    app.ui.tool = tool;
    app
}

pub(super) fn path(app: &PhotocraftApp) -> Path {
    app.session.active().unwrap().doc.paths[0].path.clone()
}

/// `p` with knots `which` (all when `None`) moved by `d`, handles included.
pub(super) fn moved(p: &Path, which: Option<&[[usize; 2]]>, d: [f64; 2]) -> Path {
    let mut p = p.clone();
    for (s, sub) in p.subpaths.iter_mut().enumerate() {
        for (k, kn) in sub.knots.iter_mut().enumerate() {
            if which.is_none_or(|w| w.contains(&[s, k])) {
                for q in [&mut kn.anchor, &mut kn.in_ctrl, &mut kn.out_ctrl] {
                    *q = Point::new(q.x + d[0], q.y + d[1]);
                }
            }
        }
    }
    p
}

/// `a` and `b` are the same path to within the view's `f32` mapping of a pointer to document pixels: a drag's
/// delta carries rounding below a thousandth of a pixel.
#[track_caller]
pub(super) fn assert_same_path(a: &Path, b: &Path, what: &str) {
    assert_eq!(a.subpaths.len(), b.subpaths.len(), "{what}: subpaths");
    for (sa, sb) in a.subpaths.iter().zip(&b.subpaths) {
        assert_eq!((sa.closed, sa.knots.len()), (sb.closed, sb.knots.len()), "{what}: shape");
        for (ka, kb) in sa.knots.iter().zip(&sb.knots) {
            assert_eq!(ka.smooth, kb.smooth, "{what}: smooth");
            for (pa, pb) in [(ka.anchor, kb.anchor), (ka.in_ctrl, kb.in_ctrl), (ka.out_ctrl, kb.out_ctrl)] {
                assert!((pa.x - pb.x).abs() < 1e-3 && (pa.y - pb.y).abs() < 1e-3, "{what}: {pa:?} vs {pb:?}");
            }
        }
    }
}

/// Every anchor of the path selected, by a ⌘-marquee (Direct Selection in this tool).
fn select_all(app: &mut PhotocraftApp) {
    drag(app, [0.0, 0.0], [800.0, 600.0], Modifiers::COMMAND);
    assert_eq!(app.ui.direct_selection.anchors.len(), 8);
}

#[test]
fn with_nothing_selected_a_segment_drag_moves_only_that_segment() {
    let mut app = app(Tool::ConvertPoint);
    let before = path(&app);
    // The closing segment, whose ends are the subpath's last knot and its first.
    let steps = added(&mut app, |a| drag(a, [100.0, 400.0], [60.0, 400.0], Modifiers::NONE));
    assert_eq!(steps, ["Drag Segment"]);
    assert_same_path(&path(&app), &moved(&before, Some(&[[0, 3], [0, 0]]), [-40.0, 0.0]), "the other anchors stay");
    assert!(app.session.undo());
    assert_eq!(path(&app), before);
}

/// Only the Convert Point tool moves the whole path: Direct Selection moves the segment also with everything selected, and
/// a drag begun with ⌘ is Direct Selection's however it ends.
#[test]
fn with_the_whole_path_selected_a_segment_drag_moves_the_whole_path() {
    let mut app = app(Tool::ConvertPoint);
    select_all(&mut app);
    let before = path(&app);
    let steps = added(&mut app, |a| drag(a, BOTTOM_EDGE, [200.0, 540.0], Modifiers::NONE));
    assert_eq!(steps, ["Drag Path"]);
    assert_same_path(&path(&app), &moved(&before, None, [0.0, 40.0]), "all three subpaths moved");
    assert_eq!(app.ui.direct_selection.anchors.len(), 8, "the selection stays");

    testing::press(&mut app, [300.0, 340.0], Modifiers::COMMAND);
    testing::move_to(&mut app, [320.0, 340.0], Modifiers::COMMAND);
    let steps = added(&mut app, |a| testing::release(a, [320.0, 340.0], Modifiers::NONE));
    assert_eq!(steps, ["Drag Anchor Points"]);

    app.ui.tool = Tool::DirectSelection;
    assert_eq!(app.ui.direct_selection.anchors.len(), 8, "still everything");
    let before = path(&app);
    let steps = added(&mut app, |a| drag(a, [200.0, 540.0], [200.0, 500.0], Modifiers::NONE));
    assert_eq!(steps, ["Drag Segment"]);
    assert_same_path(&path(&app), &moved(&before, Some(&[[0, 2], [0, 3]]), [0.0, -40.0]), "Direct Selection moves the segment");
}
