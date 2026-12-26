//! The mode keys belong to Perspective Warp until the session closes (#31080).
use super::*;
use crate::shortcut_dispatch::tests::{app_harness, tap};
use egui::{Key, Modifiers};

#[test]
fn mode_letters_keep_the_tool_until_the_session_closes() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.execute("file.new", json!({"width": 200, "height": 120, "depth": 8})).unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(10, 10, 190, 110), &[0.2, 0.6, 0.9, 1.0]);
            Ok(())
        })
        .unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    crate::distort_ui::menu(&mut app, &ctx, "edit.perspectiveWarp", &json!({})).unwrap().unwrap();
    let original = app.ui.tool;
    let mut h = app_harness(app);
    tap(&mut h, Key::W, Modifiers::NONE);
    assert_eq!(bar_key(h.state()), Some((PlaneMode::Layout, 0)));
    let plane = json!([[20, 20], [100, 20], [100, 100], [20, 100]]);
    control(h.state_mut(), &json!({"planes":[{"src":plane,"dst":plane}]})).unwrap();
    for (key, mode) in [(Key::W, PlaneMode::Warp), (Key::L, PlaneMode::Layout)] {
        tap(&mut h, key, Modifiers::NONE);
        assert_eq!(bar_key(h.state()), Some((mode, 1)));
        assert_eq!(h.state().ui.tool, original);
    }
    h.state_mut().distort.perspective = None;
    tap(&mut h, Key::L, Modifiers::NONE);
    assert_ne!(h.state().ui.tool, original);
}
