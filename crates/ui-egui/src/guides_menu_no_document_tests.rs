//! View > Guides follows the active document in the shared menu bar (#31241).

use craft::menu::{MenuRole, Node};
use serde_json::json;

use crate::{PhotocraftApp, menus};

fn guides_enabled(app: &PhotocraftApp) -> bool {
    let bar = menus::fresh_bar(app);
    let view = bar.menu(MenuRole::View).expect("View menu");
    view.children
        .iter()
        .find_map(|child| match child {
            Node::Submenu { label, english, enabled, .. } if english.as_deref().unwrap_or(label) == "Guides" => Some(*enabled),
            _ => None,
        })
        .expect("Guides submenu")
}

#[test]
fn guides_is_available_only_while_a_document_is_open() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    assert!(!guides_enabled(&app));
    app.run("file.new", json!({"width": 48, "height": 32})).unwrap();
    assert!(guides_enabled(&app));

    let ctx = app.ctx().clone();
    let locked = app.ui.extras.lock_guides;
    menus::invoke(&mut app, &ctx, "view.lockGuides", json!({})).unwrap();
    assert_ne!(app.ui.extras.lock_guides, locked);

    app.run("file.close", json!({})).unwrap();
    assert!(!guides_enabled(&app));
}
