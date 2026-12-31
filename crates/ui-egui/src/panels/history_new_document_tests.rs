use super::{HistoryEvent, HistoryKey, PhotocraftApp, apply, json};

#[test]
fn the_copy_shows_a_floating_move_without_dropping_it_on_the_source() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 80, "height": 60, "background": "transparent"})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.float", json!({"dx": 30, "dy": 0})).unwrap();
    let source = app.session.active().unwrap();
    let spot = super::history_spot(source);
    let shown = photocraft_engine::float_cmds::displayed(source, (0, 0)).unwrap();
    let dropped_selection = photocraft_engine::float_cmds::selection_after_drop(source).map(std::borrow::Cow::into_owned);
    assert!(dropped_selection.is_some() && dropped_selection != source.doc.selection);
    apply(&mut app, HistoryEvent::NewDocument);
    assert!(app.session.active().unwrap().doc.selection == dropped_selection);
    let source = &app.session.documents()[0];
    assert_eq!(super::history_spot(source), spot);
    assert!(photocraft_engine::float_cmds::floating(source).is_some());
    let pixel = |doc: &photocraft_doc::Document| doc.layers.last().unwrap().surface().unwrap().rgba(42, 12);
    assert_ne!(pixel(&source.doc), pixel(&shown));
    assert_eq!(pixel(&app.session.active().unwrap().doc), pixel(&shown));
    let selected = app.session.active().unwrap().doc.selection.as_ref().unwrap().content_bounds();
    assert!(selected.contains(42, 12) && !selected.contains(12, 12));
}

#[test]
fn a_floating_move_after_selecting_a_snapshot_names_the_copy_after_the_row() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 80, "height": 60, "background": "transparent"})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    let id = app.run("history.newSnapshot", json!({"name": "Before the move"})).unwrap()["snapshot"].as_u64().unwrap();
    apply(&mut app, HistoryEvent::Select(HistoryKey::Snapshot(id)));
    app.run("select.float", json!({"dx": 30, "dy": 0})).unwrap();
    let source = app.session.active().unwrap();
    assert_eq!(crate::panels::history::selected_snapshot(&app), Some(id));
    let row = source.history.entries().pop().unwrap();
    let spot = super::history_spot(source);
    apply(&mut app, HistoryEvent::NewDocument);
    assert_eq!(app.session.documents().len(), 2);
    assert_eq!(app.session.active().unwrap().doc.name, row);
    let source = &app.session.documents()[0];
    assert_eq!(super::history_spot(source), spot);
    assert!(photocraft_engine::float_cmds::floating(source).is_some());
}

#[test]
fn a_copy_without_settling_clears_an_earlier_error_status() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 80, "height": 60, "background": "transparent"})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.float", json!({"dx": 30, "dy": 0})).unwrap();
    app.ui.status = "Close the open dialog before opening a history copy.".into();
    app.ui.status_error = true;
    apply(&mut app, HistoryEvent::NewDocument);
    assert_eq!(app.session.documents().len(), 2);
    assert!(!app.ui.status_error && app.ui.status.is_empty());
}

#[test]
fn a_click_copies_the_current_row_and_keeps_the_sources_redo() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.run("select.rect", json!({"x": 2, "y": 1, "width": 3, "height": 4})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    let source = app.session.active().unwrap();
    let spot = super::history_spot(source);
    let name = source.history.entries().pop().unwrap();
    let before = source.doc.clone();
    apply(&mut app, HistoryEvent::NewDocument);
    assert!(!app.dialog_open());
    assert_eq!(app.session.documents().len(), 2);
    let copy = app.session.active().unwrap();
    assert!(copy.path.is_none() && copy.is_dirty());
    assert_eq!(copy.doc.name, name);
    assert!(copy.doc.selection == before.selection && copy.doc.selection.is_some());
    assert_ne!(copy.doc.id, before.id);
    assert_eq!(super::history_spot(&app.session.documents()[0]), spot);
}

#[test]
fn a_recorded_copy_of_a_renamed_snapshot_uses_its_latest_name_and_records_no_name() {
    use photocraft_engine::actions_cmds::{ActionStep, ActionsExt};
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    let id = app.run("history.newSnapshot", json!({"name":"Before"})).unwrap()["snapshot"].as_u64().unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    apply(&mut app, HistoryEvent::Select(HistoryKey::Snapshot(id)));
    app.run("history.renameSnapshot", json!({"snapshot":id,"name":"Saved view"})).unwrap();
    app.run("actions.record", json!({"name": "Copy current history state"})).unwrap();
    let action = app.session.recording.target.unwrap().1;
    apply(&mut app, HistoryEvent::NewDocument);
    assert_eq!(app.session.documents().len(), 2);
    let copy = app.session.active().unwrap();
    assert_eq!(copy.doc.name, "Saved view");
    let first = &copy.snapshots()[0];
    assert_eq!((first.name.as_str(), first.doc.name.as_str()), ("Saved view", "Saved view"));
    app.run("actions.stop", json!({})).unwrap();
    let steps = &app.session.actions().list.action(action).unwrap().steps;
    assert_eq!(steps, &[ActionStep::new("history.newDocument", json!({}))]);
}

#[test]
fn a_recorded_copy_keeps_a_floating_move_in_the_source_and_records_no_settling() {
    use photocraft_engine::actions_cmds::{ActionStep, ActionsExt};
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 80, "height": 60, "background": "transparent"})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("actions.record", json!({"name": "Copy current history state"})).unwrap();
    let action = app.session.recording.target.unwrap().1;
    app.run("select.float", json!({"dx": 30, "dy": 0})).unwrap();
    let spot = super::history_spot(app.session.active().unwrap());
    apply(&mut app, HistoryEvent::NewDocument);
    assert_eq!(app.session.documents().len(), 2);
    let source = &app.session.documents()[0];
    assert_eq!(super::history_spot(source), spot);
    assert!(photocraft_engine::float_cmds::floating(source).is_some());
    app.run("actions.stop", json!({})).unwrap();
    let steps = &app.session.actions().list.action(action).unwrap().steps;
    assert_eq!(steps.last(), Some(&ActionStep::new("history.newDocument", json!({}))));
}

#[test]
fn a_selected_snapshot_uses_its_latest_name_and_layers_only_after_local_input() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    let layers = app.session.active().unwrap().doc.layers.len();
    let id = app.run("history.newSnapshot", json!({"name":"Before"})).unwrap()["snapshot"].as_u64().unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    apply(&mut app, HistoryEvent::Select(HistoryKey::Snapshot(id)));
    app.run("history.renameSnapshot", json!({"snapshot":id,"name":"Saved view"})).unwrap();
    let spot = super::history_spot(app.session.active().unwrap());
    app.automation_input = true;
    apply(&mut app, HistoryEvent::NewDocument);
    assert!(app.ui.status_error && !app.dialog_open());
    assert_eq!(app.session.documents().len(), 1);
    app.automation_input = false;
    apply(&mut app, HistoryEvent::NewDocument);
    assert!(!app.dialog_open());
    let copy = app.session.active().unwrap();
    assert_eq!(copy.doc.name, "Saved view");
    assert_eq!(copy.doc.layers.len(), layers);
    assert_eq!(super::history_spot(&app.session.documents()[0]), spot);
}
