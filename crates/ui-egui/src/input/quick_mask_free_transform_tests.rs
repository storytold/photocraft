use egui::{Key, Modifiers};
use serde_json::json;

use crate::canvas::testing;
use crate::{PhotocraftApp, Services};

fn quick_mask(app: &PhotocraftApp) -> bool {
    app.session.active().unwrap().doc.quick_mask.is_some()
}

#[test]
fn quick_mask_shortcut_waits_for_free_transform_to_finish() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 120, "height": 100})).unwrap();
    app.run("select.rect", json!({"x": 20, "y": 20, "width": 60, "height": 50})).unwrap();
    testing::shown(&mut app);

    for (starts_in_quick_mask, finish) in [(false, Key::Enter), (true, Key::Escape)] {
        assert_eq!(quick_mask(&app), starts_in_quick_mask);
        testing::key(&mut app, Key::T, Modifiers::COMMAND);
        let transform = app.ui.transform.as_ref().expect("Free Transform opens from its shortcut").id;

        testing::key(&mut app, Key::Q, Modifiers::NONE);
        assert_eq!(quick_mask(&app), starts_in_quick_mask, "Q keeps Quick Mask unchanged while Free Transform is live");
        assert_eq!(app.ui.transform.as_ref().map(|t| t.id), Some(transform), "the same Free Transform stays live");

        testing::key(&mut app, finish, Modifiers::NONE);
        assert!(app.ui.transform.is_none(), "Enter and Escape close Free Transform");
        testing::key(&mut app, Key::Q, Modifiers::NONE);
        assert_eq!(quick_mask(&app), !starts_in_quick_mask, "Q toggles again when the transform is closed");
    }
}
