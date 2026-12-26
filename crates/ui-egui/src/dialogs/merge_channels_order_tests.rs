//! #32095: Merge Channels… fills its channels with the matching documents in the order they were opened, whichever
//! document is active, as the reference does. After Split Channels that is the channel order, so OK with the defaults
//! gives the source image back; `channel.merge` without `documents` picks the same documents.

use serde_json::json;

use super::merge_channels_ui;
use crate::PhotocraftApp;

/// A flattened 8 × 8 document in `mode` filled with one colour, and its composite's first pixel.
fn source(mode: &str) -> (Box<PhotocraftApp>, [f32; 4]) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 8, "height": 8, "mode": mode})).unwrap();
    app.run("edit.fill", json!({"color": "#783cc8"})).unwrap();
    let px = composite(&app);
    (app, px)
}

fn composite(app: &PhotocraftApp) -> [f32; 4] {
    let doc = &app.session.active().unwrap().doc;
    photocraft_compose::render(doc, doc.bounds()).px[0]
}

fn close(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1.5 / 255.0)
}

#[test]
fn split_then_merge_with_the_defaults_gives_the_source_back() {
    for mode in ["rgb", "cmyk", "lab"] {
        // The defaults follow the opening order whichever split document is active: the last one, as after the
        // split, or the first.
        for active_first in [false, true] {
            let (mut app, before) = source(mode);
            app.run("channel.split", json!({})).unwrap();
            let count = app.session.documents().len();
            assert_eq!(app.session.active_index(), Some(count - 1), "{mode}: the last split document is active");
            if active_first {
                app.session.set_active(0);
            }
            let ctx = app.ctx().clone();
            let dialog = merge_channels_ui::open(&mut app).expect("Merge Channels opens");
            app.framework.dialogs.set_json_field(&ctx, dialog, "mode", json!(mode)).unwrap();
            crate::dialogs::confirm(&mut app, &ctx, dialog).unwrap_or_else(|e| panic!("{mode}: OK merges: {e}"));
            assert_eq!(app.session.documents().len(), 1, "{mode}: the sources closed");
            let after = composite(&app);
            assert!(close(before, after), "{mode} (active first: {active_first}): {before:?} came back as {after:?}");
        }
    }
}

#[test]
fn a_merge_without_documents_picks_them_in_the_same_order() {
    for mode in ["rgb", "cmyk", "lab"] {
        let (mut app, before) = source(mode);
        app.run("channel.split", json!({})).unwrap();
        app.session.set_active(1);
        app.run("channel.merge", json!({"mode": mode})).unwrap();
        let after = composite(&app);
        assert!(close(before, after), "{mode}: {before:?} came back as {after:?}");
    }
}
