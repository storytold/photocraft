use serde_json::json;

#[test]
fn transform_again_is_enabled_only_after_a_transform_in_the_session() {
    let command = "edit.transform.again";
    let mut session = crate::session();
    assert!(!session.is_enabled(command));

    session.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
    session.execute("layer.new.layer", json!({"name": "Pixels"})).unwrap();
    session.execute("select.rect", json!({"x": 10, "y": 10, "width": 25, "height": 20})).unwrap();
    session.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    session.execute("select.deselect", json!({})).unwrap();
    assert!(!session.is_enabled(command), "ordinary document edits do not enable Again");
    let history = session.active().unwrap().history.past_len();
    let error = session.execute(command, json!({})).unwrap_err().to_string();
    assert!(error.contains("there is no transform to repeat"), "{error}");
    assert_eq!(session.active().unwrap().history.past_len(), history);

    session.execute("edit.transform", json!({"matrix": [1, 0, 0, 1, 10, 0]})).unwrap();
    assert!(session.is_enabled(command));
    session.execute(command, json!({})).unwrap();
    assert_eq!(session.active().unwrap().history.past_len(), history + 2);

    session.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
    assert!(session.is_enabled(command), "the previous transform remains session-wide when opening another document");
}
