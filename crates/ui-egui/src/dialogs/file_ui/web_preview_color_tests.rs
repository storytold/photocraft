//! #26492: Save for Web's preview colour list changes only the preview panes. A new entry asks for new pictures, an
//! entry the panes do not simulate says so in the status line, and the written file is the same whichever is chosen.

use super::super::tests::{app, pass, set_option};
use super::*;
use craft::ui::patterns::form_dialogs::SAVE_PATH_KEY;

/// Saves the open dialog `id` to `path`, as Save… with the picker's answer and then OK do.
fn save(app: &mut PhotocraftApp, id: DialogId, path: &std::path::Path) {
    app.framework.dialogs.get_mut_by_id::<HostedSaveForWeb>(id).expect("Save for Web is open").answer_path(SAVE_PATH_KEY, path.to_path_buf());
    pass(app);
    let ctx = app.ctx().clone();
    if app.framework.dialogs.get_by_id::<HostedSaveForWeb>(id).is_some() {
        crate::dialogs::confirm(app, &ctx, id).expect("OK needs the path answered");
    }
    take(app, &ctx);
}

#[test]
fn the_written_file_is_the_same_whichever_preview_color_is_chosen() {
    let mut app = app();
    let dir = std::env::temp_dir().join(format!("pc-web-preview-color-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut written = Vec::new();
    for (i, color) in WebPreviewColor::ALL.into_iter().enumerate() {
        let id = open_web(&mut app).expect("an open document");
        set_option(&mut app, id, "format", json!(WebFormat::Png24));
        set_option(&mut app, id, "previewColor", json!(color));
        let chosen = app.framework.dialogs.get_by_id::<HostedSaveForWeb>(id).expect("Save for Web is open").current().preview_color;
        assert_eq!(chosen, color, "the dialog takes the entry");
        let path = dir.join(format!("preview-{i}.png"));
        save(&mut app, id, &path);
        written.push((color, std::fs::read(&path).expect("the file is written")));
    }
    let _ = std::fs::remove_dir_all(&dir);
    let (_, first) = &written[0];
    for (color, bytes) in &written {
        assert!(bytes == first, "the file written with {color:?} differs from the one written with Monitor Color");
    }
}

/// Whether the status line holds the notice of a preview colour the panes do not simulate.
fn notice_shown(app: &PhotocraftApp) -> bool {
    app.ui.status.contains("not simulated")
}

#[test]
fn a_new_entry_redraws_the_panes_and_one_not_simulated_says_so() {
    let mut app = app();
    let ctx = app.ctx().clone();
    let id = open_web(&mut app).expect("an open document");
    pass(&mut app);
    take(&mut app, &ctx);
    assert!(!notice_shown(&app), "Monitor Color, the default, is what the panes show");
    for color in WebPreviewColor::ALL {
        set_option(&mut app, id, "previewColor", json!(color));
        pass(&mut app);
        take(&mut app, &ctx);
        // The notice is set only from the panes the dialog asked for again, so seeing it means they are redrawn.
        match color {
            WebPreviewColor::LegacyMacintosh => {
                assert!(notice_shown(&app) && app.ui.status.contains("Legacy Macintosh"), "{color:?}: {}", app.ui.status);
            }
            WebPreviewColor::DocumentProfile => {
                assert!(notice_shown(&app) && app.ui.status.contains("Use Document Profile"), "{color:?}: {}", app.ui.status);
            }
            _ => assert!(!notice_shown(&app), "{color:?} is shown as chosen, and an earlier notice goes away: {}", app.ui.status),
        }
        assert!(!app.ui.status_error, "a notice, not an error");
    }
}
