//! #31966: Show Extras Options chooses which View › Show items View › Extras hides; it switches none of them itself.

use craft::menu::ItemKind;
use photocraft_engine::Session;
use serde_json::{Value, json};

use super::{invoke, menu_rows, row};
use crate::canvas::document_display::ants_shown;
use crate::canvas::rulers::GuideKinds;
use crate::view_cmds::Show;
use crate::{PhotocraftApp, Services};

const OPTIONS: &str = "view.show.showExtrasOptions";

fn menu(app: &mut PhotocraftApp, id: &str) -> Value {
    let ctx = app.ctx().clone();
    invoke(app, &ctx, id, json!({})).unwrap()
}

/// Opens the dialog, unchecks Selection Edges and presses OK. Returns the values the dialog opened with.
fn leave_out_selection_edges(app: &mut PhotocraftApp) -> Value {
    menu(app, OPTIONS);
    let ctx = app.ctx().clone();
    let (id, opened) = app.framework.dialogs.open_dialogs().last().map(|d| (d.id, json!(d.fields))).expect("the dialog is open");
    app.framework.dialogs.set_json_field(&ctx, id, "selection_edges", json!(false)).unwrap();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
    opened
}

/// A document with a selection and one canvas guide.
fn new_document(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width": 300, "height": 200})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    app.run("view.newGuide", json!({"orientation": "vertical", "position": 100})).unwrap();
    app.sync_views();
}

/// Whether the active document shows its marching ants and its guide.
fn shown(app: &PhotocraftApp) -> (bool, bool) {
    let idx = app.session.active_index().unwrap();
    let doc = app.session.active().map(|st| st.doc.id);
    (ants_shown(app, idx, None).is_some(), GuideKinds::shown(app, doc).canvas)
}

fn mark(app: &PhotocraftApp, id: &str) -> Option<ItemKind> {
    row(&menu_rows(app), id).map(|r| r.kind)
}

#[test]
fn an_item_left_out_stays_as_it_is_when_extras_goes_off_and_on() {
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    new_document(&mut app);
    let show = app.ui.view.show;
    let opened = leave_out_selection_edges(&mut app);
    let opened = opened.as_object().unwrap();
    assert!(!opened.is_empty() && opened.values().all(|on| *on == json!(true)), "every box starts checked: {opened:?}");
    assert_eq!((app.ui.view.show, shown(&app)), (show, (true, true)), "OK changes no Show item");

    menu(&mut app, "view.extras");
    assert_eq!(shown(&app), (true, false), "Extras off keeps the ants and hides the guide");
    // The dash says that Extras hides the item, so the ants' entry keeps its check.
    assert_eq!(mark(&app, "view.show.selectionEdges"), Some(ItemKind::Check(true)));
    assert_eq!(mark(&app, "view.show.canvasGuides"), Some(ItemKind::Mixed));
    assert_eq!(mark(&app, "view.show.guides"), Some(ItemKind::Mixed));
    app.ui.view.show.slices = true;
    let enabled = |app: &PhotocraftApp| ["guides", "slices"].map(|k| crate::view_cmds::is_enabled(app, &format!("view.snapTo.{k}")).unwrap());
    assert_eq!(enabled(&app), [false; 2]);
    (app.ui.view.in_extras.canvas_guides, app.ui.view.in_extras.slices) = (false, false);
    assert_eq!((shown(&app), enabled(&app)), ((true, true), [true; 2]), "what shows can be snapped to");
    assert_eq!(mark(&app, "view.show.guides"), Some(ItemKind::Check(true)), "no guide is hidden");
    (app.ui.view.in_extras.canvas_guides, app.ui.view.show.slices) = (true, show.slices);
    menu(&mut app, "view.extras");
    assert_eq!((app.ui.view.show, shown(&app)), (show, (true, true)), "Extras on brings the guide back");

    menu(&mut app, "view.show.none");
    assert_eq!(shown(&app), (false, false), "None turns off a left-out item too");
    menu(&mut app, "view.show.all");
    assert_eq!(shown(&app), (true, true));
}

#[test]
fn the_choices_are_the_same_in_every_document_and_after_a_restart() {
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    new_document(&mut app);
    leave_out_selection_edges(&mut app);
    let ctx = app.ctx().clone();
    // `artboard_guides` is saved apart from the other Show items.
    invoke(&mut app, &ctx, OPTIONS, json!({"artboard_guides": false})).unwrap();
    let chosen = Show { selection_edges: false, artboard_guides: false, ..Show::every(true) };
    new_document(&mut app);
    assert_eq!(app.ui.view.in_extras, chosen, "a second document has the same choices");
    let opened = leave_out_selection_edges(&mut app);
    assert_eq!((&opened["selection_edges"], &opened["notes"]), (&json!(false), &json!(true)), "the dialog opens on them");

    crate::view_cmds::persist(&mut app, &ctx);
    let saved = app.session.prefs().view_extras.clone();
    let mut session = Session::new();
    session.edit_prefs(|prefs| prefs.view_extras = saved);
    let mut next = PhotocraftApp::new(session, Services::default());
    new_document(&mut next);
    assert_eq!(next.ui.view.in_extras, chosen, "kept over a restart");
    menu(&mut next, "view.extras");
    assert_eq!(shown(&next), (true, false), "and followed");
}
