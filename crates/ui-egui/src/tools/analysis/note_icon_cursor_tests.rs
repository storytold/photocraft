//! #11794: a note's icon is a 20-point screen square at every zoom, its top left on the note's position, and a Note
//! tool click picks the note anywhere on that icon as drawn (also in a flipped or rotated view) and makes a new note
//! just outside it. The Note tool's pointer is a note sheet whose hotspot is its top-left corner; Precise Other Cursors
//! keep the plain crosshair.

use craft::behavior::kurbo::Point;
use craft::behavior::{Cursor, PaintedCursor};
use egui::{Modifiers, Pos2, vec2};
use serde_json::json;

use super::{note_at, note_sheet_strokes};
use crate::PhotocraftApp;
use crate::canvas::testing::{self, ToolEvent};
use crate::state::Tool;

/// A 600 × 400 document with one note at 100,100, the Note tool active and the view at `zoom`, `rotation` and `flip`,
/// centred near the note.
fn note_app(zoom: f32, rotation: f32, flip: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 600, "height": 400})).unwrap();
    app.run("notes.add", json!({"x": 100, "y": 100, "text": "first"})).unwrap();
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.tool = Tool::Note;
    crate::analysis::select_note(&mut app, None);
    let v = &mut app.ui.views[0];
    v.zoom = zoom;
    v.rotation = rotation;
    v.center = [110.0, 110.0];
    v.clear_pending();
    app.ui.view.flip_horizontal = flip;
    testing::shown(&mut app);
    app
}

/// The document point under the screen point `offset` from the note's icon's top left, as the canvas shows it.
fn on_icon(app: &PhotocraftApp, offset: egui::Vec2) -> [f64; 2] {
    let view = testing::view(app).expect("the canvas shows the document");
    let p = view.to_doc(view.to_screen(Point::new(100.0, 100.0)) + offset);
    [p.x, p.y]
}

fn notes(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.notes.len()
}

#[test]
fn the_hit_test_takes_the_whole_icon_with_its_edges_and_the_topmost_note() {
    let icons = [Pos2::new(10.0, 10.0), Pos2::new(20.0, 20.0)];
    for at in [Pos2::new(10.0, 10.0), Pos2::new(30.0, 10.0), Pos2::new(10.0, 30.0), Pos2::new(19.0, 19.0)] {
        assert_eq!(note_at(icons[..1].iter().copied(), at), Some(0), "{at:?} is on the icon");
    }
    for at in [Pos2::new(9.5, 15.0), Pos2::new(30.5, 15.0), Pos2::new(15.0, 30.5)] {
        assert_eq!(note_at(icons[..1].iter().copied(), at), None, "{at:?} is just outside the icon");
    }
    assert_eq!(note_at(icons.iter().copied(), Pos2::new(25.0, 25.0)), Some(1), "the later note lies on top");
}

#[test]
fn a_click_on_the_icon_selects_the_note_and_just_outside_it_makes_a_new_one() {
    for zoom in [1.0, 4.0] {
        // The icon's lower right: a 16-point-wide box missed the right part of the icon.
        let mut app = note_app(zoom, 0.0, false);
        let at = on_icon(&app, vec2(18.5, 18.5));
        testing::click(&mut app, at, Modifiers::NONE);
        assert_eq!(notes(&app), 1, "zoom {zoom}: a click on the icon's lower right makes no note");
        assert_eq!(crate::analysis::selected_note(&app), Some(0), "zoom {zoom}: it selects the note");

        let mut app = note_app(zoom, 0.0, false);
        let at = on_icon(&app, vec2(23.0, 5.0));
        testing::click(&mut app, at, Modifiers::NONE);
        assert_eq!(notes(&app), 2, "zoom {zoom}: a click just outside the icon makes a new note");
    }
}

/// CodeRabbit on #14783: the icon is a screen square at the note's screen position, so a flipped or rotated view
/// picks the note where its icon is drawn (a document-space box missed it and made a duplicate note there).
#[test]
fn a_click_on_the_icon_in_a_flipped_or_rotated_view_selects_the_note() {
    for (rotation, flip) in [(0.0, true), (30.0, false), (30.0, true)] {
        let mut app = note_app(2.0, rotation, flip);
        let at = on_icon(&app, vec2(10.0, 10.0));
        testing::click(&mut app, at, Modifiers::NONE);
        assert_eq!(notes(&app), 1, "rotation {rotation}, flip {flip}: no new note on the icon");
        assert_eq!(crate::analysis::selected_note(&app), Some(0), "rotation {rotation}, flip {flip}");
    }
}

#[test]
fn the_pointer_is_a_note_sheet_with_its_hotspot_top_left_and_precise_keeps_the_crosshair() {
    let strokes = note_sheet_strokes();
    let pts: Vec<_> = strokes.iter().flatten().collect();
    assert!(pts.iter().any(|p| **p == Pos2::ZERO), "the sheet's corner is on the hotspot");
    assert!(pts.iter().all(|p| p.x >= 0.0 && p.y >= 0.0), "the whole sheet is right of and below the hotspot");

    let mut app = note_app(1.0, 0.0, false);
    let hover = |app: &mut PhotocraftApp| {
        let at = on_icon(app, vec2(60.0, 60.0));
        testing::tool_event_response(app, ToolEvent::Move { x: at[0], y: at[1], pressure: 1.0 }, Modifiers::NONE).cursor
    };
    assert_eq!(hover(&mut app), Some(Cursor::Painted(PaintedCursor::strokes(strokes))));
    app.run("prefs.set", json!({"path": "cursors.other", "value": "precise"})).unwrap();
    assert_eq!(hover(&mut app), Some(Cursor::Painted(PaintedCursor::Crosshair)), "Precise Other Cursors");
}
