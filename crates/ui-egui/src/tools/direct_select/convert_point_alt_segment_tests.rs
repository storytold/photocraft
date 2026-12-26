//! #12742: with the Convert Point tool, ⌥ on a segment takes its subpath, as in the reference: a click selects the
//! subpath's anchors and shows no others, a drag adds a copy of the subpath ("Drag Path").

use egui::Modifiers;

use super::convert_point_drag_segment_tests::{BOTTOM_EDGE, app, assert_same_path, moved, path};
use super::convert_point_history_tests::{added, click, drag};
use crate::canvas::testing;
use crate::state::Tool;

const DROP: [f64; 2] = [200.0, 540.0];

#[test]
fn alt_on_a_segment_selects_its_subpath_and_an_alt_drag_copies_it() {
    let square = |subpath: usize| (vec![[subpath, 0], [subpath, 1], [subpath, 2], [subpath, 3]], Some(vec![subpath]));
    let mut app = app(Tool::ConvertPoint);
    let selected = |app: &crate::PhotocraftApp| (app.ui.direct_selection.anchors.clone(), app.ui.direct_selection.shown.clone());
    let before = path(&app);

    assert!(added(&mut app, |a| click(a, BOTTOM_EDGE, Modifiers::ALT)).is_empty());
    assert_eq!(selected(&app), square(0));
    assert_eq!(path(&app), before);

    assert_eq!(added(&mut app, |a| drag(a, BOTTOM_EDGE, DROP, Modifiers::ALT)), ["Drag Path"]);
    let mut expected = before.clone();
    expected.subpaths.push(moved(&before, None, [0.0, 40.0]).subpaths[0].clone());
    assert_same_path(&path(&app), &expected, "the copy goes last, the others stay");
    assert_eq!(selected(&app), square(3), "the copy is selected");

    assert!(app.session.undo());
    assert_eq!(path(&app), before);

    // Dragged back to where it began: no copy, and the source is selected, not the copy that is not there.
    // The same with ⌘ pressed after the press.
    for mods in [Modifiers::ALT, Modifiers::ALT | Modifiers::COMMAND] {
        let back = added(&mut app, |a| {
            testing::press(a, BOTTOM_EDGE, Modifiers::ALT);
            testing::move_to(a, DROP, mods);
            testing::move_to(a, BOTTOM_EDGE, mods);
            testing::release(a, BOTTOM_EDGE, mods);
        });
        assert!(back.is_empty(), "{mods:?}: {back:?}");
        assert_eq!(path(&app), before);
        assert_eq!(selected(&app), square(0), "{mods:?}");
    }
}

/// The Pen's ⌥ gives the overlay Convert Point's tool, but was not measured on a segment: it keeps doing nothing.
#[test]
fn the_pens_alt_on_a_segment_copies_nothing() {
    let mut app = app(Tool::Pen);
    let before = path(&app);
    assert!(added(&mut app, |a| drag(a, BOTTOM_EDGE, DROP, Modifiers::ALT)).is_empty());
    assert!(app.ui.direct_selection.anchors.is_empty(), "nothing gets selected either");
    assert_eq!(path(&app), before);
}
