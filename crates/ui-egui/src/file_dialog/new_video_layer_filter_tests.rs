use super::*;
use crate::{Services, menus};
use craft::host::ScriptedFiles;
use std::sync::Arc;

#[test]
fn the_type_list_starts_unrestricted_and_excludes_presets_and_unsupported_media() {
    let req = filters::footage_types(PickRequest::new(PickKind::Open, "file"));
    assert_eq!(req.filters[0].extensions, ["*"]);
    let offers = |ext: &str| req.filters[1..].iter().flat_map(|f| &f.extensions).any(|e| e == ext);
    for ext in ["gif", "webp", "tif", "psd", "png", "cin", "exr", "dng"] {
        assert!(offers(ext), "{ext}");
    }
    for ext in ["abr", "grd", "asl", "pat", "aco", "act", "ase", "kys", "atn", "raw", "mov", "mp4", "wav"] {
        assert!(!offers(ext), "{ext}");
    }
}

#[test]
fn new_video_layer_allows_unknown_extensions_and_keeps_open_separate() {
    let files = Arc::new(ScriptedFiles::held());
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services { files: Some(files.clone()), ..Default::default() });
    app.run("file.new", json!({"width":8,"height":8})).unwrap();
    let ctx = app.ctx().clone();
    menus::invoke(&mut app, &ctx, "layer.videoLayers.newVideoLayerFromFile", json!({})).unwrap();
    let req = files.requests().pop().unwrap();
    assert_eq!(req.kind, PickKind::Open);
    if cfg!(any(target_os = "macos", target_arch = "wasm32")) {
        assert!(req.filters.is_empty());
    } else {
        assert_eq!(req.filters[0].extensions, ["*"]);
    }
    files.answer(Picked::Cancelled).unwrap();
    app.poll_file_dialog();
    app.open_dialog_file().unwrap();
    let open = files.requests().pop().unwrap();
    assert!(open.filters.iter().flat_map(|f| &f.extensions).any(|e| e == "abr"));
}
