//! Preset files opened like documents (File › Open, drag-and-drop, the Brushes panel's
//! Import Brushes…, the Preset Manager's Load…): Photoshop brushes (`.abr`) go to the brush
//! library through `brush.presets.importAbr`, gradients (`.grd`) to the Gradients panel through
//! `gradient.presets.importGrd`, layer styles (`.asl`) to the Styles panel through
//! `style.presets.importAsl`, swatches (`.aco`, `.act`, `.ase`) to the Swatches panel through
//! `swatches.import`, patterns (`.pat`) to the Patterns panel through `pattern.import`, keyboard
//! shortcut sets (`.kys`) to Edit › Keyboard Shortcuts through
//! [`crate::kys_import`], instead of opening as documents. Import Brushes… also takes an image
//! file, which becomes a brush tip through `brush.presets.importImage` (TOOL-213-12).

use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::panel_docking::show_panel;

/// Extensions handled here rather than by the document importer (`.aco`/`.act`/`.ase` swatches go to
/// the Swatches panel through [`crate::swatches_ui::import_bytes`]).
/// `.psp` is Photoshop's live `Keyboard Shortcuts.psp` (the same XML as a `.kys`); other `.psp`
/// settings files are refused with a clear message.
pub const PRESET_EXTS: &[&str] = &["abr", "grd", "asl", "pat", "aco", "act", "ase", "kys", "psp"];

fn ext(name: &str) -> String {
    std::path::Path::new(name).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

/// Is `name` a preset file this module imports?
pub fn is_preset_file(name: &str) -> bool {
    PRESET_EXTS.contains(&ext(name).as_str())
}

/// Is `name` a contour file (`.shc`)? Only a drop on the tab strip loads one (#30931); File › Open and the other drops
/// keep treating it as an unknown file.
pub(crate) fn is_contour_file(name: &str) -> bool {
    ext(name) == "shc"
}

/// A contour file dropped on the tab strip: its contours join the user's contour list, after the ones already there.
/// The document and its history stay as they are. `path` is read when it is absolute, else `bytes`.
pub(crate) fn add_dropped_contours(app: &mut PhotocraftApp, name: &str, path: Option<&std::path::Path>, bytes: Option<&[u8]>) -> Result<(), String> {
    let params = match (path.filter(|p| p.is_absolute()), bytes) {
        (Some(path), _) => json!({"path": crate::file_open::path_text(path, false)?}),
        (None, Some(bytes)) => json!({"data": photocraft_engine::paint::tile::b64_encode(bytes)}),
        (None, None) => return Err(tl!("couldn't read the file").to_string()),
    };
    let r = app.run("layer.layerStyle.contours.load", params)?;
    let n = r.get("loaded").and_then(Value::as_array).map_or(0, Vec::len) as u64;
    app.ui.status_error = false;
    let file = crate::file_open::display_name(name);
    app.ui.status =
        crate::i18n::fmt(&crate::i18n::trn(crate::i18n::current(), n, "Added {n} contour from {file}", "Added {n} contours from {file}"), &[("file", &file)]);
    Ok(())
}

/// Image files Import Brushes… offers besides `.abr`: each becomes a sampled brush tip.
pub const BRUSH_IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "tif", "tiff", "psd", "psb", "bmp", "gif", "webp", "tga"];

/// Brushes panel / brush preset picker › Import Brushes…: an `.abr` joins the brush library as a
/// group (as File › Open does), an image file becomes a new brush preset with that image as its tip.
pub fn import_brushes(app: &mut PhotocraftApp) -> Result<Value, String> {
    let exts: Vec<&str> = std::iter::once("abr").chain(BRUSH_IMAGE_EXTS.iter().copied()).collect();
    app.pick_file_filtered_with_path(&exts, |app, file| match file {
        crate::file_dialog::PickedFile::Path(path) if ext(&path) == "abr" => {
            open_path(app, &path).ok_or_else(|| tl!("Choose a brush file (.abr).").to_string())??;
            Ok(Value::Null)
        }
        file => {
            let (name, bytes) = file.read()?;
            match open(app, &name, &bytes) {
                Some(r) => r.map(|()| Value::Null),
                None => import_brush_image(app, &name, &bytes),
            }
        }
    })
}

/// An image file as a brush tip: a new preset named after the file, made the current brush.
pub fn import_brush_image(app: &mut PhotocraftApp, name: &str, bytes: &[u8]) -> Result<Value, String> {
    let file = std::path::Path::new(name).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_else(|| name.to_string());
    let mut p = source(name, bytes);
    if p.get("data").is_some() {
        p["fileName"] = json!(file);
    }
    let r = app.run("brush.presets.importImage", p)?;
    let preset = r.get("name").and_then(Value::as_str).unwrap_or_default();
    app.ui.status_error = false;
    app.ui.status = format!("Imported brush {preset} from {file}");
    // Show it: Brush Settings › Brushes tab.
    let _ = show_panel(app, "brushes", Some(true));
    Ok(r)
}

/// Import from a gradient picker through the same preset command as File › Open.
pub(crate) fn import_gradients_dialog(app: &mut PhotocraftApp) {
    let result = app.pick_file_bytes_filtered(&["grd"], |app, name, bytes| {
        if ext(&name) != "grd" {
            return Err(tl!("Choose a gradient file (.grd).").into());
        }
        open(app, &name, &bytes).ok_or_else(|| tl!("Choose a gradient file (.grd).").to_string())??;
        Ok(Value::Null)
    });
    if let Err(error) = result
        && error != crate::file_dialog::CANCELLED
    {
        app.ui.status = error;
        app.ui.status_error = true;
    }
}

/// Properties panel menu › Save Levels Preset… (#25709): asks where to write, gets the file's bytes from
/// `levels.presets.save` for the Levels layer `layer` and lays them at the chosen path through the app's writer.
/// The answer is settled in the document the menu was opened in, whichever is active by then.
pub(crate) fn save_levels_preset(app: &mut PhotocraftApp, layer: photocraft_doc::LayerId) -> Result<Value, String> {
    let suggested = format!("Levels.{}", photocraft_engine::presets::levels::EXT);
    let doc = app.active_doc_id()?;
    app.pick_save(&suggested, move |app, path| {
        let mut asked = json!({"layer": layer.0});
        if let Some(name) = std::path::Path::new(&path).file_stem().map(|stem| stem.to_string_lossy().trim().to_string()).filter(|stem| !stem.is_empty()) {
            asked["name"] = json!(name);
        }
        let saved = app.with_document(doc, |app| app.run(photocraft_engine::presets::levels::SAVE, asked))?;
        let bytes = saved["data"].as_str().and_then(photocraft_engine::paint::tile::b64_decode).ok_or("the preset command returned no bytes")?;
        let write = app.services.write.as_mut().ok_or("no writer configured")?;
        write(&path, &bytes)?;
        app.ui.status_error = false;
        let template = "Saved Levels preset {name} to {file}";
        app.ui.status =
            crate::i18n::fmt(tl!(template), &[("name", saved["name"].as_str().unwrap_or_default()), ("file", &crate::file_open::display_name(&path))]);
        Ok(json!({"path": path, "name": saved["name"]}))
    })
}

/// Properties panel menu › Load Levels Preset… (#25709): asks for a Levels preset file and runs
/// `levels.presets.load` for the Levels layer `layer`, in the document the menu was opened in. A file the command
/// refuses (damaged, another colour mode, larger than a preset can be) leaves the layer as it was; the refusal goes
/// to the status bar as an error.
pub(crate) fn load_levels_preset(app: &mut PhotocraftApp, layer: photocraft_doc::LayerId) -> Result<Value, String> {
    use photocraft_engine::presets::levels::{EXT, LOAD, MAX_FILE_BYTES};
    let doc = app.active_doc_id()?;
    // The picker reads no more than a preset can hold: an oversized file is refused before it is read.
    app.pick_file_bytes_limited(&[EXT], MAX_FILE_BYTES, move |app, picked| {
        let (name, bytes) = picked?;
        let mut asked = source(&name, &bytes);
        asked["layer"] = json!(layer.0);
        let loaded = app.with_document(doc, |app| {
            let loaded = app.run(LOAD, asked)?;
            app.live_adjust = None;
            Ok(loaded)
        })?;
        app.ui.status_error = false;
        // A preset without a name, loaded from bytes (the browser), has no file stem from the engine: use the picked
        // file's, else the default name Save gives.
        let stem = std::path::Path::new(&name).file_stem().map(|stem| stem.to_string_lossy().trim().to_string()).filter(|stem| !stem.is_empty());
        let preset = loaded["name"].as_str().filter(|preset| !preset.is_empty()).map(str::to_owned).or(stem).unwrap_or_else(|| "Levels".to_owned());
        let template = "Loaded Levels preset {name} from {file}";
        app.ui.status = crate::i18n::fmt(tl!(template), &[("name", &preset), ("file", &crate::file_open::display_name(&name))]);
        Ok(loaded)
    })
}

/// Command params for the file: a real path keeps the journal small; browser files arrive as bytes.
fn source(name: &str, bytes: &[u8]) -> Value {
    #[cfg(not(target_arch = "wasm32"))]
    if std::path::Path::new(name).is_absolute() && std::path::Path::new(name).is_file() {
        return json!({"path": name});
    }
    let _ = name;
    json!({"data": photocraft_engine::paint::tile::b64_encode(bytes)})
}

/// Import a preset file; `None` when `name` isn't one.
pub fn open(app: &mut PhotocraftApp, name: &str, bytes: &[u8]) -> Option<Result<(), String>> {
    let (cmd, what) = match ext(name).as_str() {
        "abr" => ("brush.presets.importAbr", "brushes"),
        "grd" => ("gradient.presets.importGrd", "gradients"),
        "asl" => ("style.presets.importAsl", "styles"),
        "pat" => ("pattern.import", "patterns"),
        "aco" | "act" | "ase" => return Some(crate::swatches_ui::import_bytes(app, name, bytes, false).map(|_| ())),
        "kys" | "psp" => return Some(crate::kys_import::open_bytes(app, name, bytes).map(|_| ())),
        _ => return None,
    };
    let p = source(name, bytes);
    Some(open_with_params(app, name, cmd, what, p))
}

/// Import a native `.abr` path from the picker or an open-file route.
pub(crate) fn open_path(app: &mut PhotocraftApp, name: &str) -> Option<Result<(), String>> {
    if ext(name) != "abr" {
        return None;
    }
    Some(native_abr_params(name).and_then(|params| open_with_params(app, name, "brush.presets.importAbr", "brushes", params)))
}

/// Check the file before asking about an existing group.
fn native_abr_params(name: &str) -> Result<Value, String> {
    use photocraft_engine::cmd::preset_import_cmds::MAX_ABR_FILE_BYTES;

    let path = std::path::Path::new(name);
    let params = if path.is_absolute() {
        // The engine reads absolute paths on the worker and applies the same limit.
        photocraft_format::read::open_regular_file(path).and_then(|(_, len)| {
            if len > MAX_ABR_FILE_BYTES {
                return Err(std::io::Error::new(std::io::ErrorKind::FileTooLarge, format!("file too large ({len} bytes, limit {MAX_ABR_FILE_BYTES} bytes)")));
            }
            Ok(json!({"path": name}))
        })
    } else {
        // Keep the original byte snapshot for relative opens, including while Replace is pending.
        photocraft_format::read::read_file_limited(path, MAX_ABR_FILE_BYTES).map(|bytes| source(name, &bytes))
    };
    params.map_err(|error| format!("{name}: {error}"))
}

fn open_with_params(app: &mut PhotocraftApp, name: &str, cmd: &'static str, what: &'static str, mut p: Value) -> Result<(), String> {
    // Trimmed like the engine trims `group`, so the clash check sees the name the import uses.
    let mut stem = std::path::Path::new(name)
        .file_stem()
        .map(|s| s.to_string_lossy().trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| tl!("Imported").into());
    // A brush import cuts the group name to this many bytes, so the clash check must too.
    // A library made before that cut can hold a group under the full name: keep the full name
    // then, so the question still opens and Replace drops that group (the engine stores the cut).
    if what == "brushes" && !app.session.tools.presets.iter().any(|x| !x.builtin && x.group == stem) {
        stem.truncate(stem.floor_char_boundary(photocraft_io::abr_map::MAX_GROUP_NAME_BYTES));
        stem.truncate(stem.trim_end().len());
    }
    p["group"] = json!(stem);
    if what == "brushes" {
        p["select"] = json!(true);
    }
    // A group of the same name with the user's presets: ask before importing (#10640).
    if matches!(what, "brushes" | "gradients") {
        let held = crate::preset_group_prompt::Held { cmd, what, stem, params: p, dropped: crate::file_open::in_preset_drop() };
        return match crate::preset_group_prompt::intercept(app, held) {
            Ok(Some(held)) => run_import(app, held.cmd, held.what, &held.stem, held.params),
            Ok(None) => Ok(()),
            Err(e) => Err(e),
        };
    }
    run_import(app, cmd, what, &stem, p)
}

/// Run the import command for a preset file and report it in the status bar.
pub(crate) fn run_import(app: &mut PhotocraftApp, cmd: &str, what: &str, stem: &str, p: Value) -> Result<(), String> {
    app.run(cmd, p).map(|r| {
        // A background import (#210): `jobs_ui` reports the count when it lands.
        if r.get("pending").and_then(Value::as_bool) == Some(true) {
            app.ui.status_error = false;
            let template = "Importing {what} from {file}…";
            app.ui.status = crate::i18n::fmt(tl!(template), &[("what", tl!(what)), ("file", stem)]);
            // A dropped file's brushes are reported without showing the panel when the job ends.
            if what == "brushes"
                && crate::file_open::in_preset_drop()
                && let Some(job) = crate::jobs_ui::pending_job(&r)
            {
                app.jobs.dropped_brush_imports.push(job);
            }
            return;
        }
        let n = r.get("count").and_then(Value::as_u64).unwrap_or(0);
        let warnings: Vec<String> = r.get("warnings").and_then(|w| serde_json::from_value(w.clone()).ok()).unwrap_or_default();
        app.ui.status_error = false;
        let (one, other) = match what {
            "brushes" => ("Imported {n} brush from {file}", "Imported {n} brushes from {file}"),
            "styles" => ("Imported {n} style from {file}", "Imported {n} styles from {file}"),
            "patterns" => ("Imported {n} pattern from {file}", "Imported {n} patterns from {file}"),
            _ => ("Imported {n} gradient from {file}", "Imported {n} gradients from {file}"),
        };
        let imported = crate::i18n::fmt(&crate::i18n::trn(crate::i18n::current(), n, one, other), &[("file", stem)]);
        // Name the group too when it isn't the file's: "Kit 2" beside an existing "Kit" (#10640).
        let imported = match r.get("group").and_then(Value::as_str) {
            Some(group) if group != stem.trim() => crate::i18n::fmt(tl!("{message} into “{group}”"), &[("message", &imported), ("group", group)]),
            _ => imported,
        };
        if what == "brushes" {
            app.ui.status = imported.clone();
            crate::notices::io_warnings(app, &imported, &warnings);
            // Show them: Brush Settings › Brushes tab.
            if !crate::file_open::in_preset_drop() {
                let _ = show_panel(app, "brushes", Some(true));
            }
        } else {
            app.ui.status = match warnings.first() {
                Some(warning) => {
                    let template = "{message} (notes: {n}; {warning})";
                    crate::i18n::fmt(tl!(template), &[("message", &imported), ("n", &warnings.len().to_string()), ("warning", warning)])
                }
                None => imported,
            };
        }
        if what == "styles" && !crate::file_open::in_preset_drop() {
            let _ = show_panel(app, "styles", Some(true));
        }
    })
}

#[cfg(test)]
mod tests {
    use photocraft_engine::presets::PresetsExt;
    use std::sync::Arc;

    use craft::host::{PickKind, Picked, ScriptedFiles};
    use craft::ui::dialog::{DialogId, PromptChoice, StandardPrompt};

    use super::*;
    use crate::panel_docking::is_shown;

    /// The open prompt that asks what to do with a preset group the import clashes with.
    fn prompt(app: &PhotocraftApp) -> Option<DialogId> {
        crate::dialogs::alerts::prompt_tagged::<crate::preset_group_prompt::PresetClash>(app)
    }

    /// Presses the button of the open preset prompt named `label`: Import as New Group is the
    /// default answer, Replace the alternate one.
    fn press(app: &mut PhotocraftApp, label: &str) {
        let id = prompt(app).expect("the prompt is open");
        let ctx = app.ctx().clone();
        // PLAN: assumed `dialogs::{confirm, cancel}(app, ctx, id)` (dialogs-w19) also run the follow-up of the answered prompt, which dialogs-w21 hands to the import.
        match label {
            "Cancel" => crate::dialogs::cancel(app, &ctx, id).unwrap(),
            "Import as New Group" | "Replace" => {
                let choice = if label == "Replace" { PromptChoice::Alternate } else { PromptChoice::Proceed };
                app.framework.dialogs.get_mut_by_id::<StandardPrompt>(id).expect("a standard prompt").set_choice(choice);
                crate::dialogs::confirm(app, &ctx, id).unwrap();
            }
            other => panic!("the preset prompt has no `{other}` button"),
        }
    }

    /// Opening `Kit.abr` when the library has a "Kit" group of the user's asks first: Import as
    /// New Group (Enter) keeps it, Cancel imports nothing, Replace deletes it (#10640).
    #[test]
    fn reimporting_a_brush_file_asks_before_touching_its_group() {
        use craft_psd::abr::{LegacyBrush, LegacyTip, write_v12};
        let round = |name: &str| LegacyBrush {
            name: name.into(),
            spacing: 25,
            anti_alias: true,
            tip: LegacyTip::Computed { diameter: 9, hardness: 100, angle: 0, roundness: 100 },
        };
        let abr = write_v12(2, &[round("Chalk"), round("Ink")], true).unwrap();
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let in_group = |app: &PhotocraftApp, g: &str| app.session.tools.presets.iter().filter(|p| p.group == g).count();
        open(&mut app, "Kit.abr", &abr).unwrap().unwrap();
        assert_eq!(in_group(&app, "Kit"), 2);
        assert!(prompt(&app).is_none(), "a new group imports without asking");
        assert!(app.ui.status.ends_with("brushes from Kit"), "{}", app.ui.status);
        // The user edits one of its brushes.
        let edited = std::sync::Arc::make_mut(&mut *app.session.tools.presets).iter_mut().find(|p| p.group == "Kit").unwrap();
        edited.brush.size = 77.0;
        let edited = edited.name.clone();

        // Cancel imports nothing.
        open(&mut app, "Kit.abr", &abr).unwrap().unwrap();
        assert!(prompt(&app).is_some(), "the prompt is open");
        press(&mut app, "Cancel");
        assert_eq!((in_group(&app, "Kit"), in_group(&app, "Kit 2")), (2, 0));
        assert!(prompt(&app).is_none(), "nothing is held once it is answered");

        // A file name with a trailing space (`Kit .abr`) names the same group.
        open(&mut app, "Kit .abr", &abr).unwrap().unwrap();
        assert!(prompt(&app).is_some(), "the prompt is open for the trimmed name");
        press(&mut app, "Cancel");
        assert_eq!(in_group(&app, "Kit 2"), 0);

        // The default answer imports beside it.
        open(&mut app, "Kit.abr", &abr).unwrap().unwrap();
        press(&mut app, "Import as New Group");
        assert_eq!((in_group(&app, "Kit"), in_group(&app, "Kit 2")), (2, 2));
        // The status names the file and the group it landed in.
        assert!(app.ui.status.ends_with("from Kit into “Kit 2”"), "{}", app.ui.status);
        let size = |app: &PhotocraftApp| app.session.tools.presets.iter().find(|p| p.name == edited).map(|p| p.brush.size);
        assert_eq!(size(&app), Some(77.0), "the edited brush is kept");

        // Replace deletes the group's brushes first.
        open(&mut app, "Kit.abr", &abr).unwrap().unwrap();
        press(&mut app, "Replace");
        assert_eq!((in_group(&app, "Kit"), in_group(&app, "Kit 2")), (2, 2));
        assert_eq!(size(&app), Some(9.0), "the file's own brush replaced the edited one");
        assert!(prompt(&app).is_none());
    }

    /// #30935: opening or dropping a styles file a second time adds the group "d 2" and leaves the
    /// first "d" as it is, without asking.
    #[test]
    fn opening_a_styles_file_again_adds_a_numbered_group() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let data = app.run("style.presets.exportAsl", json!({"group": "Text Effects"})).unwrap()["data"].as_str().unwrap().to_string();
        let asl = photocraft_engine::paint::tile::b64_decode(&data).unwrap();
        let styles = |app: &PhotocraftApp, g: &str| app.session.presets().styles.iter().find(|x| x.name == g).map(|x| x.items.len());
        open(&mut app, "d.asl", &asl).unwrap().unwrap();
        let first = styles(&app, "d").unwrap();
        assert!(first > 0 && styles(&app, "d 2").is_none());
        open(&mut app, "d.asl", &asl).unwrap().unwrap();
        assert!(app.ui.status.ends_with("from d into “d 2”"), "{}", app.ui.status);
        assert_eq!((styles(&app, "d"), styles(&app, "d 2")), (Some(first), Some(first)));
        assert!(!app.ui.status_error);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn import_brushes_imports_a_small_native_abr_through_its_selected_path() {
        use craft::host::{PickKind, Picked, ScriptedFiles};
        use craft_psd::abr::{AbrSample, LegacyBrush, LegacyTip, write_v12};

        let dir = tempfile::tempdir().unwrap();
        let small = dir.path().join("Small.abr");
        let brush = LegacyBrush {
            name: "Tip".into(),
            spacing: 25,
            anti_alias: true,
            tip: LegacyTip::Sampled(AbrSample { id: String::new(), width: 2, height: 2, depth: 8, data: vec![0, 64, 128, 255] }),
        };
        std::fs::write(&small, write_v12(2, &[brush], true).unwrap()).unwrap();
        let files = Arc::new(ScriptedFiles::answering([Picked::Paths(vec![small.clone()])]));
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services { files: Some(files.clone()), ..Default::default() });
        import_brushes(&mut app).unwrap();
        assert_eq!(files.requests().last().map(|request| request.kind), Some(PickKind::Open));
        app.poll_file_dialog();
        let preset = app.session.tools.presets.iter().find(|preset| preset.group == "Small" && preset.name == "Tip").expect("sampled ABR preset");
        let tip = preset.brush.tip.bitmap().expect("imported sampled tip");
        assert_eq!((tip.width, tip.height), (2, 2));
        assert_eq!(tip.data.len(), 4);
        assert!(tip.data.contains(&0) && tip.data.contains(&65535), "the imported samples reach the stored tip");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn missing_native_abr_reports_an_error_before_a_job_or_replace_prompt() {
        use craft_psd::abr::{LegacyBrush, LegacyTip, write_v12};

        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("Missing.abr");
        let missing_with_clash = dir.path().join("Kit.abr");
        let files = Arc::new(ScriptedFiles::answering([Picked::Paths(vec![missing_with_clash.clone()])]));
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services { files: Some(files), ..Default::default() });
        let brush = LegacyBrush {
            name: String::new(),
            spacing: 25,
            anti_alias: true,
            tip: LegacyTip::Computed { diameter: 9, hardness: 100, angle: 0, roundness: 100 },
        };
        let bytes = write_v12(2, &[brush], true).unwrap();
        open(&mut app, "Kit.abr", &bytes).unwrap().unwrap();
        let kit_presets =
            |app: &PhotocraftApp| app.session.tools.presets.iter().filter(|preset| !preset.builtin && preset.group == "Kit").cloned().collect::<Vec<_>>();
        let original_kit = kit_presets(&app);
        assert_eq!(original_kit.len(), 1);
        app.background_jobs = true;

        let error = app.open_path(&missing.to_string_lossy()).expect_err("File Open reports the missing file immediately");
        assert!(error.starts_with(&format!("{}: ", missing.display())), "{error}");
        assert!(app.session.active_job().is_none(), "File Open does not schedule an import");
        assert!(prompt(&app).is_none());

        import_brushes(&mut app).unwrap();
        app.poll_file_dialog();
        assert!(app.ui.status_error && app.ui.status.starts_with(&format!("{}: ", missing_with_clash.display())), "{}", app.ui.status);
        assert!(prompt(&app).is_none(), "the missing source cannot ask to replace the existing group");
        assert!(app.session.active_job().is_none(), "the picker does not schedule an import");
        assert_eq!(kit_presets(&app), original_kit, "the selected failure does not change the existing brush group");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn native_abr_retains_relative_source_bytes_and_passes_absolute_paths() {
        let dir = tempfile::tempdir_in(".").unwrap();
        let relative = std::path::Path::new(dir.path().file_name().unwrap()).join("Kit.abr");
        let absolute = std::env::current_dir().unwrap().join(&relative);
        let bytes = [0, 2, 0, 0];
        std::fs::write(&relative, bytes).unwrap();

        let params = native_abr_params(relative.to_str().unwrap()).unwrap();
        assert_eq!(params, json!({"data": "AAIAAA=="}));
        let params = native_abr_params(absolute.to_str().unwrap()).unwrap();
        assert_eq!(params, json!({"path": absolute.to_str().unwrap()}));
    }

    #[cfg(unix)]
    #[test]
    fn oversized_native_abr_is_rejected_before_an_import_job() {
        use photocraft_engine::cmd::preset_import_cmds::MAX_ABR_FILE_BYTES;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Oversized.abr");
        // Extending a new file leaves a hole, so the test only needs its reported length.
        std::fs::File::create(&path).unwrap().set_len(MAX_ABR_FILE_BYTES + 1).unwrap();
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = true;

        let error = app.open_path(&path.to_string_lossy()).expect_err("File Open reports the size error immediately");
        assert!(error.starts_with(&format!("{}: file too large", path.display())), "{error}");
        assert!(app.session.active_job().is_none());
        assert!(prompt(&app).is_none());
    }

    /// The same prompt guards a gradient group: `Fire.grd` again asks, Cancel imports nothing,
    /// Import as New Group adds "Fire (2)", Replace swaps "Fire" alone (#10640).
    #[test]
    fn reimporting_a_gradient_file_asks_before_touching_its_group() {
        use craft_psd::grd::{GrdColor, GrdGradient, GrdStop, write};
        let stop = |location: f32, color| GrdStop { location, midpoint: 0.5, color };
        let ember =
            GrdGradient { name: "Ember".into(), stops: vec![stop(0.0, GrdColor::Foreground), stop(1.0, GrdColor::Rgb([1.0, 0.0, 0.0]))], ..Default::default() };
        let grd = write(&[ember]);
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let groups = |app: &PhotocraftApp, g: &str| app.session.presets().gradients.iter().filter(|x| x.name == g).count();
        open(&mut app, "Fire.grd", &grd).unwrap().unwrap();
        assert_eq!(groups(&app, "Fire"), 1);
        assert!(prompt(&app).is_none(), "a new group imports without asking");

        open(&mut app, "Fire.grd", &grd).unwrap().unwrap();
        press(&mut app, "Cancel");
        assert_eq!((groups(&app, "Fire"), groups(&app, "Fire (2)")), (1, 0));

        open(&mut app, "Fire.grd", &grd).unwrap().unwrap();
        press(&mut app, "Import as New Group");
        assert_eq!((groups(&app, "Fire"), groups(&app, "Fire (2)")), (1, 1));
        assert!(app.ui.status.ends_with("from Fire into “Fire (2)”"), "{}", app.ui.status);

        open(&mut app, "Fire.grd", &grd).unwrap().unwrap();
        press(&mut app, "Replace");
        assert_eq!((groups(&app, "Fire"), groups(&app, "Fire (2)"), groups(&app, "Fire (3)")), (1, 1, 0));
    }

    /// Import Brushes… with a PNG: the image becomes the current brush's tip (TOOL-213-12).
    #[test]
    fn import_brushes_turns_an_image_into_a_brush_tip() {
        use photocraft_engine::paint::TipShape;
        let mut px = vec![255u8; 16 * 16];
        for y in 4..12 {
            for x in 6..9 {
                px[y * 16 + x] = 0;
            }
        }
        let img = photocraft_codecs::Image::from_u8(16, 16, photocraft_codecs::ChannelLayout::Gray, px).unwrap();
        let png = photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap();
        let files = Arc::new(ScriptedFiles::answering([Picked::Contents(vec![("Leaf.png".into(), png)])]));
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services { files: Some(files.clone()), ..Default::default() });
        import_brushes(&mut app).unwrap();
        app.poll_file_dialog();
        match files.requests().as_slice() {
            [request] if request.kind == PickKind::Open => {
                let [filter] = request.filters.as_slice() else { panic!("one filtered type, got {:?}", request.filters) };
                assert!(filter.extensions.iter().any(|x| x == "abr") && filter.extensions.iter().any(|x| x == "png"), "{filter:?}");
            }
            other => panic!("expected one filtered open request, got {other:?}"),
        }
        assert!(!app.ui.status_error, "{}", app.ui.status);
        assert_eq!(app.session.tools.current_preset.as_deref(), Some("Leaf"));
        let TipShape::Sampled(tip) = &*app.session.tools.brush.tip else { panic!("sampled tip expected") };
        assert_eq!((tip.width, tip.height), (3, 8));
        assert!(is_shown(&app, "brushes"), "the Brushes tab shows the new brush");
    }

    /// Importing an `.abr` with unsupported bristle/erodible/airbrush tips posts a visible notice
    /// naming the tip kinds and skipped presets, while computed round brushes import without one (#25339).
    #[test]
    fn abr_import_posts_a_notice_for_unsupported_tips_and_stays_quiet_for_round() {
        use craft_psd::abr::write_v6;
        use craft_psd::descriptor::{Descriptor, UnicodeString, Value as DV};

        let text = |s: &str| DV::Text(UnicodeString::new_nul(s));
        let px = |v: f64| DV::UnitFloat { unit: *b"#Pxl", value: v };
        let preset = |name: &str, tip: Descriptor| Descriptor::new("brushPreset").with("Nm  ", text(name)).with("Brsh", DV::Descriptor(tip));
        let round = Descriptor::new("computedBrush").with("Dmtr", px(19.0));
        let bristle = Descriptor::new("dBrush").with("Dmtr", px(25.0));
        let erodible = Descriptor::new("dTips").with("Dmtr", px(20.0)).with("dtipsType", DV::Integer(0));
        let airbrush = Descriptor::new("dTips").with("Dmtr", px(40.0)).with("dtipsType", DV::Integer(1));

        let clean = write_v6(2, &[], &[], &[preset("Plain Round", round.clone())], true).unwrap();
        let mixed = write_v6(
            2,
            &[],
            &[],
            &[preset("Plain Round", round), preset("Round Point Stiff", bristle), preset("Square Charcoal", erodible), preset("Watercolor Wash", airbrush)],
            true,
        )
        .unwrap();

        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        open(&mut app, "Clean.abr", &clean).unwrap().unwrap();
        assert!(app.ui.notices.is_empty(), "round-only import posts no notice: {:?}", app.ui.notices);

        open(&mut app, "Mixed.abr", &mixed).unwrap().unwrap();
        let notice = app.ui.notices.last().expect("unsupported tips post a notice");
        assert!(notice.lines.iter().any(|l| l.contains("bristle") && l.contains("Round Point Stiff")), "{:?}", notice.lines);
        assert!(notice.lines.iter().any(|l| l.contains("erodible") && l.contains("Square Charcoal")), "{:?}", notice.lines);
        assert!(notice.lines.iter().any(|l| l.contains("airbrush") && l.contains("Watercolor Wash")), "{:?}", notice.lines);
        assert!(is_shown(&app, "brushes"));
    }
}
