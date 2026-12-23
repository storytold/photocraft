use egui::{Key, Modifiers};
use photocraft_engine::prefs::SavedPrefsExt;
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{key, move_to};
use crate::state::Tool;

const PATH: &str = "tools.arrowKeysRotateBrushTip";

#[test]
fn brush_tip_arrows_follow_the_preference_without_editing_the_document() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.ui.tool = Tool::Brush;
    move_to(&mut app, [32.0, 32.0], Modifiers::NONE);
    app.run("tools.setBrush", json!({"brush": {"angle": 0}})).unwrap();
    assert_eq!(app.run("prefs.get", json!({"path": PATH})).unwrap(), json!(true));
    let before = app.session.active().unwrap().history.past_len();

    for (arrow, mods, angle) in [
        (Key::ArrowRight, Modifiers::NONE, -1.0),
        (Key::ArrowLeft, Modifiers::NONE, 0.0),
        (Key::ArrowLeft, Modifiers::SHIFT, 15.0),
        (Key::ArrowUp, Modifiers::NONE, 15.0),
        (Key::ArrowDown, Modifiers::NONE, 15.0),
        (Key::ArrowRight, Modifiers::SHIFT, 0.0),
    ] {
        key(&mut app, arrow, mods);
        assert_eq!(app.session.tools.brush.angle, angle, "{arrow:?} with {mods:?}");
    }

    app.run("prefs.set", json!({"path": PATH, "value": false})).unwrap();
    for arrow in [Key::ArrowRight, Key::ArrowLeft] {
        for mods in [Modifiers::NONE, Modifiers::SHIFT] {
            key(&mut app, arrow, mods);
            assert_eq!(app.session.tools.brush.angle, 0.0, "{arrow:?} with {mods:?}");
        }
    }
    assert_eq!(app.session.active().unwrap().history.past_len(), before);

    app.run("prefs.reset", json!({"path": PATH})).unwrap();
    key(&mut app, Key::ArrowLeft, Modifiers::NONE);
    assert_eq!(app.session.tools.brush.angle, 1.0);
    assert_eq!(app.session.active().unwrap().history.past_len(), before);
}

#[test]
fn saved_opt_out_preserves_move_arrow_keys() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.load_prefs_json(r#"{"tools": {}}"#).unwrap();
    assert!(app.session.prefs().tools.arrow_keys_rotate_brush_tip, "older settings keep rotation on");
    app.session.load_prefs_json(r#"{"tools": {"arrowKeysRotateBrushTip": false}}"#).unwrap();
    assert!(!app.session.prefs().tools.arrow_keys_rotate_brush_tip);
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(8, 8, 24, 24), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].clear_pending();
    app.ui.tool = Tool::Move;
    move_to(&mut app, [32.0, 32.0], Modifiers::NONE);
    let before = app.session.active().unwrap().history.past_len();

    key(&mut app, Key::ArrowRight, Modifiers::NONE);
    let st = app.session.active().unwrap();
    let bounds = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().content_bounds();
    assert_eq!(bounds, Rect::new(9, 8, 25, 24));
    assert_eq!(st.history.past_len(), before + 1);
}
