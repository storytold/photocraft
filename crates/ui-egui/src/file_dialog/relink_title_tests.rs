//! The Relink picker names the current file even if it cannot be opened (#31759).

use std::path::Path;
use std::sync::Arc;

use craft::host::{PickRequest, ScriptedFiles};
use photocraft_doc::{LayerContent, SmartSource};
use serde_json::json;

use crate::{PhotocraftApp, Services, menus};

pub(super) fn request(document: &Path, recent: &Path, link: Option<&str>) -> PickRequest {
    let files = Arc::new(ScriptedFiles::held());
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services { files: Some(files.clone()), ..Default::default() });
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.session.active_mut().unwrap().path = Some(document.to_string_lossy().into_owned());
    *app.ui.recent_files = vec![recent.to_string_lossy().into_owned()];
    if let Some(path) = link {
        app.session
            .edit("Set link", |doc, active| {
                let LayerContent::Smart(sm) = &mut doc.layer_mut(active.unwrap()).unwrap().content else { panic!("a smart object") };
                sm.source = SmartSource::Linked { path: path.into() };
                Ok(())
            })
            .unwrap();
    }
    let ctx = app.ctx().clone();
    menus::invoke(&mut app, &ctx, "layer.smartObjects.relinkToFile", json!({})).unwrap();
    files.requests().pop().expect("Relink to File picker")
}

#[test]
fn the_title_names_only_an_external_file() {
    let doc = Path::new("poster.pcraft");
    assert_eq!(request(doc, doc, None).title.as_deref(), Some("Replace File"));
    for path in ["assets/missing.png", r"assets\missing.png"] {
        assert_eq!(request(doc, doc, Some(path)).title.as_deref(), Some("Replace missing.png"));
    }
}
