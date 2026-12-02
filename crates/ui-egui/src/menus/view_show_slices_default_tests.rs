use crate::{
    PhotocraftApp, Services,
    menus::{invoke, menu_rows, row},
};
use photocraft_engine::Session;
use serde_json::json;

const SHOW_SLICES: &str = "view.show.slices";

fn app_with_document(session: Session) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(session, Services::default());
    app.run("file.new", json!({"width": 100, "height": 80})).unwrap();
    app.sync_views();
    app
}

fn checked(app: &PhotocraftApp, id: &str) -> Option<bool> {
    row(&menu_rows(app), id).and_then(|item| item.kind.checked())
}

#[test]
fn show_slices_starts_unchecked_and_can_be_enabled() {
    let mut app = app_with_document(Session::new());
    assert_eq!(checked(&app, SHOW_SLICES), Some(false));
    assert_eq!(checked(&app, "view.snapTo.slices"), Some(true));

    let ctx = app.ctx().clone();
    invoke(&mut app, &ctx, SHOW_SLICES, json!({})).unwrap();
    assert_eq!(checked(&app, SHOW_SLICES), Some(true));
    super::persist(&mut app, &ctx);
    assert_eq!(app.session.prefs().view_extras["show"]["slices"], json!(true));
}

#[test]
fn an_explicitly_saved_show_slices_value_is_restored() {
    for enabled in [false, true] {
        let mut session = Session::new();
        session.prefs.edit(|prefs| prefs.view_extras = json!({"show": {"slices": enabled}}));
        let app = app_with_document(session);
        assert_eq!(checked(&app, SHOW_SLICES), Some(enabled));
    }
}

#[test]
fn show_all_enables_slices() {
    let mut app = app_with_document(Session::new());
    let ctx = app.ctx().clone();
    invoke(&mut app, &ctx, SHOW_SLICES, json!({"on": false})).unwrap();
    assert_eq!(checked(&app, SHOW_SLICES), Some(false));

    invoke(&mut app, &ctx, "view.show.all", json!({})).unwrap();
    assert_eq!(checked(&app, SHOW_SLICES), Some(true));
}
