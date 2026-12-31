//! #30962: a file dropped on a tool's button in the Tools panel does nothing, and the pointer says so. Beside the buttons it
//! opens.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use egui::accesskit::Role;
use egui::{Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::presets::PresetsExt as _;
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A dropped file that exists only as a path, as the desktop gives it.
#[derive(Debug)]
struct DroppedPath(PathBuf);

impl egui::DroppedFile for DroppedPath {
    fn path(&self) -> &Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        Err("a desktop drop is read from its path".into())
    }
}

/// The app's window with one document.
fn harness() -> H {
    let mut h = Harness::builder().with_size(vec2(1280.0, 1000.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let services = crate::Services {
            import: Some(Box::new(|name: &str, bytes: &[u8], opts: &photocraft_io::ImportOptions| {
                photocraft_io::import_with_options(name, bytes, opts).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string())
            })),
            ..Default::default()
        };
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), services);
        app.background_jobs = false;
        app.run("file.new", json!({"width": 32, "height": 24, "name": "first"})).unwrap();
        app
    });
    h.run_steps(4);
    h
}

/// Holds `file` over the window at `at` for a few passes, as the OS does while dragging, and returns the pointer's look;
/// then drops it there.
fn drop_at(h: &mut H, file: &Path, at: Pos2) -> egui::CursorIcon {
    h.event(egui::Event::PointerMoved(at));
    for _ in 0..3 {
        h.input_mut().hovered_files = vec![egui::HoveredFile { path: Some(file.to_path_buf()), mime: String::new() }];
        h.step();
    }
    let cursor = h.output().platform_output.cursor_icon;
    h.input_mut().hovered_files.clear();
    h.input_mut().dropped_files.push(Arc::new(DroppedPath(file.to_path_buf())));
    h.run_steps(3);
    cursor
}

/// The documents, the layers of the first and the swatches: all that a dropped picture or `.aco` can add to.
fn state(h: &H) -> (usize, usize, String) {
    let session = &h.state().session;
    let documents = session.documents();
    (documents.len(), documents[0].doc.layers.len(), serde_json::to_string(&session.presets().swatches).unwrap())
}

/// The tool's button in the Tools panel, the lowest of its name: the options bar shows the current tool on a button too.
fn button(h: &H, name: &str) -> egui::Rect {
    let named = |node: &egui_kittest::Node<'_>| node.accesskit_node().label().is_some_and(|label| label.starts_with(name));
    let rects = h.query_all_by_role(Role::Button).filter(named).map(|node| node.rect());
    rects.max_by(|a, b| a.top().total_cmp(&b.top())).unwrap_or_else(|| panic!("no button {name}"))
}

/// Two pictures and a swatch file.
fn files() -> (tempfile::TempDir, [PathBuf; 3]) {
    let folder = tempfile::tempdir().unwrap();
    let files = ["photo.png", "second.png", "colours.aco"].map(|name| folder.path().join(name));
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 8, "height": 6, "background": "white"})).unwrap();
    let picture = photocraft_io::export(&s.active().unwrap().doc, "png", &Default::default()).unwrap().bytes;
    std::fs::write(&files[0], &picture).unwrap();
    std::fs::write(&files[1], &picture).unwrap();
    // Version 1 with one RGB swatch.
    std::fs::write(&files[2], [0, 1, 0, 1, 0, 0, 255, 255, 0, 0, 0, 0, 0, 0]).unwrap();
    (folder, files)
}

#[test]
fn a_file_dropped_on_a_tool_does_nothing() {
    let (_folder, files) = files();
    let mut h = harness();
    let before = state(&h);
    for name in ["Move Tool", "Zoom Tool"] {
        let at = button(&h, name).center();
        for file in &files {
            assert_eq!(drop_at(&mut h, file, at), egui::CursorIcon::NotAllowed, "{name} {at:?}");
            assert_eq!(state(&h), before, "{name} {file:?}");
        }
        let ctx = h.ctx.clone();
        assert!(h.state_mut().dropped_on_tab_strip(&ctx), "the web shell leaves it to the framework");
    }
}

#[test]
fn a_file_dropped_beside_the_tools_opens() {
    let (_folder, [first, second, _]) = files();
    let mut h = harness();
    let ctx = h.ctx.clone();
    // Under the last button of the panel, and on the options bar.
    let last = h.query_all_by_role(Role::Button).map(|node| node.rect()).filter(|rect| rect.right() < 60.0).fold(0.0f32, |low, rect| low.max(rect.bottom()));
    let below = Pos2::new(button(&h, "Move Tool").center().x, last + 40.0);
    for (at, picture, documents) in [(below, first, 2), (Pos2::new(900.0, 50.0), second, 3)] {
        assert_eq!(h.state_mut().drop_to(&ctx, Some(at)), crate::file_open::DropTo::Window, "{at:?}");
        assert_ne!(drop_at(&mut h, &picture, at), egui::CursorIcon::NotAllowed);
        assert_eq!(state(&h).0, documents, "{at:?}");
    }
}
