//! View › Pixel Aspect Ratio: the order and labels of the last two factory entries, in the submenu and in the Delete
//! dialog's list.

use serde_json::json;

use crate::PhotocraftApp;

#[test]
fn the_factory_entries_end_with_anamorphic_then_dvcpro() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "view.pixelAspectRatio.custom", json!({"name": "Cinema", "ratio": 1.25})).unwrap();

    let want = [
        ("view.pixelAspectRatio.anamorphic2To1", "Anamorphic 2:1 (2)"),
        ("view.pixelAspectRatio.dvcproHd1080", "DVCPRO HD 1080 (1.5)"),
        ("view.pixelAspectRatio.saved.Cinema", "Cinema (1.25)"),
    ];
    let menu: Vec<(String, String)> = crate::menus::menu_rows(&app)
        .into_iter()
        .filter(|r| r.path == ["View", "Pixel Aspect Ratio"])
        .map(|r| (r.command.id, r.label.as_str().to_owned()))
        .collect();
    let dialog: Vec<(String, String)> = crate::workspace_ui::pixel_aspect_entries(&app).into_iter().map(|e| (e.command, e.label)).collect();
    for list in [menu, dialog] {
        let tail: Vec<(&str, &str)> = list[list.len() - want.len()..].iter().map(|(id, label)| (id.as_str(), label.as_str())).collect();
        assert_eq!(tail, want);
    }
    assert_eq!(crate::view_cmds::pixel_aspect_ratio("anamorphic2To1"), 2.0);
    assert_eq!(crate::view_cmds::pixel_aspect_ratio("dvcproHd1080"), 1.5);
}
