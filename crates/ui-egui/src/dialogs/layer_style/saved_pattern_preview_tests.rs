//! #23536: the library holds a saved pattern larger than its preview as a small preview and reads the full pixels
//! from the preset store when the pattern is used. The dialog's canvas preview applies the style in a scratch session
//! that has no preset store, so a Pattern Overlay of such a pattern has to bring the full pattern with it.
use photocraft_engine::preset_store::{MemBackend, PresetStoreExt as _, open as open_store};
use serde_json::json;

use super::tests::{draft, edit, first_of};
use super::{EffectKind, StyleValue, open, preview_document};
use crate::PhotocraftApp;

/// A session with the in-memory preset store `backend` attached.
fn session_on(backend: &MemBackend) -> photocraft_engine::Session {
    let mut s = photocraft_engine::Session::new();
    assert!(s.attach_preset_store(open_store(Box::new(backend.clone()))).is_empty());
    s
}

/// An app restarted on a store that holds "Big", a 300 x 200 pattern saved by an earlier session, with a 32 px
/// document whose filled layer is active. Returns the app and the pattern's id.
fn app_with_saved_pattern() -> (Box<PhotocraftApp>, String) {
    let backend = MemBackend::default();
    let mut earlier = session_on(&backend);
    earlier.execute("file.new", json!({"width": 300, "height": 200})).unwrap();
    earlier.execute("edit.definePattern", json!({"name": "Big"})).unwrap();

    let mut app = PhotocraftApp::new(session_on(&backend), crate::Services::default());
    let held = app.session.patterns.items.iter().find(|p| p.name == "Big").expect("the saved pattern is in the library");
    assert!(held.width < 300, "the library holds the saved pattern as a preview");
    let id = held.id.clone();
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#000000"})).unwrap();
    (app, id)
}

#[test]
fn the_canvas_preview_paints_a_saved_pattern_at_full_size() {
    let (mut app, pattern) = app_with_saved_pattern();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    let dialog = open(&mut app, Some(EffectKind::PatternOverlay.key())).unwrap();
    let overlay = first_of(&app, dialog, EffectKind::PatternOverlay);
    edit(&mut app, dialog, |d| d.set_param(overlay, "pattern", StyleValue::Text(pattern.clone())));
    assert!(draft(&app, dialog).style.effect(overlay).is_some());

    let (shown, _) = preview_document(&app).expect("the preview renders with the saved pattern");
    assert!(
        shown.layer(layer).unwrap().effects.items.iter().any(|e| matches!(e, photocraft_doc::Effect::PatternOverlay { id, .. } if *id == pattern)),
        "the preview's layer carries the overlay",
    );
    let used = shown.patterns.iter().find(|p| p.id == pattern).expect("the preview document holds the pattern");
    let held = app.session.patterns.items.iter().find(|p| p.id == pattern).unwrap();
    assert!(used.width > held.width, "the preview paints the full pattern, not the library's small copy");
    assert!(app.session.active().unwrap().doc.patterns.iter().all(|p| p.id != pattern), "the document is untouched");
}
