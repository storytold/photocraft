//! #29270: Shift+click on the Paths panel's Load path as a selection adds the path to the selection, with or without
//! Ctrl. A plain click and Ctrl+click replace it. Alt clicks and a row dropped on the button are not part of the
//! item and still replace it.

use craft::draw::ui::paths::{PathsEvent, PathsFooterButton};
use craft::keymap::Mods;

use super::paths_panel::apply;
use super::*;
use crate::direct_select::PathRef;

const PATH: [i32; 4] = [100, 20, 380, 200];

/// The measured document: a saved path of two rectangles, with or without the selection 60,60 to 250,170.
fn app(selection: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let subpaths = json!([
        {"closed": true, "knots": [[100, 100], [300, 100], [300, 200], [100, 200]]},
        {"closed": true, "knots": [[320, 20], [380, 20], [380, 80], [320, 80]]},
    ]);
    app.run("path.set", json!({"name": "Path 1", "path": {"subpaths": subpaths}})).unwrap();
    if selection {
        app.run("select.rect", json!({"x": 60, "y": 60, "width": 190, "height": 110})).unwrap();
    }
    app
}

fn load(app: &mut PhotocraftApp, mods: Mods) {
    apply(app, PathsEvent::footer(PathsFooterButton::Load, vec![PathRef::Saved(0)], mods));
}

fn bounds(app: &PhotocraftApp) -> Option<[i32; 4]> {
    let r = app.session.active().unwrap().doc.selection.as_ref()?.content_bounds();
    Some([r.x0, r.y0, r.x1, r.y1])
}

#[test]
fn shift_click_adds_the_path_to_the_selection() {
    for mods in [Mods::SHIFT, Mods { cmd: true, ..Mods::SHIFT }] {
        let mut app = app(true);
        load(&mut app, mods);
        assert_eq!(bounds(&app), Some([60, 20, 380, 200]), "{mods:?}");
        // The union, not an XOR or a filled bounding box: selection only, overlap, path only, outside both.
        let sel = app.session.active().unwrap().doc.selection.as_ref().unwrap();
        for (x, y, want) in [(70, 70, true), (150, 150, true), (290, 190, true), (200, 50, false)] {
            assert_eq!(sel.sample_channel(x, y, 0) > 0.5, want, "{mods:?} at {x},{y}");
        }
    }
}

#[test]
fn shift_click_without_a_selection_selects_the_path() {
    let mut app = app(false);
    load(&mut app, Mods::SHIFT);
    assert_eq!(bounds(&app), Some(PATH));
}

#[test]
fn other_clicks_and_a_dropped_row_replace_the_selection() {
    for mods in [Mods::NONE, Mods { cmd: true, ..Mods::NONE }, Mods::ALT, Mods { alt: true, ..Mods::SHIFT }] {
        let mut app = app(true);
        load(&mut app, mods);
        assert_eq!(bounds(&app), Some(PATH), "{mods:?}");
    }
    let mut app = app(true);
    apply(&mut app, PathsEvent::footer_drop(PathsFooterButton::Load, vec![PathRef::Saved(0)]));
    assert_eq!(bounds(&app), Some(PATH), "a dropped row");
}
