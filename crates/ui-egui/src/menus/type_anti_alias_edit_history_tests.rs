//! #32317, #32352: Type > Anti-Alias and Type > Orientation as the first change of a text edit are part of its one
//! "Edit Type Layer" state. Outside an edit they keep their own names.

use photocraft_doc::LayerContent;
use photocraft_doc::text::{AntiAlias, Orientation};
use serde_json::json;

use crate::PhotocraftApp;

fn look(app: &PhotocraftApp) -> (String, AntiAlias, Orientation) {
    let st = app.session.active().unwrap();
    let LayerContent::Text(t) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("expected text") };
    (t.text.clone(), t.antialias, t.orientation)
}

#[test]
fn a_type_menu_entry_that_opens_an_edits_state_names_it_edit_type_layer() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.run("type.create", json!({"x": 20, "y": 60, "text": "Type", "size": 20})).unwrap();
    let ctx = app.ctx().clone();
    let states = |app: &PhotocraftApp| app.session.active().unwrap().history.entries();
    let (before, base) = (look(&app), states(&app).len());

    for (command, name) in [("type.antiAlias.none", "Anti Alias None"), ("type.orientation.vertical", "Vertical Orientation")] {
        crate::type_tool::edit_active(&mut app, &ctx).unwrap();
        crate::menus::invoke(&mut app, &ctx, command, json!({})).unwrap();
        assert!(app.ui.text_edit.is_some(), "{command} keeps the edit open");
        let changed = look(&app);
        assert_ne!(changed, before, "{command} applies at once");
        crate::type_tool::commit(&mut app);
        assert_eq!(look(&app), changed, "the commit keeps {command}");
        assert_eq!(states(&app)[base..], ["Edit Type Layer"], "{command}");
        assert!(app.session.undo());
        assert_eq!(look(&app), before, "one undo takes {command} back");

        crate::menus::invoke(&mut app, &ctx, command, json!({})).unwrap();
        assert_eq!(app.session.active().unwrap().history.undo_label(), Some(name), "outside an edit");
        assert!(app.session.undo());
    }
}
