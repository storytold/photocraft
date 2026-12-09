//! The open-time dialog with several raws selected in its filmstrip: an edit reaches each selected raw, one undo
//! takes it back on each, and Open opens only the selected raws.

use craft::imaging::raw::RawDevelopSettings as CameraRaw;
use serde_json::{Value, json};

use super::{PhotocraftApp, filmstrip, menu};

/// An app that opens raws into the open-time dialog's filmstrip, and a small raw file.
fn raw_app() -> (Box<PhotocraftApp>, Vec<u8>) {
    use photocraft_raw::testgen::{DngSpec, mosaic, scene};
    // The same turn as the other raw-open fixtures, so a parallel test's open cannot evict this one's decode.
    super::tests::hold_raw_open_turn();
    let services = crate::Services {
        import: Some(Box::new(|name: &str, b: &[u8], opts: &photocraft_io::ImportOptions| {
            photocraft_io::import_with_options(name, b, opts).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string())
        })),
        ..Default::default()
    };
    let (w, h) = (48, 32);
    let mut spec = DngSpec::cfa(w, h, mosaic(&scene(w, h), w, [0, 1, 1, 2], 0, 30000));
    spec.as_shot_neutral = Some([0.5, 1.0, 0.7]);
    (PhotocraftApp::new(photocraft_engine::Session::new(), services), spec.build())
}

/// Three raws in the filmstrip, the first shown.
fn three_raws() -> (Box<PhotocraftApp>, egui::Context) {
    let (mut app, dng) = raw_app();
    let ctx = app.ctx().clone();
    for name in ["one.dng", "two.dng", "three.dng"] {
        app.open_bytes(name, &dng).unwrap();
    }
    assert_eq!(app.raw_shelf.len(), 3);
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    (app, ctx)
}

/// A RAW Develop control request, then frames so the workspace reports what it did and the app takes it.
fn ui(app: &mut PhotocraftApp, ctx: &egui::Context, request: Value) -> Value {
    let reply = menu(app, ctx, "filter.cameraRaw", &json!({ "ui": request })).expect("RAW Develop answers").expect("the request applies");
    for _ in 0..3 {
        crate::canvas::testing::frame(app);
    }
    reply
}

/// The settings filmstrip raw `index` keeps.
fn kept(app: &PhotocraftApp, index: usize) -> Option<CameraRaw> {
    app.raw_shelf.get(index).and_then(|held| held.kept.as_ref()).map(|(settings, _)| settings.clone())
}

#[test]
fn an_edit_with_several_selected_reaches_each_and_one_undo_takes_it_back() {
    let (mut app, ctx) = three_raws();
    ui(&mut app, &ctx, json!({"set": {"select": [1]}}));
    let before = picture(&app, 1);
    ui(&mut app, &ctx, json!({"set": {"exposure": 2.0}}));
    assert_eq!(kept(&app, 1).map(|s| s.exposure), Some(2.0), "the selected raw takes the edit");
    assert_eq!(kept(&app, 2), None, "the raw not selected is left alone");
    assert!(picture(&app, 1).is_some() && picture(&app, 1) != before, "its tile shows a new picture");

    ui(&mut app, &ctx, json!({"undo": true}));
    assert_eq!(kept(&app, 1).map(|s| s.exposure), Some(0.0), "one undo takes it back on the other raw too");
    ui(&mut app, &ctx, json!({"redo": true}));
    assert_eq!(kept(&app, 1).map(|s| s.exposure), Some(2.0));

    // Shown, the raw has the settings the edit gave it.
    ui(&mut app, &ctx, json!({"set": {"show": 1}}));
    let shown = super::settings(&app).cloned().expect("RAW Develop is open");
    assert_eq!(shown.exposure, 2.0);
}

#[test]
fn open_opens_only_the_selected_raws_with_the_edit() {
    let (mut app, ctx) = three_raws();
    let names: Vec<String> = app.raw_shelf.iter().map(|held| held.raw.name.clone()).collect();
    ui(&mut app, &ctx, json!({"set": {"select": [2]}}));
    // The edit and Open in one request: Open reads the other raw's settings before any frame reports them.
    let reply = ui(&mut app, &ctx, json!({"set": {"exposure": 1.0}, "commit": true}));
    let opened = reply.pointer("/result/opened").or_else(|| reply.get("opened")).and_then(Value::as_array).map(Vec::len);
    assert_eq!(opened, Some(2), "{reply}");
    assert!(app.raw_shelf.is_empty() && app.raw.is_none());
    let open: Vec<String> = app.session.documents().iter().map(|st| st.doc.name.clone()).collect();
    assert_eq!(open.len(), 2, "the raw not selected is closed: {open:?}");
    assert!(!open.iter().any(|name| name.contains(names[1].trim_end_matches(".dng"))), "{open:?}");
    let third = app.session.documents().iter().find(|st| st.doc.name.contains("three")).expect("the selected third raw opened");
    let first = app.session.documents().iter().find(|st| st.doc.name.contains("one")).expect("the shown raw opened");
    assert!(mean(&third.doc) > 0.0 && (mean(&third.doc) - mean(&first.doc)).abs() < 1e-3, "both open with the same Exposure");
}

/// The picture filmstrip tile `index` shows.
fn picture(app: &PhotocraftApp, index: usize) -> Option<egui::TextureId> {
    super::hosted(app)?.workspace().filmstrip().get(index)?.picture.map(|picture| picture.id)
}

/// The mean of the red channel of a document's first pixel layer.
fn mean(doc: &photocraft_doc::Document) -> f32 {
    let Some(surf) = doc.layers.iter().find_map(|l| l.surface()) else { return 0.0 };
    let area = doc.bounds();
    let mut sum = 0.0f32;
    let mut n = 0.0f32;
    for y in (area.y0..area.y1).step_by(4) {
        for x in (area.x0..area.x1).step_by(4) {
            sum += surf.rgba(x, y)[0];
            n += 1.0;
        }
    }
    sum / n.max(1.0)
}
