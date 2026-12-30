//! #30960: choose linked placement at release, before the queued drop is processed.
use super::*;
use egui::Modifiers;
use photocraft_doc::{LayerContent, SmartSource};
use serde_json::json;

fn canvas() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app
}

#[test]
fn alt_at_release_links_the_same_placement_even_after_the_key_is_up() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("drop.png");
    let mut source = photocraft_engine::Session::new();
    source.execute("file.new", json!({"width": 70, "height": 25, "background": "white"})).unwrap();
    let png = photocraft_io::export(&source.active().unwrap().doc, "drop.png", &Default::default()).unwrap();
    std::fs::write(&path, png.bytes).unwrap();
    let mut plain = None;
    for mods in [Modifiers::NONE, Modifiers::SHIFT, Modifiers::CTRL, Modifiers::ALT] {
        let mut app = canvas();
        let ctx = app.ctx().clone();
        let mut file = OsFile::default();
        file.path = Some(path.clone());
        ctx.input_mut(|i| i.modifiers = mods);
        app.open_dropped(&ctx, vec![file], DropTo::Canvas { at: None });
        ctx.input_mut(|i| i.modifiers = Modifiers::NONE);
        app.place_next_dropped(&ctx);
        let transform = app.ui.transform.as_ref().expect("in Free Transform");
        assert_eq!(transform.made, Some(crate::state::MadeLayer::Place));
        let state = *transform.session.state();
        assert_eq!(*plain.get_or_insert(state), state);
        crate::transform_tool::commit(&mut app);
        let st = app.session.active().unwrap();
        let LayerContent::Smart(sm) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("expected smart object") };
        if mods.alt {
            assert!(matches!(&sm.source, SmartSource::Linked { path: p } if std::path::Path::new(p) == path));
            assert_eq!(st.history.undo_label(), Some("Place Linked Smart Object"));
        } else {
            assert!(matches!(sm.source, SmartSource::Embedded { .. }));
            assert_eq!(st.history.undo_label(), Some("Place Embedded Smart Object"));
        }
    }
}

#[test]
fn pathless_alt_drop_warns_before_the_browser_reads_the_file() {
    let mut app = canvas();
    let ctx = app.ctx().clone();
    app.drop_canvas_rect = Some(egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(200.0, 200.0)));
    app.services.cursor_pos = Some(Box::new(|_| Some(egui::pos2(100.0, 100.0))));
    ctx.input_mut(|i| i.modifiers = Modifiers::ALT);
    assert_eq!(app.dropped_on_canvas(&ctx, &["drop.png".into()]).0, [true]);
    assert!(app.ui.status.contains("without a path") && app.ui.status.contains("embed"));
}
