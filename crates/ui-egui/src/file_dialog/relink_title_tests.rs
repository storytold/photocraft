//! The Relink picker names the current file even if it cannot be opened (#31759).

use std::path::Path;
use std::sync::Arc;

use craft::host::{PickRequest, ScriptedFiles};
use photocraft_doc::{LayerContent, SmartSource};
use serde_json::json;

use crate::{PhotocraftApp, Services, menus};

pub(super) fn request(document: &Path, recent: &Path, link: Option<&str>) -> PickRequest {
    request_with(document, recent, link, None)
}

/// The Relink picker's request; `item` is a PSD linked-layer record of that kind and file name that
/// the link's uuid names.
fn request_with(document: &Path, recent: &Path, link: Option<&str>, item: Option<(&[u8; 4], &str)>) -> PickRequest {
    let files = Arc::new(ScriptedFiles::held());
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services { files: Some(files.clone()), ..Default::default() });
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.session.active_mut().unwrap().path = Some(document.to_string_lossy().into_owned());
    *app.ui.recent_files = vec![recent.to_string_lossy().into_owned()];
    if let Some(path) = link {
        app.session
            .edit("Set link", |doc, active| {
                if let Some((kind, name)) = item {
                    let mut data = photocraft_io::linked::encode_linked_file(&photocraft_io::linked::LinkedFile {
                        uuid: path.into(),
                        file_name: name.into(),
                        bytes: vec![1; 4],
                    });
                    data[8..12].copy_from_slice(kind);
                    doc.metadata.psd_global_blocks.push((*b"8BIM", *b"lnk2", Arc::new(data)));
                }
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

#[test]
fn an_external_psd_item_is_named_by_its_file_name_and_starts_in_the_recent_folder() {
    let dir = tempfile::tempdir().unwrap();
    let doc = dir.path().join("poster.pcraft");
    let recent_dir = dir.path().join("recent");
    std::fs::create_dir(&recent_dir).unwrap();
    let recent = recent_dir.join("last.pcraft");
    for kind in [b"liFE", b"liFA"] {
        let picked = request_with(&doc, &recent, Some("uuid-1"), Some((kind, "logo.png")));
        assert_eq!(picked.title.as_deref(), Some("Replace logo.png"));
        assert_eq!(picked.directory.as_deref(), Some(recent_dir.as_path()), "not the document's folder");
    }
    let nameless = request_with(&doc, &recent, Some("uuid-1"), Some((b"liFE", "")));
    assert_eq!(nameless.title.as_deref(), Some("Replace File"));
    assert_eq!(nameless.directory.as_deref(), Some(recent_dir.as_path()));
    // An embedded item is no external file.
    assert_eq!(request_with(&doc, &recent, Some("uuid-1"), Some((b"liFD", "logo.png"))).title.as_deref(), Some("Replace File"));
}
