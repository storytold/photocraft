//! #29278: Alt-click on the Paths panel's load button opens Make Selection on Subtract from Selection, Shift+Alt-click
//! on Intersect with Selection.

use craft::draw::ui::paths::{PathsEvent, PathsFooterButton};
use craft::keymap::Mods;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;

use super::paths_panel::apply;
use super::*;
use crate::canvas_tool_menu::pen_dialogs::open_target;
use crate::dialogs::testing;
use crate::direct_select::PathRef;

const CTRL_ALT: Mods = Mods { cmd: true, ..Mods::ALT };
const SHIFT_ALT: Mods = Mods { shift: true, ..Mods::ALT };

/// A selection over x 8..40 and a targeted saved path called "layer" over x 24..56.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    let path = json!({"subpaths": [{"knots": [[24, 0], [56, 0], [56, 64], [24, 64]]}]});
    app.session.execute("path.set", json!({"name": "layer", "saved": true, "path": path})).unwrap();
    app.session.execute("select.rect", json!({"x": 8, "y": 8, "width": 32, "height": 32})).unwrap();
    app.sync_views();
    apply(&mut app, PathsEvent::Select(Some(PathRef::Saved(0))));
    app
}

fn click_load(app: &mut PhotocraftApp, mods: Mods) {
    apply(app, PathsEvent::footer(PathsFooterButton::Load, vec![PathRef::Saved(0)], mods));
}

/// The selection's left and right edges.
fn edges(app: &PhotocraftApp) -> Option<(i32, i32)> {
    let b = app.session.active().unwrap().doc.selection.as_ref()?.content_bounds();
    Some((b.x0, b.x1))
}

fn dialog(app: &PhotocraftApp) -> Option<DialogId> {
    app.framework.dialogs.stack().ids().find(|id| app.framework.dialogs.get_by_id::<HostedParamDialog>(*id).is_some())
}

/// The open Make Selection dialog and the operation it shows.
fn shown(app: &mut PhotocraftApp) -> (DialogId, String) {
    testing::show(app);
    let id = dialog(app).expect("the Make Selection dialog is open");
    let form = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
    (id, form.fields().text("mode").unwrap().to_owned())
}

#[test]
fn alt_clicks_open_make_selection_on_the_combining_operation() {
    for (mods, mode, expected) in [(Mods::ALT, "subtract", (8, 24)), (CTRL_ALT, "subtract", (8, 24)), (SHIFT_ALT, "intersect", (24, 40))] {
        let mut app = app();
        click_load(&mut app, mods);
        let (id, operation) = shown(&mut app);
        assert_eq!(operation, mode, "{mods:?}");
        assert_eq!(edges(&app), Some((8, 40)), "nothing changes before OK: {mods:?}");
        testing::confirm(&mut app, id).unwrap();
        assert_eq!(edges(&app), Some(expected), "{mods:?}");
    }
}

#[test]
fn alt_clicks_without_a_selection_open_on_new_selection() {
    for mods in [Mods::ALT, CTRL_ALT, SHIFT_ALT] {
        let mut app = app();
        app.session.execute("select.deselect", json!({})).unwrap();
        app.sync_views();
        click_load(&mut app, mods);
        let (id, operation) = shown(&mut app);
        assert_eq!(operation, "replace", "{mods:?}");
        assert_eq!(edges(&app), None, "nothing changes before OK: {mods:?}");
        testing::confirm(&mut app, id).unwrap();
        assert_eq!(edges(&app), Some((24, 56)), "{mods:?}");
    }
}

/// Cancel leaves the document and the targeted path, and the operation is not kept for the Pen's own way in.
#[test]
fn cancel_changes_nothing_and_the_next_dialog_opens_on_new_selection() {
    let mut app = app();
    let steps = app.session.active().unwrap().history.entries().len();
    click_load(&mut app, Mods::ALT);
    let (id, _) = shown(&mut app);
    testing::cancel(&mut app, id).unwrap();
    assert_eq!(dialog(&app), None);
    assert_eq!(edges(&app), Some((8, 40)));
    assert_eq!(app.session.active().unwrap().history.entries().len(), steps);
    assert_eq!(app.ui.selected_path.as_deref(), Some("layer"));

    open_target(&mut app, "path.toSelection", "layer", true);
    assert_eq!(shown(&mut app).1, "replace");
}

#[test]
fn other_clicks_load_the_path_at_once() {
    for mods in [Mods::NONE, Mods { cmd: true, ..SHIFT_ALT }] {
        let mut app = app();
        click_load(&mut app, mods);
        assert_eq!(dialog(&app), None, "{mods:?}");
        assert_eq!(edges(&app), Some((24, 56)), "{mods:?}");
    }
}
