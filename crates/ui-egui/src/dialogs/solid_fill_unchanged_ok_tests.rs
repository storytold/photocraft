//! #26633: OK on an existing Solid Color fill is a History step even without a colour change.

use photocraft_color::ColorMode;

use super::*;
use crate::dialogs::testing;

#[test]
fn unchanged_ok_records_one_step_and_keeps_the_exact_fill_through_undo_and_redo() {
    for color in [
        Color { mode: ColorMode::Lab, c: [0.512345, 0.498765, 0.56789, 0.0], alpha: 0.345678 },
        Color { mode: ColorMode::Cmyk, c: [0.123456, 0.678912, 0.321654, 0.456789], alpha: 0.765432 },
    ] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
        if color.mode == ColorMode::Cmyk {
            app.run("image.mode.cmyk", json!({})).unwrap();
        }
        app.run("layer.newFillLayer.solidColor", json!({"color": "#336699"})).unwrap();
        app.run(cmds::SET, json!({"color": color})).unwrap();
        let st = app.session.active().unwrap();
        let layer = st.active_layer.unwrap();
        let before = st.doc.clone();
        let revision = st.revision;
        let steps = st.history.past_len();

        let dialog = open(&mut app).unwrap();
        testing::cancel(&mut app, dialog).unwrap();
        assert_eq!(app.session.active().unwrap().history.past_len(), steps);

        let dialog = open(&mut app).unwrap();
        testing::confirm(&mut app, dialog).unwrap();
        let st = app.session.active().unwrap();
        assert_eq!(st.history.past_len(), steps + 1);
        assert_eq!(st.history.undo_label(), Some("Modify Color Fill Layer"));
        assert!(Arc::ptr_eq(&before, &st.doc));
        assert_eq!(st.revision, revision);

        for (command, expected) in [("edit.undo", steps), ("edit.redo", steps + 1)] {
            app.run(command, json!({})).unwrap();
            let st = app.session.active().unwrap();
            assert_eq!(st.history.past_len(), expected);
            assert_eq!(st.active_layer, Some(layer));
            assert_eq!(st.doc.layer(layer).unwrap().content, LayerContent::Fill(Fill::Solid(color)));
        }
    }
}

#[test]
fn a_second_unchanged_ok_refreshes_the_history_panel() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.run("layer.newFillLayer.solidColor", json!({"color": "#336699"})).unwrap();
    // The first OK can refresh the panel just by adding the colour to Recently Used Colors.
    let dialog = open(&mut app).unwrap();
    testing::confirm(&mut app, dialog).unwrap();

    let dialog = open(&mut app).unwrap();
    let steps = app.session.active().unwrap().history.past_len();
    let before = crate::panels::region_versions::panel(&app, "history");
    testing::confirm(&mut app, dialog).unwrap();
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1);
    assert_ne!(crate::panels::region_versions::panel(&app, "history"), before);
}

#[test]
fn a_denied_automated_confirmation_cannot_record_history() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.run("layer.newFillLayer.solidColor", json!({"color": "#336699"})).unwrap();
    let st = app.session.active().unwrap();
    let (document, layer, steps) = (st.doc.id, st.active_layer.unwrap(), st.history.past_len());
    let picked = PickedColor::rgb(Srgba::from_rgb_array([0.2, 0.4, 0.6]));
    app.services.automation_command = Some(Box::new(|id, _| {
        assert_eq!(id, cmds::SET);
        Err(photocraft_engine::EngineError::Other("fill denied".into()))
    }));
    app.automation_input = true;
    assert!(confirm(&mut app, document, layer, PickerDomain::Legacy, &picked).unwrap_err().contains("fill denied"));
    assert_eq!(app.session.active().unwrap().history.past_len(), steps);
}

#[test]
fn unchanged_ok_cannot_record_a_step_after_the_fill_is_locked() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.run("layer.newFillLayer.solidColor", json!({"color": "#336699"})).unwrap();
    let dialog = open(&mut app).unwrap();
    app.run("layer.lockLayers", json!({"pixels": true})).unwrap();
    let steps = app.session.active().unwrap().history.past_len();
    testing::confirm(&mut app, dialog).unwrap();
    assert!(app.ui.status_error);
    assert_eq!(app.session.active().unwrap().history.past_len(), steps);
}
