//! Local Windows editing-session actions. Pickers own the user's path choice,
//! and the existing worker and recovery prompt own decoding and fallback.

use std::path::{Path, PathBuf};

use craft::host::{PickRequest, Picked};
use photocraft_engine::handoff::editing_session::{PreparedEditingSession, checkpoint};
use photocraft_engine::jobs::Started;
use serde_json::{Value, json};

use crate::{PhotocraftApp, Recoverable, RecoveredDocument, SnapshotRecoveryOffer};

const EXTENSION: &str = "craftsession";
const WRITER: &str = concat!("PhotoCraft ", env!("CARGO_PKG_VERSION"));
pub(crate) const SAVE: &str = "file.saveEditingSession";
pub(crate) const OPEN: &str = "file.openEditingSession";

fn local_choice(app: &PhotocraftApp) -> Result<(), String> {
    if app.automation_input || app.programmatic_playback || app.session.authorize.is_some() {
        return Err(tl!("Choose the editing session file in PhotoCraft.").into());
    }
    Ok(())
}

fn chosen_path(picked: Picked) -> Result<PathBuf, String> {
    let path = match picked {
        Picked::Paths(mut paths) if paths.len() == 1 => paths.pop(),
        Picked::Saved { path, .. } => Some(path),
        _ => None,
    }
    .ok_or_else(|| tl!("Choose one PhotoCraft editing-session file.").to_string())?;
    if !path.extension().and_then(|extension| extension.to_str()).is_some_and(|extension| extension.eq_ignore_ascii_case(EXTENSION)) {
        return Err(tl!("Choose a .craftsession file.").into());
    }
    Ok(path)
}

pub(crate) fn save(app: &mut PhotocraftApp) -> Result<Value, String> {
    local_choice(app)?;
    let state = app.session.active().ok_or_else(|| tl!("Open an editing document first.").to_string())?;
    let tab = state.open_tab_id();
    let name = Path::new(&state.doc.name).file_stem().and_then(|stem| stem.to_str()).unwrap_or(tl!("Untitled"));
    let request = PickRequest::save("editing session")
        .title(tl!("Save Editing Session to a New File"))
        .file_name(format!("{name}.{EXTENSION}"))
        .suggested_extension(EXTENSION)
        .filter(tl!("PhotoCraft Editing Session"), &[EXTENSION]);
    app.ask_file(request, move |app, picked| save_from_picker(app, tab, chosen_path(picked)?))
}

fn save_from_picker(app: &mut PhotocraftApp, tab: photocraft_engine::OpenTabId, path: PathBuf) -> Result<Value, String> {
    local_choice(app)?;
    if !app.session.active().is_some_and(|state| state.open_tab_id() == tab) {
        return Err(tl!("The source tab changed. Open Save Editing Session again.").into());
    }
    let capture = checkpoint::Capture::active(&app.session, WRITER).map_err(|error| error.to_string())?;
    let job = app.session.start_job(
        SAVE,
        json!({}),
        tl!("Saving editing session"),
        false,
        move |ctx| {
            ctx.check()?;
            capture.save_new(&path)?;
            Ok(())
        },
        |_, ()| Ok(json!({"savedEditingSession": true})),
    );
    match job.map_err(|error| error.to_string())? {
        Started::Done(value) => Ok(value),
        Started::Job(id) => Ok(json!({"job":id.0})),
    }
}

pub(crate) fn open(app: &mut PhotocraftApp) -> Result<Value, String> {
    local_choice(app)?;
    let request = PickRequest::open("editing session").title(tl!("Open Editing Session")).filter(tl!("PhotoCraft Editing Session"), &[EXTENSION]);
    app.ask_file(request, |app, picked| {
        local_choice(app)?;
        open_local(app, chosen_path(picked)?)
    })
}

fn open_local(app: &mut PhotocraftApp, path: PathBuf) -> Result<Value, String> {
    let name = path.file_stem().and_then(|stem| stem.to_str()).unwrap_or(tl!("Editing session")).to_owned();
    let entry = Recoverable {
        key: name.clone(),
        name,
        path: None,
        update_file: None,
        load: Box::new(move || {
            let bytes = photocraft_format::read_file_limited(&path, checkpoint::MAX_CHECKPOINT_FILE_BYTES as u64).map_err(|error| error.to_string())?;
            let prepared = checkpoint::prepare_local(&bytes).map_err(|error| error.to_string())?;
            Ok(match prepared {
                PreparedEditingSession::Complete(document) => RecoveredDocument::Editing(document),
                PreparedEditingSession::SnapshotOnly { copy, reason } => {
                    RecoveredDocument::SnapshotOffer(SnapshotRecoveryOffer { copy, reason, lease: Box::new(()) })
                }
            })
        }),
    };
    crate::prefs_ui::enqueue_editing_session(app, entry);
    Ok(json!({"openingEditingSession": true}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picker_saves_the_exact_editing_state_and_refuses_a_reopened_tab() {
        use photocraft_engine::jobs::JobId;

        let mut source = photocraft_engine::Session::new();
        source.execute("file.new", json!({"name":"Native session","width":8,"height":8})).unwrap();
        source.execute("layer.new.layer", json!({"name":"Checkpoint layer"})).unwrap();
        source.execute("layer.setProps", json!({"opacity":0.5})).unwrap();
        source.execute("edit.undo", json!({})).unwrap();
        let mut app = PhotocraftApp::new(source, crate::Services::default());
        let state = app.session.active().unwrap();
        let tab = state.open_tab_id();
        let cursor = state.history.row_id(state.history.past_len());
        let source_document = state.doc.clone();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("private.craftsession");
        let started = save_from_picker(&mut app, tab, path.clone()).unwrap();
        if let Some(job) = started["job"].as_u64() {
            app.session.wait_job(JobId(job)).unwrap();
        }
        assert!(app.session.active().unwrap().is_dirty());
        let bytes = std::fs::read(&path).unwrap();
        let PreparedEditingSession::Complete(saved) = checkpoint::prepare_local(&bytes).unwrap() else {
            panic!("the saved editing history should open completely");
        };
        let mut reopened = photocraft_engine::Session::new();
        saved.open(&mut reopened).unwrap();
        let restored = reopened.active().unwrap();
        assert_eq!(restored.doc, source_document);
        assert_eq!(restored.history.row_id(restored.history.past_len()), cursor);
        assert!(restored.history.can_undo() && restored.history.can_redo());

        app.session.close(0).unwrap();
        app.session.add_document((*source_document).clone(), None);
        let stale_output = directory.path().join("stale.craftsession");
        assert!(save_from_picker(&mut app, tab, stale_output.clone()).is_err());
        assert!(!stale_output.exists());
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }

    #[test]
    fn automation_cannot_request_the_standalone_session_pickers() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.automation_input = true;
        assert!(save(&mut app).is_err());
        assert!(open(&mut app).is_err());
        assert!(!app.file_dialog_open());
    }
}
