//! The file types of the Displace map picker (#29518).

use std::sync::Arc;

use craft::host::{FileFilter, Picked, ScriptedFiles};
use serde_json::json;

use crate::{PhotocraftApp, Services};

#[test]
fn the_map_picker_lists_psd_maps_first() {
    let files = Arc::new(ScriptedFiles::answering([Picked::Cancelled]));
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services { files: Some(files.clone()), ..Default::default() });
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    let id = crate::dialogs::filter_dialog::open(&mut app, "filter.distort.displace").unwrap();
    let ctx = app.ctx().clone();
    let _ = crate::dialogs::confirm(&mut app, &ctx, id);
    for _ in 0..3 {
        crate::testing::run_ui(&ctx, Default::default(), |ui| crate::dialogs::run(&mut app, ui));
    }
    let request = files.requests().pop().expect("OK asks for the map");
    assert_eq!(request.filters.first(), Some(&FileFilter::new("PSD displacement maps", &["psd"])));
    // A map in another readable format can still be chosen; a preset library or headerless pixel bytes cannot.
    let other = request.filters.get(1).expect("a second file type");
    assert!(other.extensions.iter().any(|ext| ext == "png"));
    assert!(!other.extensions.iter().any(|ext| ext == "abr" || ext == "raw"));
}
