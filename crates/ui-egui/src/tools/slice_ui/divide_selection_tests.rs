//! OK on Divide Slice leaves no slice selected once the slice is divided.

use super::*;

/// A 200×150 document under the Slice Select tool.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 150})).unwrap();
    app.ui.tool = Tool::SliceSelect;
    app
}

/// Adds a user slice and selects it; its display number.
fn select_new_slice(app: &mut PhotocraftApp, rect: [u32; 4]) -> usize {
    let number = app.run("slice.new", json!({"rect": rect})).unwrap()["number"].as_u64().unwrap() as usize;
    app.ui.slices.selected = Some(number);
    number
}

fn divide_state(app: &PhotocraftApp) -> CommandState {
    command_states(app).into_iter().find(|(c, _)| matches!(SliceCommand::from_ref(c), Some(SliceCommand::Divide))).unwrap().1
}

fn assert_nothing_selected(app: &PhotocraftApp) {
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert_eq!(app.ui.slices.selected, None);
    assert_eq!(divide_state(app), CommandState::new().enabled(false));
}

#[test]
fn dividing_a_user_slice_clears_the_selection() {
    let mut app = app();
    select_new_slice(&mut app, [10, 10, 150, 100]);
    let id = open_divide(&mut app).unwrap();
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert_nothing_selected(&app);
}

#[test]
fn dividing_an_auto_slice_clears_the_selection() {
    let mut app = app();
    // An empty document is one auto slice, number 1.
    app.ui.slices.selected = Some(1);
    let id = open_divide(&mut app).unwrap();
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert_nothing_selected(&app);
}

#[test]
fn cancel_keeps_the_selection() {
    let mut app = app();
    let number = select_new_slice(&mut app, [10, 10, 150, 100]);
    let id = open_divide(&mut app).unwrap();
    crate::dialogs::testing::cancel(&mut app, id).unwrap();
    assert_eq!(app.ui.slices.divide, None);
    assert_eq!(app.ui.slices.selected, Some(number));
}

#[test]
fn a_refused_division_keeps_the_selection() {
    let mut app = app();
    // One pixel high: too small for the dialog's two horizontal slices.
    let number = select_new_slice(&mut app, [10, 10, 40, 1]);
    let id = open_divide(&mut app).unwrap();
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert!(app.ui.status_error);
    assert_eq!(app.ui.slices.selected, Some(number));
}

#[test]
fn layer_based_slice_refuses_open_divide_and_disables_divide_command() {
    let mut app = app();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#3366ff"})).unwrap();
    let slice_id = app.run("layer.newLayerBasedSlice", json!({})).unwrap()["slice"].as_u64().unwrap() as u32;
    let number = number_of(&app, slice_id).unwrap();
    app.ui.slices.selected = Some(number);

    assert_eq!(divide_state(&app), CommandState::new().enabled(false));
    assert!(!row_enabled(&app, Some(number as u32), "slice.divide"));
    let err = open_divide(&mut app).unwrap_err();
    assert!(err.contains("layer-based"), "{err}");
    assert_eq!(app.ui.slices.divide, None);
    assert_eq!(app.ui.slices.selected, Some(number));
}
