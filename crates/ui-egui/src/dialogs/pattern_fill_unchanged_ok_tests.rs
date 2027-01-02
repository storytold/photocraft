use super::*;

#[test]
fn confirming_twice_with_and_without_changes_records_each_edit_but_cancel_does_not() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.run(cmds::CREATE, json!({"pattern": "Checkerboard"})).unwrap();
    let ctx = app.ctx().clone();
    let steps = app.session.active().unwrap().history.past_len();
    let first = open(&mut app).unwrap();
    app.framework.dialogs.set_json_field(&ctx, first, "scale", json!(150.0)).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, first).unwrap();
    let edited = app.session.active().unwrap().doc.clone();

    let second = open(&mut app).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, second).unwrap();
    let st = app.session.active().unwrap();
    assert_eq!(st.history.past_len(), steps + 2);
    assert_eq!(st.history.undo_label(), Some("Modify Pattern Fill Layer"));
    assert_eq!(*st.doc, *edited);

    let third = open(&mut app).unwrap();
    app.framework.dialogs.set_json_field(&ctx, third, "scale", json!(200.0)).unwrap();
    crate::dialogs::cancel(&mut app, &ctx, third).unwrap();
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 2);
    app.run("edit.undo", json!({})).unwrap();
    let st = app.session.active().unwrap();
    assert_eq!(*st.doc, *edited);
    assert_eq!(st.history.undo_label(), Some("Modify Pattern Fill Layer"));
}
