//! The open-time dialog's Synchronize, Copy and Paste: what they give the other filmstrip raws reaches the raws the app
//! holds (which Open opens them with), and a copy outlives the raw it was made on.

use craft::imaging::raw::RawDevelopSettings as CameraRaw;
use serde_json::{Value, json};

use super::{PhotocraftApp, filmstrip, menu};

/// An app that opens raws into the open-time dialog's filmstrip, and a small raw file.
fn raw_app() -> (Box<PhotocraftApp>, Vec<u8>) {
    use photocraft_raw::testgen::{DngSpec, mosaic, scene};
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
pub(super) fn three_raws() -> (Box<PhotocraftApp>, egui::Context) {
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
pub(super) fn ui(app: &mut PhotocraftApp, ctx: &egui::Context, request: Value) -> Result<Value, String> {
    let reply = menu(app, ctx, "filter.cameraRaw", &json!({ "ui": request })).expect("RAW Develop answers");
    for _ in 0..3 {
        crate::canvas::testing::frame(app);
    }
    reply
}

/// The settings filmstrip raw `index` keeps.
pub(super) fn kept(app: &PhotocraftApp, index: usize) -> Option<CameraRaw> {
    app.raw_shelf.get(index).and_then(|held| held.kept.as_ref()).map(|(settings, _)| settings.clone())
}

/// The settings RAW Develop shows.
pub(super) fn shown(app: &PhotocraftApp) -> CameraRaw {
    super::settings(app).cloned().expect("RAW Develop is open")
}

#[test]
fn sync_gives_the_held_raws_the_ticked_groups() {
    let (mut app, ctx) = three_raws();
    ui(&mut app, &ctx, json!({"set": {"exposure": 1.5, "temperature": 30.0}})).unwrap();
    let reply = ui(&mut app, &ctx, json!({"set": {"select": [2]}})).unwrap();
    assert_eq!(reply["settingsMenu"]["syncSettings"], json!(true), "two raws selected: Sync Settings is enabled: {}", reply["settingsMenu"]);

    ui(&mut app, &ctx, json!({"set": {"syncSettings": ["light"]}})).unwrap();
    let third = kept(&app, 2).expect("the selected raw takes the sync");
    assert_eq!(third.exposure, 1.5, "the synced group reaches the held raw");
    assert_eq!(third.temperature, 0.0, "a group not named stays the raw's own");
    assert_eq!(kept(&app, 1), None, "the raw not selected is left alone");

    ui(&mut app, &ctx, json!({"undo": true})).unwrap();
    assert_eq!(kept(&app, 2).map(|s| s.exposure), Some(0.0), "one undo takes the sync back on the held raw");
    ui(&mut app, &ctx, json!({"redo": true})).unwrap();
    assert_eq!(kept(&app, 2).map(|s| s.exposure), Some(1.5), "redo gives it back");
}

#[test]
fn copy_on_one_raw_pastes_onto_the_next_shown() {
    let (mut app, ctx) = three_raws();
    let reply = ui(&mut app, &ctx, json!({"set": {"exposure": -1.0}})).unwrap();
    assert_eq!(reply["settingsMenu"]["pasteSettings"], json!(false), "Paste is disabled until something is copied");
    ui(&mut app, &ctx, json!({"set": {"copySettings": true}})).unwrap();

    ui(&mut app, &ctx, json!({"set": {"show": 1}})).unwrap();
    assert_eq!(shown(&app).exposure, 0.0);
    ui(&mut app, &ctx, json!({"set": {"pasteSettings": true}})).unwrap();
    assert_eq!(shown(&app).exposure, -1.0, "the copy pastes onto the raw shown next");
}

#[test]
fn a_group_raw_develop_has_no_settings_for_is_refused() {
    let (mut app, ctx) = three_raws();
    ui(&mut app, &ctx, json!({"set": {"select": [1]}})).unwrap();
    let refused = ui(&mut app, &ctx, json!({"set": {"syncSettings": ["masks"]}}));
    assert!(refused.as_ref().is_err_and(|e| e.contains("Masking")), "{refused:?}");
    assert_eq!(kept(&app, 1), None, "and nothing was synced");
}
