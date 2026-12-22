//! #21546: Stroke Path… opened from the Paths panel on a saved path called "layer" strokes that path. The dialog
//! sends `"saved": true` with the name, as the panel's other commands do; a bare "layer" means the active layer's
//! path, and the Background has none.

use craft::draw::ui::paths::{PathsCommands, PathsEvent, PathsFooterButton};
use craft::keymap::Mods;
use craft::ui::patterns::form_dialogs::HostedParamDialog;

use super::paths_panel::apply;
use super::*;
use crate::direct_select::PathRef;

/// A document whose only path is a saved one called "layer".
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.session.execute("path.set", json!({"name": "layer", "saved": true, "path": {"subpaths": [{"knots": [[10, 10], [50, 10], [30, 50]]}]}})).unwrap();
    app.sync_views();
    app
}

/// Presses OK on the open Stroke Path dialog; the result is what the stroke command answered.
fn confirm(app: &mut PhotocraftApp) -> Result<(), String> {
    let id = app
        .framework
        .dialogs
        .stack()
        .ids()
        .find(|id| app.framework.dialogs.get_by_id::<HostedParamDialog>(*id).is_some())
        .expect("the Stroke Path dialog is open");
    crate::dialogs::confirm(app, &app.ctx().clone(), id)
}

#[test]
fn the_footer_alt_click_dialog_strokes_the_saved_path() {
    let mut app = app();
    apply(&mut app, PathsEvent::footer(PathsFooterButton::Stroke, vec![PathRef::Saved(0)], Mods::ALT));
    confirm(&mut app).expect("the saved path was stroked");
}

#[test]
fn the_row_menus_stroke_path_dialog_strokes_the_saved_path() {
    let mut app = app();
    apply(&mut app, PathsEvent::command(PathsCommands::StrokePath, Some(PathRef::Saved(0))));
    confirm(&mut app).expect("the saved path was stroked");
}
