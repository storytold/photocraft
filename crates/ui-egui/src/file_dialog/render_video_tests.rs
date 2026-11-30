//! File › Export › Render Video's format dialog: the frames' file type, then the folder.

use super::*;
use crate::dialogs::render_video_ui::{KEY, format};

/// The open format dialog.
fn format_dialog(app: &PhotocraftApp) -> Option<DialogId> {
    let id = dialog_id(KEY);
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).map(|_| id)
}

/// Render Video from the menu: the format dialog first (no folder asked yet); OpenEXR and OK ask
/// for the folder, which gets OpenEXR frames; the dialog opens at OpenEXR next time.
#[test]
fn render_video_asks_the_format_then_the_folder_and_writes_exr_frames() {
    let (mut app, files, _) = app();
    let ctx = egui::Context::default();
    menus::invoke(&mut app, &ctx, "file.export.renderVideo", json!({})).unwrap();
    crate::dialogs::testing::show(&mut app);
    let id = format_dialog(&app).expect("the format dialog is open");
    assert!(!app.file_dialog_open(), "no folder asked before the format");
    app.framework.dialogs.set_json_field(&ctx, id, "format", json!("exr")).unwrap();
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert!(format_dialog(&app).is_none());
    assert_eq!(last_request(&files).kind, PickKind::Folder);

    let out = tempfile::tempdir().unwrap();
    answer(&files, Picked::Paths(vec![out.path().to_path_buf()]));
    app.poll_file_dialog();
    assert!(!app.ui.status_error, "{}", app.ui.status);
    let written: Vec<PathBuf> = std::fs::read_dir(out.path()).unwrap().map(|e| e.unwrap().path()).collect();
    assert!(!written.is_empty() && written.iter().all(|p| p.extension().is_some_and(|e| e == "exr")), "{written:?}");
    let bytes = std::fs::read(&written[0]).unwrap();
    assert!(photocraft_io::import("frame.exr", &bytes).is_ok(), "a frame reads back as OpenEXR");

    menus::invoke(&mut app, &ctx, "file.export.renderVideo", json!({})).unwrap();
    crate::dialogs::testing::show(&mut app);
    let id = format_dialog(&app).expect("the format dialog opens again");
    let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().clone();
    assert_eq!(format(&fields), Some("exr"), "the format last used is remembered");
}

/// Cancel asks for no folder and writes nothing.
#[test]
fn cancelling_the_format_dialog_asks_for_no_folder() {
    let (mut app, _, _) = app();
    let ctx = egui::Context::default();
    menus::invoke(&mut app, &ctx, "file.export.renderVideo", json!({})).unwrap();
    crate::dialogs::testing::show(&mut app);
    let id = format_dialog(&app).expect("the format dialog is open");
    crate::dialogs::testing::cancel(&mut app, id).unwrap();
    assert!(format_dialog(&app).is_none());
    assert!(!app.file_dialog_open());
}
