use super::*;

#[test]
fn home_chat_cannot_inspect_or_edit_the_image_behind_it() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width":32,"height":24})).unwrap();
    let count = app.session.documents().len();
    app.ui.chrome.home = Some(count);
    assert!(!app.supports_visual());
    assert!(app.reference("document").is_none());
    assert!(app.visual_png().is_err());
    assert!(app.call("new_layer", &json!({"name":"Hidden"})).is_err());
    app.ui.chrome.home = None;
    assert!(app.reference("document").is_some());
    let edit = json!({"id":"view.colorSamplers.add","parameters":{"x":7,"y":3}});
    assert!(app.call("read_photo_command", &edit).is_err());
    assert_eq!(app.call("edit_photo_command", &edit).unwrap()["count"], 1);
    assert_eq!(app.call("read_photo_command", &json!({"id":"view.colorSamplers.list","parameters":{}})).unwrap()["samplers"].as_array().unwrap().len(), 1);
}

#[test]
fn selected_rectangle_is_reported_in_tool_coordinates() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width":32,"height":24})).unwrap();
    let rect = json!({"x":7,"y":3,"width":9,"height":11});
    app.call("select_rectangle", &rect).unwrap();
    assert_eq!(app.reference("selection").unwrap()["bounds"], rect);
}

#[test]
fn document_tools_are_scoped_and_edits_use_native_undo() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    assert!(!app.session.prefs().interface.show_wingman_pane);
    assert!(app.reference("document").is_none());
    app.run("file.new", json!({"width":32,"height":24,"background":"white"})).unwrap();
    let before = app.call("list_layers", &json!({})).unwrap()["layers"].as_array().unwrap().len();
    let target = app.target();
    assert!(app.call("file.save", &json!({})).is_err());
    assert!(app.call("new_layer", &json!({"name":"Unexpected","path":"example.txt"})).is_err());
    assert_eq!(app.target(), target);
    app.call("new_layer", &json!({"name":"Wingman layer"})).unwrap();
    assert_ne!(app.target(), target);
    assert_eq!(app.call("list_layers", &json!({})).unwrap()["layers"].as_array().unwrap().len(), before + 1);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.call("list_layers", &json!({})).unwrap()["layers"].as_array().unwrap().len(), before);
}
