//! #30275: Flame dialog and recorded-step editor check the effective path's length before opening.

use photocraft_doc::{Knot, NamedPath, Path, Subpath};
use photocraft_engine::render_cmds::{FLAME, FLAME_PATH_TOO_SHORT};
use serde_json::json;

use crate::PhotocraftApp;

fn straight_path(length: f64) -> Path {
    Path {
        subpaths: vec![Subpath { knots: vec![Knot::corner(10.0, 40.0), Knot::corner(10.0 + length, 40.0)], closed: false, ..Default::default() }],
        ..Default::default()
    }
}

fn app_with_paths(work_len: f64) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 120, "height": 120})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paths", |doc, _| {
            doc.work_path = Some(straight_path(work_len));
            doc.paths.push(NamedPath { name: "Long".into(), path: straight_path(80.0), psd_raw: None, symmetry: None });
            doc.paths.push(NamedPath { name: "Short".into(), path: straight_path(20.0), psd_raw: None, symmetry: None });
            Ok(())
        })
        .unwrap();
    app
}

#[test]
fn recorded_flame_editor_checks_recorded_path_instead_of_work_path() {
    // Work path is 30 px (< 50 px), so ordinary menu open and a step without `path` are refused,
    // while a recorded step targeting the 80 px saved path opens its editor.
    let mut app = app_with_paths(30.0);
    assert_eq!(crate::dialogs::filter_dialog::open(&mut app, FLAME).unwrap_err(), FLAME_PATH_TOO_SHORT);
    assert_eq!(crate::panels::actions::open_recorded_editor(&mut app, FLAME, &json!({})).unwrap_err(), FLAME_PATH_TOO_SHORT);
    let dialog = crate::panels::actions::open_recorded_editor(&mut app, FLAME, &json!({"path": "Long"})).unwrap();
    let ctx = app.ctx().clone();
    let _ = crate::dialogs::cancel(&mut app, &ctx, dialog);

    // Work path is 80 px (>= 50 px), so ordinary menu open succeeds, while a recorded step
    // targeting the 20 px saved path is refused.
    let mut app = app_with_paths(80.0);
    let dialog = crate::dialogs::filter_dialog::open(&mut app, FLAME).unwrap();
    let ctx = app.ctx().clone();
    let _ = crate::dialogs::cancel(&mut app, &ctx, dialog);
    assert_eq!(crate::panels::actions::open_recorded_editor(&mut app, FLAME, &json!({"path": "Short"})).unwrap_err(), FLAME_PATH_TOO_SHORT);
}
