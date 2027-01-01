//! #30278: an untouched Flame dialog renders at the command's quality. A choice overrides it on reopening.

use craft::ui::patterns::form_dialogs::HostedParamDialog;
use serde_json::json;

use super::{filter_dialog, testing};
use crate::PhotocraftApp;

const FLAME: &str = "filter.render.flame";

fn picture() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app
}

fn pixels(app: &PhotocraftApp) -> Vec<f32> {
    let state = app.session.active().unwrap();
    state.doc.layer(state.active_layer.unwrap()).unwrap().surface().unwrap().read_region(state.doc.bounds())
}

#[test]
fn flame_quality_matches_the_command_until_a_quality_is_chosen() {
    let mut direct = picture();
    direct.run(FLAME, json!({})).unwrap();
    let mut app = picture();
    let id = filter_dialog::open(&mut app, FLAME).unwrap();
    testing::show(&mut app);
    testing::confirm(&mut app, id).unwrap();
    assert!(pixels(&app) == pixels(&direct), "the first OK must produce the command's pixels");

    let id = filter_dialog::open(&mut app, FLAME).unwrap();
    testing::show(&mut app);
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "quality", json!("high")).unwrap();
    testing::confirm(&mut app, id).unwrap();
    let again = filter_dialog::open(&mut app, FLAME).unwrap();
    testing::show(&mut app);
    let dialog = app.framework.dialogs.get_by_id::<HostedParamDialog>(again).unwrap();
    assert_eq!(dialog.fields().text("quality"), Some("high"));
}
