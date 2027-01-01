//! #31972: with Extras off, View › Show › Guides draws the dash for a guide it hides.

use craft::menu::ItemKind;
use serde_json::json;

use super::*;

#[test]
fn guides_draws_the_dash_while_extras_hides_a_guide() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.run("view.newGuide", json!({"orientation": "vertical", "position": 20})).unwrap();
    app.sync_views();

    for (extras, on, mark) in [(false, true, ItemKind::Mixed), (true, true, ItemKind::Check(true)), (false, false, ItemKind::Check(false))] {
        app.set_show_guide_kinds(on, on);
        app.ui.view.extras = extras;
        let kind = row(&menu_rows(&app), "view.show.guides").map(|r| r.kind);
        assert_eq!(kind, Some(mark), "extras: {extras}, guides on: {on}");
    }
}
