//! A file dropped on the status bar is placed in the document, like a drop on the canvas (#30963).

use std::sync::Arc;

use egui::vec2;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;

/// A dropped file that exists only as a path, as the desktop gives it.
#[derive(Debug)]
struct DroppedPath(std::path::PathBuf);

impl egui::DroppedFile for DroppedPath {
    fn path(&self) -> &std::path::Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        Err("a desktop drop is read from its path".into())
    }
}

#[test]
fn a_file_dropped_on_the_status_bar_is_placed_in_the_document() {
    let dir = std::env::temp_dir().join(format!("photocraft-status-drop-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut source = photocraft_engine::Session::new();
    source.execute("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    let file = dir.join("photo.png");
    std::fs::write(&file, photocraft_io::export(&source.active().unwrap().doc, "p.png", &Default::default()).unwrap().bytes).unwrap();

    let mut h: Harness<'static, Box<PhotocraftApp>> = Harness::builder().with_size(vec2(1280.0, 800.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let services = crate::Services {
            import: Some(Box::new(|name: &str, bytes: &[u8], opts: &photocraft_io::ImportOptions| {
                photocraft_io::import_with_options(name, bytes, opts).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string())
            })),
            ..Default::default()
        };
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), services);
        app.run("file.new", json!({"width": 320, "height": 240, "name": "doc.png"})).unwrap();
        app
    });
    h.run_steps(4);
    assert!(crate::panels::status_bar::shown(h.state()));
    let canvas = h.state().drop_canvas_rect.expect("the canvas is shown");
    // The bar runs along the bottom of the window, under the canvas.
    let at = egui::pos2(canvas.center().x, h.ctx.content_rect().bottom() - 4.0);
    let layers = h.state().session.active().unwrap().doc.layers.len();

    h.event(egui::Event::PointerMoved(at));
    h.input_mut().hovered_files = vec![egui::HoveredFile { path: Some(file.clone()), mime: "image/png".into() }];
    h.step();
    h.input_mut().hovered_files.clear();
    h.input_mut().dropped_files.push(Arc::new(DroppedPath(file)));
    h.run_steps(3);
    let started = std::time::Instant::now();
    while h.state().session.active().unwrap().doc.layers.len() == layers && started.elapsed() < std::time::Duration::from_secs(30) {
        h.step();
    }
    assert_eq!(h.state().session.documents().len(), 1, "no document is opened");
    assert_eq!(h.state().session.active().unwrap().doc.layers.len(), layers + 1, "the file is placed as a layer");
    let _ = std::fs::remove_dir_all(&dir);
}
