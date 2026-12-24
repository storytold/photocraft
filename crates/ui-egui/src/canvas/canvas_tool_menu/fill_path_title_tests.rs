//! #29254: Fill Subpath… on one selected subpath opens a dialog titled "Fill Subpath", as in the reference; the whole
//! path keeps "Fill Path", and so do several subpaths (not measured). The History state is "Fill Path" either way.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;

/// A document with a Work Path of two closed squares, one per subpath.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 120})).unwrap();
    app.run("layer.new.layer", json!({"name": "Paint"})).unwrap();
    let square = |x: i32| json!({"closed": true, "knots": [[x, 20], [x + 60, 20], [x + 60, 80], [x, 80]]});
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [square(20), square(110)]}})).unwrap();
    app
}

/// The open dialog drawn as the window shows it.
fn harness(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    let ctx = app.ctx().clone();
    let mut h = Harness::builder()
        .with_size(egui::vec2(900.0, 700.0))
        .with_context(ctx)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    h
}

/// Fill Path's dialog for `subpaths` of the Work Path (the whole path for `None`), its title, and the History state OK
/// adds.
fn title_and_step(subpaths: Option<&[usize]>) -> (bool, bool, String) {
    let mut app = app();
    match subpaths {
        Some(subpaths) => super::open_subpaths(&mut app, "path.fill", "work", subpaths, false),
        None => super::open(&mut app, "path.fill", "work"),
    }
    let mut h = harness(app);
    let titled = |h: &Harness<'static, Box<PhotocraftApp>>, title: &str| h.query_all_by_label(title).next().is_some();
    let (subpath, path) = (titled(&h, "Fill Subpath"), titled(&h, "Fill Path"));
    h.get_by_label("OK").click();
    h.run_steps(4);
    let step = h.state().session.active().unwrap().history.entries().last().map(|e| e.to_string()).unwrap_or_default();
    (subpath, path, step)
}

#[test]
fn one_subpath_is_titled_fill_subpath() {
    assert_eq!(title_and_step(Some(&[1])), (true, false, "Fill Path".to_string()), "titled Fill Subpath, step Fill Path");
}

#[test]
fn the_whole_path_stays_fill_path() {
    assert_eq!(title_and_step(None), (false, true, "Fill Path".to_string()));
}

#[test]
fn several_subpaths_keep_fill_path() {
    assert_eq!(title_and_step(Some(&[0, 1])), (false, true, "Fill Path".to_string()), "not measured: today's title");
}
