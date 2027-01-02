//! Load Actions…, Save Actions…, and dropped `.atn` files in the Actions panel.

use photocraft_engine::actions_cmds::ActionsExt;
use photocraft_engine::cmd::preset_import_cmds::MAX_FILE_BYTES;
use serde_json::{Value, json};

use craft::host::{PickRequest, Picked};

use super::ActionSelection;
use crate::PhotocraftApp;
use crate::panel_docking::show_panel;

/// Command params for a picked file: a real path keeps the journal small; browser files arrive
/// as bytes.
pub(super) fn source(name: &str, bytes: &[u8]) -> Value {
    #[cfg(not(target_arch = "wasm32"))]
    if std::path::Path::new(name).is_absolute() && std::path::Path::new(name).is_file() {
        return json!({"path": name});
    }
    let _ = name;
    json!({"data": photocraft_engine::paint::tile::b64_encode(bytes)})
}

/// Import one set and reveal its first action, for both native paths and browser contents.
pub(super) fn load_source(app: &mut PhotocraftApp, name: &str, params: Value) -> Result<Value, String> {
    let r = app.run("actions.load", params)?;
    let n = r["actions"].as_array().map_or(0, Vec::len) as u64;
    let unsupported = r["unsupported"].as_array().map_or(0, Vec::len);
    let shown = crate::file_open::display_name(name);
    let loaded =
        crate::i18n::fmt(&crate::i18n::trn(crate::i18n::current(), n, "Loaded {n} action from {file}", "Loaded {n} actions from {file}"), &[("file", &shown)]);
    app.ui.status_error = false;
    app.ui.status = if unsupported > 0 {
        let note = crate::i18n::trn(
            crate::i18n::current(),
            unsupported as u64,
            "{n} step has no PhotoCraft equivalent yet",
            "{n} steps have no PhotoCraft equivalent yet",
        );
        let template = "{message} ({note})";
        crate::i18n::fmt(tl!(template), &[("message", &loaded), ("note", &note)])
    } else {
        loaded
    };
    // Show what arrived: select the first loaded action, expanded (by its row: another set may have
    // an action of its name).
    if let Some(i) = r["indices"][0].as_u64().and_then(|i| usize::try_from(i).ok()) {
        app.ui.actions.panel.selected = Some(ActionSelection::Action(i));
        app.ui.actions.panel.set_expanded(&app.session.actions().list, i, true);
    }
    // Showing the panel cannot fail for the Actions panel; a missing group has nothing to reveal.
    let _ = show_panel(app, "actions", Some(true));
    Ok(r)
}

/// Refuses library changes while recording or playing, as Load Actions… does.
fn refuse_while_busy(app: &PhotocraftApp) -> Result<(), String> {
    if app.session.recording.target.is_some() || app.session.recording.playing > 0 || super::playback::pending(app) {
        return Err(tl!("Stop recording or playback before changing the Actions library.").into());
    }
    Ok(())
}

/// A free numbered set name when `wanted` matches an existing name after trimming.
/// `None` keeps the file's own name.
fn free_set_name(existing: &[&str], wanted: &str) -> Option<String> {
    let taken = |name: &str| existing.iter().any(|other| other.trim() == name.trim());
    if !taken(wanted) {
        return None;
    }
    // `actions.load` trims `set` and clips it to 1024 chars (`MAX_NAME_CHARS`), so leave room for
    // the `" N"` suffix when a long name is at the limit.
    let base = wanted.trim();
    for n in 2u32.. {
        let suffix = format!(" {n}");
        let head: String = base.chars().take(1024usize.saturating_sub(suffix.len())).collect();
        let candidate = format!("{}{suffix}", head.trim_end());
        if !taken(&candidate) {
            return Some(candidate.trim().to_owned());
        }
    }
    None
}

/// Load a dropped `.atn` file into a set of its own and show the Actions panel (#30928).
/// A set name that matches an existing name after trimming gets a numbered suffix.
pub(crate) fn load_dropped(app: &mut PhotocraftApp, name: &str, bytes: &[u8]) -> Result<(), String> {
    refuse_while_busy(app)?;
    load_drop_bytes(app, name, bytes)
}

/// Check the Actions library and the file size before reading a native `.atn` path.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn load_dropped_path(app: &mut PhotocraftApp, path: &str) -> Result<(), String> {
    refuse_while_busy(app)?;
    let bytes = photocraft_format::read::read_file_limited(std::path::Path::new(path), MAX_FILE_BYTES).map_err(|error| format!("{path}: {error}"))?;
    load_drop_bytes(app, path, &bytes)
}

fn load_drop_bytes(app: &mut PhotocraftApp, name: &str, bytes: &[u8]) -> Result<(), String> {
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(crate::i18n::fmt(
            tl!("{file}: file too large ({size} bytes, limit {limit} bytes)"),
            &[("file", name), ("size", &bytes.len().to_string()), ("limit", &MAX_FILE_BYTES.to_string())],
        ));
    }
    // Load the bytes whose name we checked, even if another writer replaces the native file.
    // `keepShortcuts`: a dropped set never takes a function key from an action the library holds.
    let mut params = json!({"data": photocraft_engine::paint::tile::b64_encode(bytes), "replace": false, "keepShortcuts": true});
    if let Ok(imported) = photocraft_engine::atn_cmds::import(bytes)
        && let Some(free) = free_set_name(&app.session.actions().list.sets(), &imported.set)
    {
        params["set"] = json!(free);
    }
    load_source(app, name, params)?;
    // Home covers the dock while it is shown, so the Actions panel the load brought forward would stay unseen.
    app.ui.chrome.dismiss_home(app.session.documents().len());
    Ok(())
}

/// Load every chosen action file in order, retaining failures and unsupported-step warnings.
pub(super) fn load_dialog(app: &mut PhotocraftApp) -> Result<Value, String> {
    // The panel menu greys this row while a recording or a paced playback holds the library (see
    // [`super::menu::states`]); a keyboard, shortcut or control-channel route says so before the
    // picker opens, since `actions.load` only refuses after it has read the chosen file.
    refuse_while_busy(app)?;
    let mut request = PickRequest::open_many("actions").filter("Actions", &["atn"]);
    if let Some(dir) = crate::file_dialog::last_used_dir(&app.ui.recent_files) {
        request = request.directory(dir);
    }
    app.ask_file(request, |app, picked| {
        // Desktop answers paths (read by the engine, after its size check); the browser answers contents.
        let files: Vec<(String, Option<Vec<u8>>)> = match picked {
            Picked::Paths(paths) => paths.into_iter().map(|path| (path.to_string_lossy().into_owned(), None)).collect(),
            Picked::Contents(files) => files.into_iter().map(|(name, bytes)| (name, Some(bytes))).collect(),
            Picked::Saved { .. } => return Err(crate::file_dialog::UNEXPECTED.into()),
            Picked::Cancelled | Picked::Downloaded(_) => return Err(crate::file_dialog::CANCELLED.into()),
            Picked::Unavailable(why) | Picked::Failed(why) => return Err(why),
        };
        let count = files.len();
        if count == 0 {
            return Err(crate::file_dialog::CANCELLED.into());
        }
        let mut loaded = 0usize;
        // What the panel holds afterwards, per set name: `actions.load` replaces a set of the same
        // name, so a later file's set takes the earlier one's place (and its counts).
        let mut sets: Vec<(String, String, usize, usize)> = Vec::new(); // set, file, actions, unsupported
        let mut replaced = Vec::new();
        let mut errors = Vec::new();
        let mut last = Value::Null;
        for (name, bytes) in files {
            let params = match bytes {
                Some(bytes) => source(&name, &bytes),
                None => json!({"path": name}),
            };
            match load_source(app, &name, params) {
                Ok(r) => {
                    loaded += 1;
                    let shown = crate::file_open::display_name(&name);
                    let set = r["set"].as_str().unwrap_or_default().to_string();
                    let n = r["actions"].as_array().map_or(0, Vec::len);
                    let unsupported = r["unsupported"].as_array().map_or(0, Vec::len);
                    if let Some(entry) = sets.iter_mut().find(|e| e.0 == set) {
                        replaced.push(crate::i18n::fmt(
                            tl!("{set} from {file} replaced the one from {earlier}"),
                            &[("file", &shown), ("earlier", &entry.1), ("set", &set)],
                        ));
                        *entry = (set, shown, n, unsupported);
                    } else {
                        sets.push((set, shown, n, unsupported));
                    }
                    last = r;
                }
                Err(e) => errors.push(format!("{}: {e}", crate::file_open::display_name(&name))),
            }
        }
        if count == 1 {
            return match errors.pop() {
                Some(e) => Err(e),
                None => Ok(last),
            };
        }
        let actions = sets.iter().fold(0usize, |sum, e| sum.saturating_add(e.2));
        let unsupported = sets.iter().fold(0usize, |sum, e| sum.saturating_add(e.3));
        let lang = crate::i18n::current();
        let files = crate::i18n::trn(lang, loaded as u64, "{n} action file loaded", "{n} action files loaded");
        let mut notes = vec![crate::i18n::trn(lang, actions as u64, "{n} action", "{n} actions")];
        if unsupported > 0 {
            notes.push(crate::i18n::trn(lang, unsupported as u64, "{n} step has no PhotoCraft equivalent yet", "{n} steps have no PhotoCraft equivalent yet"));
        }
        notes.extend(replaced);
        if !errors.is_empty() {
            let failed = crate::i18n::trn(lang, errors.len() as u64, "{n} file could not be loaded: {errors}", "{n} files could not be loaded: {errors}");
            notes.push(crate::i18n::fmt(&failed, &[("errors", &errors.join("; "))]));
        }
        let template = "{message} ({note})";
        let summary = crate::i18n::fmt(tl!(template), &[("message", &files), ("note", &notes.join("; "))]);
        if !errors.is_empty() {
            return Err(summary);
        }
        app.ui.status = summary;
        app.ui.status_error = false;
        Ok(json!({"files": loaded, "actions": actions, "unsupported": unsupported}))
    })
}

/// Save Actions…: the given set, else the selected set folder, else the selected action's set,
/// else every action, as a `.atn` file Photoshop loads. An empty set still saves.
pub(super) fn save_dialog(app: &mut PhotocraftApp, set: Option<String>) -> Result<Value, String> {
    let set = set.or_else(|| super::selected_set(app).map(str::to_string)).or_else(|| super::selected_action(app).and_then(|a| a.set.clone()));
    let params = match &set {
        Some(set) => json!({"set": set, "skipUnsupported": true}),
        None => json!({"skipUnsupported": true}),
    };
    let r = app.run("actions.save", params)?;
    let bytes = r["data"].as_str().and_then(photocraft_engine::paint::tile::b64_decode).ok_or("the export returned no data")?;
    let n = r["actions"].as_array().map_or(0, Vec::len) as u64;
    let skipped = r["skipped"].as_array().map_or(0, Vec::len);
    // A Duplicate Layer into an artboard has no place in the file, nor has a Bitmap conversion with a chosen
    // Diffusion Dither grain, a Paste that keeps its position (#29661), or a 32 Bits/Channel conversion that discards
    // layers (`flatten: false`), and leaving one out changes what the action does: the file is not written, rather
    // than written without the step (#27140).
    // A skipped step names no set, so only the actions being saved are searched: another set may have an action of its
    // name.
    let refused = r["skipped"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let (name, step) = (entry["action"].as_str(), entry["step"].as_u64().and_then(|i| usize::try_from(i).ok()));
            let template = app
                .session
                .actions()
                .list
                .actions()
                .iter()
                .filter(|a| Some(a.name.as_str()) == name && (set.is_none() || a.set.as_deref() == r["set"].as_str()))
                .find_map(|a| {
                    let step = step.and_then(|i| a.steps.get(i))?;
                    if photocraft_engine::atn_cmds::duplicate_targets_artboard(&step.command, &step.params) {
                        Some(tl!("Action `{action}` was not saved: its step {step} duplicates a layer into an artboard, which an Actions file can't hold"))
                    } else if photocraft_engine::atn_cmds::bitmap_seed_unsupported(&step.command, &step.params) {
                        Some(tl!(
                            "Action `{action}` was not saved: its step {step} converts to Bitmap with a chosen Diffusion Dither grain, which an Actions file can't hold"
                        ))
                    } else if photocraft_engine::atn_cmds::paste_keeps_position(&step.command, &step.params) {
                        Some(tl!(
                            "Action `{action}` was not saved: its step {step} pastes at the copied place, which an Actions file can't hold. Record the paste with the whole canvas in view."
                        ))
                    } else if photocraft_engine::atn_cmds::bits32_flatten_unsupported(&step.command, &step.params) {
                        Some(tl!(
                            "Action `{action}` was not saved: its step {step} converts to 32 Bits/Channel with a flatten choice, which an Actions file can't hold"
                        ))
                    } else {
                        None
                    }
                })?;
            Some((entry, template))
        })
        .next();
    if let Some((entry, template)) = refused {
        let step = entry["step"].as_u64().map_or(0, |i| i + 1).to_string();
        return Err(crate::i18n::fmt(template, &[("action", entry["action"].as_str().unwrap_or_default()), ("step", &step)]));
    }
    // A set name can hold characters a file name can't (as in Keyboard Shortcuts' Save), or be a
    // Windows device name (`CON`); the file keeps the set's own name.
    let stem: String = r["set"]
        .as_str()
        .unwrap_or("Actions")
        .chars()
        .map(|c| if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c })
        .collect();
    // A file name holds at most 255 bytes: the stem gets what `.atn` leaves, cut at a character.
    let mut stem = photocraft_engine::file_cmds::portable_device_name(stem);
    let mut cut = 255 - ".atn".len();
    while !stem.is_char_boundary(cut.min(stem.len())) {
        cut -= 1;
    }
    stem.truncate(cut);
    let file = format!("{stem}.atn");
    app.pick_save(&file, move |app, path| {
        let write = app.services.write.as_mut().ok_or("no writer configured")?;
        write(&path, &bytes)?;
        let shown = crate::file_open::display_name(&path);
        let saved =
            crate::i18n::fmt(&crate::i18n::trn(crate::i18n::current(), n, "Saved {n} action to {file}", "Saved {n} actions to {file}"), &[("file", &shown)]);
        app.ui.status_error = false;
        app.ui.status = if skipped > 0 {
            let note = crate::i18n::trn(
                crate::i18n::current(),
                skipped as u64,
                "{n} step with no Photoshop equivalent left out",
                "{n} steps with no Photoshop equivalent left out",
            );
            let template = "{message} ({note})";
            crate::i18n::fmt(tl!(template), &[("message", &saved), ("note", &note)])
        } else {
            saved
        };
        Ok(json!({"path": path, "actions": n, "skipped": skipped}))
    })
}
