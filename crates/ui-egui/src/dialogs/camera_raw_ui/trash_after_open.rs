//! Open with photos marked for deletion: their files go to the trash once every raw it opens has opened, also the ones
//! that develop in the background. If one fails, no file is moved.

use super::filmstrip::{first_settings, trash_marked};
use super::sidecar::write_sidecar;
use super::{CameraRaw, PhotocraftApp, RawOpen};

/// A raw marked for deletion in a dialog that Open closed.
pub(crate) struct Marked {
    raw: RawOpen,
    /// Its settings and the ones they started from: its sidecar keeps them if the file stays.
    settings: CameraRaw,
    loaded: Option<CameraRaw>,
    /// A raw opened with it failed: the file stays.
    keep: bool,
}

/// The raws marked for deletion in the dialog: the `shown` one, with its `settings`, and those of the filmstrip.
pub(super) fn marked(app: &PhotocraftApp, shown: &RawOpen, settings: &CameraRaw, original: &CameraRaw) -> Vec<Marked> {
    // The file's bytes and its decode are not needed any more.
    let light = |raw: RawOpen| RawOpen { bytes: None, decoded: None, ..raw };
    let shown_mark = shown.trash.then(|| Marked { raw: light(shown.clone()), settings: settings.clone(), loaded: Some(original.clone()), keep: false });
    let held = app.raw_shelf.iter().filter(|held| held.raw.trash && held.raw.document != shown.document).map(|held| {
        let mut raw = held.raw.clone();
        let (settings, loaded) = match &held.kept {
            Some((settings, original)) => (settings.clone(), Some(original.clone())),
            None => first_settings(app, &mut raw),
        };
        Marked { raw: light(raw), settings, loaded, keep: false }
    });
    shown_mark.into_iter().chain(held).collect()
}

/// Leaves `marked` to [`settle`], after an Open that `failed` for one of its raws or not. A control or MCP request has
/// no authority over the user's files: the names of the files it leaves where they are.
pub(super) fn queue(app: &mut PhotocraftApp, marked: Vec<Marked>, failed: bool) -> Vec<String> {
    if app.automation_input || app.session.authorize.is_some() {
        return marked.into_iter().map(|marked| marked.raw.name).collect();
    }
    app.raw_trash.extend(marked);
    if failed {
        open_failed(app);
    }
    Vec::new()
}

/// A raw could not be opened: every file still to be moved stays.
pub(super) fn open_failed(app: &mut PhotocraftApp) {
    app.raw_trash.iter_mut().for_each(|marked| marked.keep = true);
}

/// Moves the marked files once no raw is opening any more. One that stays keeps its settings in its sidecar, unless it is
/// back in the filmstrip, marked as it was.
pub(super) fn settle(app: &mut PhotocraftApp) {
    if app.raw_trash.is_empty() || !app.raw_redevelop.is_empty() || app.automation_input || app.session.authorize.is_some() {
        return;
    }
    let mut waiting = std::mem::take(&mut app.raw_trash);
    waiting.retain(|marked| marked.raw.path.is_none() || !app.raw_shelf.iter().any(|held| held.raw.path == marked.raw.path));
    let (stay, go): (Vec<_>, Vec<_>) = waiting.into_iter().partition(|marked| marked.keep);
    for marked in &stay {
        let kept = crate::i18n::fmt(tl!("Kept {name}: a photo opened with it could not be opened"), &[("name", &marked.raw.name)]);
        crate::notices::error(app, kept);
    }
    let raws: Vec<RawOpen> = go.iter().map(|marked| marked.raw.clone()).collect();
    let (moved, kept) = trash_marked(app, &raws);
    let refused = go.into_iter().filter(|marked| kept.iter().any(|raw| raw.document == marked.raw.document));
    for marked in stay.into_iter().chain(refused) {
        write_sidecar(app, &RawOpen { trash: false, ..marked.raw }, &marked.settings, marked.loaded.as_ref());
    }
    if !moved.is_empty() {
        app.ui.status = crate::i18n::fmt(tl!("Moved {files} to the trash"), &[("files", &moved.join(", "))]);
        app.ui.status_error = false;
    }
}
