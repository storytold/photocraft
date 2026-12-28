use super::customize::{keyboard_shortcuts, menus};
use super::files::{file_target, writable};
use super::saved::Candidate;
use super::toolbar_presets;
use super::validate::{GRIDLINE_EVERY, SECTIONS, check_gridline_range, get_path, keyed};
use super::{CommandSpec, EngineError, Map, Result, Session, ToolbarCustomization, Value, json};
use crate::color_cmds::ColorExt;

pub const RESET_WARNING_DIALOGS: &str = "prefs.resetWarningDialogs";
pub const RESET_ON_QUIT: &str = "prefs.resetOnQuit";
/// The [`Preferences::sections`](super::Preferences::sections) key of View › Pixel Aspect Ratio's list: the saved
/// ratios and the deleted factory ones.
pub const PIXEL_ASPECT_RATIOS_SECTION: &str = "photocraft.pixel-aspect-ratios";
/// A copy of [`PIXEL_ASPECT_RATIOS_SECTION`] that builds which don't know it leave alone: an older build rewrites that
/// section without what it can't read.
pub const PIXEL_ASPECT_RATIOS_COPY_SECTION: &str = "photocraft.pixel-aspect-ratios.copy";
/// Preference entries used by the app's "Don't show again" warnings.
pub const WARNING_DIALOG_KEYS: &[&str] = &[
    "layer.delete.confirmation",
    "layer.delete.menuConfirmation",
    "path.deleteAnchor.liveShape",
    "edit.assignProfile.layers",
    "edit.freeTransform.videoLayer",
    "edit.freeTransform.smartFilters",
    "edit.transform.warpGrid.discard",
    "notes.delete.confirmation",
    "measurementLog.delete.confirmation",
    "type.characterStyle.delete.confirmation",
    "contentAwareMove.noPixelsSelected",
    "layer.blankVideo.noPixelsSelected",
    "contentAwareFill.customSampling",
    "quickMask.noPixelsSelected",
    "ellipseMarquee.noPixelsSelected",
    "rectMarquee.noPixelsSelected",
    "lineMarquee.noPixelsSelected",
    "polygonLasso.noPixelsSelected",
    "lasso.noPixelsSelected",
    "magicWand.noPixelsSelected",
    "objectSelection.notFound",
    "adjustmentBrush.notFound",
    "layer.layerMask.replace",
    "layer.flattenImage.hiddenLayers",
    "filter.convertForSmartFilters.info",
    "edit.purge.confirmation",
    "view.screenMode.fullScreen.notice",
    "view.pixelAspectRatioCorrection.note",
    "spotHealing.altClick",
    "layer.vectorMask.trash",
    "layer.vectorMask.replace",
    "smartObject.editContents.hint",
    "layer.smartObjects.convertToLayers.smartFilters",
    "layer.smartFilter.blendingOptions.filtersAbove",
    "findReplaceHidden",
    "findReplaceLocked",
    "findReplaceEnd",
    "symmetry.unsupportedTool",
    "toolPresets.new.brushPreset",
    "image.mode.grayscale.discard",
    "image.mode.grayscale.discardChannels",
    "type.convertToPointText.overflow",
    "batch.overrideOpenMessage",
    "edit.menus.switchSet",
    "layer.smartObjects.convertToLayers.retainTransforms",
    "fileHandling.doNotAppendCopy.warning",
];
/// A restored warning starts with its checkbox checked the first time the dialog is shown.
pub const WARNING_DIALOG_RESTORED: &str = "checkByDefault";

const RAW_SIDECAR_WRITE: &str = "rawDefaults.writeXmpSidecars";
const RAW_SIDECAR_IGNORE: &str = "rawDefaults.ignoreXmpSidecars";
const MEMORY_MB: &str = "performance.memoryUsageMb";
const MEMORY_PERCENT: &str = "performance.memoryUsagePercent";

// ------------------------------------------------------------------ commands

fn always(_: &Session) -> std::result::Result<(), String> {
    Ok(())
}

pub(super) fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

fn prefs_get(s: &mut Session, p: &Value) -> Result<Value> {
    let path = p.get("path").and_then(Value::as_str).unwrap_or("");
    let v = super::saved::prefs_view(s);
    get_path(&v, path).cloned().ok_or_else(|| bad("prefs.get", format!("unknown preference `{path}`")))
}

fn raw_sidecar_keys(path: &str, value: &Value) -> (bool, bool) {
    let raw = match path {
        "" => value.get("rawDefaults"),
        "rawDefaults" => Some(value),
        _ => None,
    };
    let sets_key = |key: &str, leaf: &str| path == key || raw.is_some_and(|raw| raw.get(leaf).is_some()) || (path.is_empty() && value.get(key).is_some());
    (sets_key(RAW_SIDECAR_WRITE, "writeXmpSidecars"), sets_key(RAW_SIDECAR_IGNORE, "ignoreXmpSidecars"))
}

fn prefs_set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "prefs.set";
    let mut changes: Vec<(String, Value)> = Vec::new();
    if let Some(path) = p.get("path").and_then(Value::as_str) {
        changes.push((path.to_string(), p.get("value").cloned().ok_or_else(|| bad(cmd, "missing `value`"))?));
    }
    if let Some(m) = p.get("values").and_then(Value::as_object) {
        changes.extend(m.iter().map(|(k, v)| (k.clone(), v.clone())));
    }
    if changes.is_empty() {
        return Err(bad(cmd, "give `path` and `value`, or `values: {path: value, …}`"));
    }
    // All or nothing: the whole batch is staged and checked on a copy before the session keeps it.
    let (candidate, color_changed) = stage_changes(s, &changes).map_err(|e| bad(cmd, e))?;
    if color_changed {
        s.color_mut().settings = candidate.color;
        s.color().release_unnamed_holds();
    }
    s.prefs.edit(|p| *p = candidate.prefs);
    // `colorSettings.blendTextGamma` and `spotDotGain` live in the compositor too, as
    // `edit.colorSettings` sets them. Process-wide: only a colour change moves them, so another
    // session's values survive this one's unrelated preferences.
    if color_changed {
        photocraft_compose::psblend::set_text_gamma(s.color().settings.text_gamma());
        photocraft_compose::multichannel::set_spot_dot_gain(s.color().settings.spot_dot_gain);
    }
    s.apply_prefs();
    let view = super::saved::prefs_view(s);
    let out: Map<String, Value> = changes.iter().map(|(k, _)| (k.clone(), get_path(&view, k).cloned().unwrap_or(Value::Null))).collect();
    Ok(Value::Object(out))
}

/// Whether `prefs.set` would take `values` (dotted paths to values, as its `values`), without changing the session:
/// `Err` is its refusal's message. A value it holds to a range (hover width) is taken, as `prefs.set` takes it.
pub fn check_values(s: &Session, values: &Map<String, Value>) -> std::result::Result<(), String> {
    let changes: Vec<(String, Value)> = values.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    stage_changes(s, &changes).map(|_| ())
}

/// The preferences and colour settings `changes` would leave, each value and the whole batch checked as `prefs.set`
/// checks them, and whether the colour settings changed.
fn stage_changes(s: &Session, changes: &[(String, Value)]) -> std::result::Result<(Candidate, bool), String> {
    let mut candidate = Candidate::of(s);
    let mut color_changed = false;
    for (path, v) in changes {
        color_changed |= super::saved::stage_pref(s, &mut candidate, path, v.clone(), false)?;
    }
    // Preserve the historical API: a client setting writeXmpSidecars still means that
    // adjacent sidecars are used, with `false` meaning read-only. The new ignore choice is
    // explicit and takes precedence over the legacy key in the same request.
    let (sets_write, sets_ignore) = changes.iter().fold((false, false), |(write, ignore), (path, value)| {
        let (sets_write, sets_ignore) = raw_sidecar_keys(path, value);
        (write || sets_write, ignore || sets_ignore)
    });
    if sets_ignore && candidate.prefs.raw_defaults.ignore_xmp_sidecars {
        candidate.prefs.raw_defaults.write_xmp_sidecars = false;
    } else if !sets_ignore && sets_write {
        candidate.prefs.raw_defaults.ignore_xmp_sidecars = false;
    }
    // Set one after the other, the later of the two memory limits would replace the lower one.
    if let (Some(mb), Some(percent)) = (requested(changes, MEMORY_MB), requested(changes, MEMORY_PERCENT)) {
        let decode = |e: serde_json::Error| format!("invalid value for `{MEMORY_MB}` or `{MEMORY_PERCENT}`: {e}");
        let performance = &mut candidate.prefs.performance;
        performance.memory_usage_mb = serde_json::from_value(mb.clone()).map_err(decode)?;
        performance.memory_usage_percent = serde_json::from_value(percent.clone()).map_err(decode)?;
        performance.adopt_memory_percent(crate::memory::reachable_memory());
    }
    if color_changed {
        crate::color_cmds::validate_settings(&candidate.color)?;
    }
    validate_grid_edit(changes, s.prefs().guides_grid_and_slices.grid_unit, &candidate.prefs.guides_grid_and_slices)?;
    Ok((candidate, color_changed))
}

/// The last value `changes` give the preference `key` (`section.leaf`): by its own path, in its section, or in the root
/// object.
fn requested<'a>(changes: &'a [(String, Value)], key: &str) -> Option<&'a Value> {
    let (section, leaf) = key.split_once('.')?;
    changes.iter().rev().find_map(|(path, value)| match path.as_str() {
        "" => value.get(key).or_else(|| value.get(section)?.get(leaf)),
        path if path == section => value.get(leaf),
        path => (path == key).then_some(value),
    })
}

/// Gridline Every can arrive before Grid Unit, so check the final pair. A legacy spacing
/// can still be loaded and does not interfere with unrelated preference changes.
fn validate_grid_edit(changes: &[(String, Value)], previous_unit: super::Unit, grid: &super::GuidesGridAndSlices) -> std::result::Result<(), String> {
    let spacing_set = changes.iter().any(|(path, value)| match path.as_str() {
        GRIDLINE_EVERY => true,
        "guidesGridAndSlices" => value.get("gridlineEvery").is_some(),
        "" => value.pointer("/guidesGridAndSlices/gridlineEvery").is_some() || value.get(GRIDLINE_EVERY).is_some(),
        _ => false,
    });
    if spacing_set || grid.grid_unit != previous_unit {
        check_gridline_range(grid)?;
    }
    Ok(())
}

/// Validate policy-changing resets before mutating either preferences or color settings.
fn prefs_reset(s: &mut Session, p: &Value) -> Result<Value> {
    let path = p.get("path");
    let section = p.get("section");
    if [path, section].into_iter().flatten().any(|value| !value.is_null() && !value.is_string()) {
        return Err(bad("prefs.reset", "`path` or `section` must be a string"));
    }
    let path = path.and_then(Value::as_str).or_else(|| section.and_then(Value::as_str));
    if path == Some("") {
        return Err(bad("prefs.reset", "the selected preference path must not be empty"));
    }
    if !path.is_some_and(|path| path == "colorSettings" || path.starts_with("colorSettings.")) {
        let mut candidate = s.prefs().clone();
        candidate.reset(path).map_err(|e| bad("prefs.reset", e))?;
        if candidate.actions.create_single_history_state != s.prefs().actions.create_single_history_state && crate::action_history::history_policy_in_use(s) {
            return Err(bad("prefs.reset", "cannot change action history settings during playback"));
        }
        super::saved::keeps_deleted_workspaces(s.prefs(), &candidate).map_err(|e| bad("prefs.reset", e))?;
    }
    match path {
        Some("colorSettings") => {
            s.color_mut().settings = Default::default();
            s.color().release_unnamed_holds();
        }
        // One colour setting: `Preferences` has no `colorSettings`, so take the default
        // from `ColorSettings` and route it like `prefs.set` does.
        Some(path) if path.starts_with("colorSettings.") => {
            let defaults = serde_json::to_value(crate::color_cmds::ColorSettings::default()).map_err(|e| bad("prefs.reset", e.to_string()))?;
            let key = path.strip_prefix("colorSettings.").unwrap_or(path);
            let def = get_path(&defaults, key).cloned().ok_or_else(|| bad("prefs.reset", format!("unknown preference `{path}`")))?;
            super::saved::set_pref(s, path, def, true).map_err(|e| bad("prefs.reset", e))?;
        }
        None => {
            s.color_mut().settings = Default::default();
            s.color().release_unnamed_holds();
            s.edit_prefs(|p| p.reset(None)).map_err(|e| bad("prefs.reset", e))?;
        }
        Some(path) => {
            let mut next = s.prefs().clone();
            next.reset(Some(path)).map_err(|e| bad("prefs.reset", e))?;
            if matches!(path, RAW_SIDECAR_WRITE | RAW_SIDECAR_IGNORE) {
                let defaults = super::RawDefaults::default();
                next.raw_defaults.write_xmp_sidecars = defaults.write_xmp_sidecars;
                next.raw_defaults.ignore_xmp_sidecars = defaults.ignore_xmp_sidecars;
            }
            s.edit_prefs(|p| *p = next);
        }
    }
    if path.is_none_or(|path| matches!(path, "performance" | MEMORY_MB | MEMORY_PERCENT)) {
        s.prefs.forget_stored_memory();
    }
    s.prefs.edit(|_| ());
    if path.is_none_or(|path| path == "colorSettings" || path.starts_with("colorSettings.")) {
        photocraft_compose::psblend::set_text_gamma(s.color().settings.text_gamma());
        photocraft_compose::multichannel::set_spot_dot_gain(s.color().settings.spot_dot_gain);
    }
    s.apply_prefs();
    if path.is_some_and(|path| keyed(path).is_some()) {
        // The removed override is absent, so reading its old path would report an error.
        Ok(Value::Null)
    } else {
        prefs_get(s, &json!({"path": path.unwrap_or("")}))
    }
}

fn reset_on_quit(s: &mut Session, p: &Value) -> Result<Value> {
    if !p.is_null() && !p.as_object().is_some_and(Map::is_empty) {
        return Err(bad(RESET_ON_QUIT, "no parameters are accepted"));
    }
    s.prefs.mark_reset_on_quit();
    Ok(json!({"scheduled": true}))
}

/// Apply the session-only mark after the frontend has saved its final tool state. Only the
/// saved settings change here; applying live preferences would also change open documents.
pub fn finish_preferences_on_quit(s: &mut Session) -> Result<bool> {
    if !s.prefs.take_reset_on_quit() {
        return Ok(false);
    }
    s.prefs.edit(reset_kept).map_err(|e| bad(RESET_ON_QUIT, e))?;
    s.prefs.forget_stored_memory();
    s.color_mut().settings = Default::default();
    s.color().release_unnamed_holds();
    Ok(true)
}

/// Resets a settings file's contents as Reset Preferences On Quit does, for a reset before there
/// is a session (the desktop app's `--reset-preferences`).
pub fn reset_saved(saved: &mut super::SavedPrefs) -> std::result::Result<(), String> {
    reset_kept(&mut saved.prefs)?;
    saved.color_settings = Default::default();
    Ok(())
}

/// Every preference back to its default, except what the user made or opened.
fn reset_kept(p: &mut super::Preferences) -> std::result::Result<(), String> {
    let recent_file_count = p.file_handling.recent_file_count;
    let recent_files = p.file_handling.recent_files.clone();
    let recent_opened = p.file_handling.recent_opened.clone();
    let shortcut_sets = p.shortcut_sets.clone();
    let menu_sets = p.menu_sets.clone();
    let workflow_presets = p.raw_defaults.workflow_presets.clone();
    // The words the user added are their own content, not a setting.
    let user_dictionary = std::mem::take(&mut p.user_dictionary);
    let pixel_aspect_ratios: Vec<_> =
        [PIXEL_ASPECT_RATIOS_SECTION, PIXEL_ASPECT_RATIOS_COPY_SECTION].iter().filter_map(|key| p.sections.remove_entry(*key)).collect();
    p.reset(None)?;
    // The default limit would drop the files past it from the kept list at the next open.
    if recent_files.len().min(recent_file_count as usize) > p.file_handling.recent_file_count as usize {
        p.file_handling.recent_file_count = recent_file_count;
    }
    p.sections.extend(pixel_aspect_ratios);
    p.file_handling.recent_files = recent_files;
    p.file_handling.recent_opened = recent_opened;
    p.shortcut_sets = shortcut_sets;
    p.menu_sets = menu_sets;
    p.user_dictionary = user_dictionary;
    p.raw_defaults.workflow_presets = workflow_presets;
    Ok(())
}

fn reset_warning_dialogs(s: &mut Session, p: &Value) -> Result<Value> {
    if !p.is_null() && !p.as_object().is_some_and(Map::is_empty) {
        return Err(bad(RESET_WARNING_DIALOGS, "no parameters are accepted"));
    }
    let silenced: Vec<_> = WARNING_DIALOG_KEYS
        .iter()
        .copied()
        .filter(|key| s.prefs().dialogs.get(*key).and_then(|v| v.get("skip")).and_then(Value::as_bool) == Some(true))
        .collect();
    if !silenced.is_empty() {
        s.edit_prefs(|prefs| {
            for key in &silenced {
                prefs.dialogs.insert((*key).into(), json!({ (WARNING_DIALOG_RESTORED): true }));
            }
        });
    }
    Ok(json!({"reset": silenced.len()}))
}

/// `edit.preferences.<section>`: the section's values (the GUI opens the dialog on it instead).
fn preferences_section(s: &mut Session, p: &Value) -> Result<Value> {
    let section = p.get("__section").and_then(Value::as_str).unwrap_or("general").to_string();
    let title = SECTIONS.iter().find(|(id, _)| *id == section).map_or("General", |(_, t)| *t);
    let values = s.prefs().get(&section).unwrap_or(Value::Null);
    Ok(json!({"section": section, "title": title, "values": values}))
}

/// Edit › Toolbar: the toolbar's group layout (`toolbar` slots and `extras`, each a list of tool
/// groups), the older flat `hidden` list, the five Show flags, and `disableHiddenShortcuts` (extra tools answer no key). `loadPreset` reads a `.tbr`
/// toolbar preset into them first (its lists, where `toolbar` / `extras` aren't given too, its Show
/// flags, where they aren't given too, and its tool letters, taken with no conflict check);
/// `letters` sets tool letters the same way, after a preset's; `savePreset` writes the result as
/// one. A `hidden` list given with lists or a preset moves its tools to Extra Tools after them.
/// A preset that can't be read or written changes nothing; `apply: false` keeps no setting.
/// Returns the resulting layout and the flags in force.
fn toolbar(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "edit.toolbar";
    let preset = match p.get("loadPreset").filter(|v| !v.is_null()) {
        None => None,
        Some(v @ Value::Object(_)) => {
            let (bytes, _) = crate::preset_import_cmds::file_bytes_limited(v, cmd, ".tbr file", toolbar_presets::MAX_BYTES)?;
            Some(toolbar_presets::read(&bytes).map_err(|e| bad(cmd, e))?)
        }
        Some(_) => return Err(bad(cmd, "`loadPreset` is {\"path\": …} or {\"data\": base64}")),
    };
    let save = file_target(cmd, p.get("savePreset"))?;
    // Tool letters taken as a preset's are (`""`: none): the Customize Toolbar dialog saves the
    // letters it shows this way.
    let letters = match p.get("letters").filter(|v| !v.is_null()) {
        None => None,
        Some(Value::Object(given)) => Some(
            given
                .iter()
                .map(|(name, letter)| {
                    let tool = ToolbarCustomization::tool_name(name).ok_or_else(|| bad(cmd, format!("`letters`: `{name}` is not a tool")))?;
                    let letter = match letter.as_str() {
                        Some("") => None,
                        Some(text) => Some(toolbar_presets::letter(text).ok_or_else(|| bad(cmd, format!("`letters`: `{text}` is not a letter A-Z")))?),
                        None => return Err(bad(cmd, format!("`letters`: the letter of `{name}` is a string"))),
                    };
                    Ok((tool, letter))
                })
                .collect::<Result<Vec<_>>>()?,
        ),
        Some(_) => return Err(bad(cmd, "`letters` maps tool names to a letter, or \"\" for none")),
    };
    let ids = |k: &str| -> Option<Vec<String>> { p.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()) };
    // A list of groups; a bare name is a group of one.
    let groups = |k: &str| -> Result<Option<Vec<Vec<String>>>> {
        let Some(v) = p.get(k).filter(|v| !v.is_null()) else { return Ok(None) };
        let list = v.as_array().ok_or_else(|| bad("edit.toolbar", format!("`{k}` needs a list of tool groups")))?;
        let group = |g: &Value| match g {
            Value::Array(a) => Ok(a.iter().filter_map(Value::as_str).map(str::to_string).collect()),
            Value::String(name) => Ok(vec![name.clone()]),
            _ => Err(bad("edit.toolbar", format!("`{k}` needs a list of tool groups"))),
        };
        list.iter().map(group).collect::<Result<Vec<Vec<String>>>>().map(Some)
    };
    let (given_toolbar, given_extras) = (groups("toolbar")?, groups("extras")?);
    // Tools a given extras list names leave any toolbar that wasn't given too, the preset's or the
    // current one; a given toolbar keeps them, as a tool listed twice keeps its toolbar place.
    let named: Vec<String> = given_extras.iter().flatten().flatten().filter_map(|n| ToolbarCustomization::tool_name(n)).collect();
    let without_named = |groups: &[Vec<String>]| -> Vec<Vec<String>> {
        groups.iter().map(|g| g.iter().filter(|t| ToolbarCustomization::tool_name(t).is_none_or(|t| !named.contains(&t))).cloned().collect()).collect()
    };
    let toolbar = given_toolbar.or_else(|| preset.as_ref().map(|preset| without_named(&preset.toolbar)));
    let extras = given_extras.or_else(|| preset.as_ref().map(|preset| preset.extras.clone()));
    let mut next = s.prefs().clone();
    {
        let pr = &mut next;
        if p.get("reset").and_then(Value::as_bool) == Some(true) {
            pr.toolbar = ToolbarCustomization::default();
        }
        if let Some(h) = ids("hidden") {
            pr.toolbar.hidden = h;
        }
        // A preset's Show flags come first, so the ones given here still win.
        if let Some(preset) = &preset {
            pr.toolbar.show_more = preset.show_more;
            pr.toolbar.show_colors = preset.show_colors;
            pr.toolbar.show_quick_mask = preset.show_quick_mask;
            pr.toolbar.show_screen_mode = preset.show_screen_mode;
            pr.toolbar.show_add_images = preset.show_add_images;
            pr.toolbar.disable_hidden_shortcuts = preset.disable_hidden_shortcuts;
        }
        // The five Show flags (#14622, #25470) and `disableHiddenShortcuts` (#12594): each one given is stored as given,
        // after `reset` has put every one back to its default.
        for (key, shown) in [
            ("showMore", &mut pr.toolbar.show_more),
            ("showColors", &mut pr.toolbar.show_colors),
            ("showQuickMask", &mut pr.toolbar.show_quick_mask),
            ("showScreenMode", &mut pr.toolbar.show_screen_mode),
            ("showAddImages", &mut pr.toolbar.show_add_images),
            ("disableHiddenShortcuts", &mut pr.toolbar.disable_hidden_shortcuts),
        ] {
            if let Some(on) = p.get(key).and_then(Value::as_bool) {
                *shown = on;
            }
        }
        if toolbar.is_some() || extras.is_some() {
            let current = pr.toolbar.layout();
            let toolbar = toolbar.clone().unwrap_or_else(|| without_named(&current.toolbar));
            let extras = extras.clone().unwrap_or(current.extras);
            // The new layout holds the hidden tools now: a `hidden` list given too moves its tools
            // to the extras, after the lists (and a preset's) are taken; without one the layout is
            // kept as it was given.
            let hidden = ids("hidden").unwrap_or_default();
            let layout = ToolbarCustomization { toolbar: Some(toolbar), extras: Some(extras), hidden, ..Default::default() }.layout();
            pr.toolbar.hidden.clear();
            pr.toolbar.toolbar = Some(layout.toolbar);
            pr.toolbar.extras = Some(layout.extras);
        }
        if let Some(preset) = &preset {
            toolbar_presets::apply_letters(pr, &preset.letters);
        }
        if let Some(letters) = &letters {
            toolbar_presets::apply_letters(pr, letters);
        }
    }
    let custom = &next.toolbar;
    let layout = custom.layout();
    let mut out = json!({
        "toolbar": layout.toolbar,
        "extras": layout.extras,
        "showMore": custom.show_more,
        "showColors": custom.show_colors,
        "showQuickMask": custom.show_quick_mask,
        "showScreenMode": custom.show_screen_mode,
        "showAddImages": custom.show_add_images,
        "disableHiddenShortcuts": custom.disable_hidden_shortcuts,
    });
    // Written before the change is kept, so a target that can't be written changes nothing.
    if let Some(target) = save {
        let bytes = toolbar_presets::write(&next).map_err(|e| bad(cmd, e))?;
        match target {
            None => out["preset"] = json!(photocraft_paint::tile::b64_encode(&bytes)),
            Some(path) => {
                writable(&path).map_err(|e| bad(cmd, format!("{path}: {e}")))?;
                toolbar_presets::write_file(&path, &bytes).map_err(|e| bad(cmd, format!("{path}: {e}")))?;
                out["presetPath"] = json!(path);
            }
        }
    }
    // The letters the call set (a preset's, then the given ones), as they are now: a caller showing
    // the result leaves every other tool's letter alone.
    let set: Vec<&str> = preset.iter().flat_map(|p| &p.letters).chain(letters.iter().flatten()).map(|(tool, _)| tool.as_str()).collect();
    if preset.is_some() || letters.is_some() {
        out["letters"] = toolbar_presets::letters(&next, &set);
    }
    // `apply: false` previews: the reply (and a preset written) say what the call would leave, and
    // nothing is kept. The Customize Toolbar dialog shows a loaded preset this way until Done.
    if p.get("apply").and_then(Value::as_bool) != Some(false) {
        s.edit_prefs(|pr| *pr = next);
    }
    Ok(out)
}

macro_rules! spec {
    ($id:literal, $label:literal, [$($m:literal),*], $sc:expr, $params:literal, $run:expr, $journal:expr) => {
        CommandSpec { id: $id, label: $label, menu: &[$($m),*], shortcut: $sc, params: $params, enabled: always, run: $run, journal: $journal }
    };
}

macro_rules! section {
    ($id:literal, $label:literal) => {
        section!($id, $label, None)
    };
    ($id:literal, $label:literal, $shortcut:expr) => {
        CommandSpec { id: $id, label: $label, menu: &["Edit", "Preferences"], shortcut: $shortcut, params: r##"{}"##, enabled: always, run: |s, _| preferences_section(s, &json!({"__section": section_of($id)})), journal: false }
    };
}

fn section_of(id: &str) -> &str {
    id.rsplit('.').next().unwrap_or("general")
}

/// Preference command specs.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "prefs.get",
            "Get Preferences",
            [],
            None,
            r##"{"path":"section.key"?=everything (e.g. "performance.historyStates", "colorSettings.workingRgb")}"##,
            prefs_get,
            false
        ),
        spec!(
            "prefs.set",
            "Set Preferences",
            [],
            None,
            r##"{"path":"section.key","value":json} or {"values":{"section.key":json,…}} (validated; all or nothing)"##,
            prefs_set,
            false
        ),
        spec!(
            "prefs.reset",
            "Reset Preferences",
            [],
            None,
            r##"{"path":str? (section or dotted key),"section":str? (same selector, used when path is omitted or null)}. Reset everything when both selectors are omitted or null."##,
            prefs_reset,
            false
        ),
        CommandSpec {
            id: RESET_ON_QUIT,
            label: "Reset Preferences On Quit",
            menu: &[],
            shortcut: None,
            params: "{} → {scheduled:true} (applied when the desktop app running this session quits)",
            enabled: always,
            run: reset_on_quit,
            journal: false,
        },
        CommandSpec {
            id: RESET_WARNING_DIALOGS,
            label: "Reset All Warning Dialogs",
            menu: &[],
            shortcut: None,
            params: "{} → {reset:count}",
            enabled: always,
            run: reset_warning_dialogs,
            journal: false,
        },
        // Photoshop: ⌘K opens Preferences › General (⌘, is Layer › Hide Layers).
        section!("edit.preferences.general", "General…", Some("Cmd+K")),
        section!("edit.preferences.interface", "Interface…"),
        section!("edit.preferences.workspace", "Workspace…"),
        section!("edit.preferences.notifications", "Notifications…"),
        section!("edit.preferences.tools", "Tools…"),
        section!("edit.preferences.historyLog", "History & Content Credentials…"),
        section!("edit.preferences.fileHandling", "File Handling…"),
        section!("edit.preferences.export", "Export…"),
        section!("edit.preferences.performance", "Performance…"),
        section!("edit.preferences.scratchDisks", "Scratch Disks…"),
        section!("edit.preferences.cursors", "Cursors…"),
        section!("edit.preferences.transparencyAndGamut", "Transparency & Gamut…"),
        section!("edit.preferences.unitsAndRulers", "Units & Rulers…"),
        section!("edit.preferences.guidesGridAndSlices", "Guides, Grid & Slices…"),
        section!("edit.preferences.plugIns", "Plugins…"),
        section!("edit.preferences.type", "Type…"),
        section!("edit.preferences.enhancedControls", "Enhanced Controls…"),
        section!("edit.preferences.rawDefaults", "RAW Defaults…"),
        section!("edit.preferences.integrations", "Integrations…"),
        spec!(
            "edit.keyboardShortcuts",
            "Keyboard Shortcuts…",
            ["Edit"],
            Some("Cmd+Alt+Shift+K"),
            r##"{"set":{"<command id>|tools.temporary.hand|zoomIn|zoomOut":"Cmd+Shift+X"|""(remove)|null(default)}?,"alternates":{"<command id>":["F3",…]|[](none)|null(default)}?,"reset":true|["<id>",…]?,"removeConflicts":bool=true,"allowUnknown":bool=false (bind ids that are not registered commands, such as actions.play:<name>),"checkMenuKeys":bool=true (false skips the rule that a menu command's key in `set`, `alternates` or `sets` holds Ctrl/Cmd or an F-key, and that a tool's key is a letter A-Z; the Keyboard Shortcuts dialog checks each key as it is typed and sends false with its OK, so keys from an imported .kys keep their handling),"applyToAll":bool=false (Apply to All Commands: a key a tool gets in `set` also goes to the same tool inside every workspace, Select and Mask and Content-Aware Fill, taken from the workspace's other keys; the reply's changedInUse names those, as "Taskspaces > <workspace> > <command>"),"filter":str?,"list":bool=false,"importKys":"<.kys XML>"|{"path":".kys"}?,"useSet":"<name>"|""(defaults)?,"saveSet":"<name>"?,"deleteSet":"<name>"?,"sets":{"<name>":{"shortcuts":{…},"alternateShortcuts":{…}}}?,"activeSet":"<name>"|""?,"exportKys":true|{"path":".kys"}?,"summarize":true|{"mac":bool,"path":".html"}?} (with a path the file is written and the reply has kysPath/htmlPath instead of kys/html)"##,
            keyboard_shortcuts,
            true
        ),
        spec!(
            "edit.menus",
            "Menus…",
            ["Edit"],
            Some("Cmd+Alt+Shift+M"),
            r##"{"hide":["<id>",…]?,"show":["<id>",…]?,"color":{"<id>":"none|red|orange|yellow|green|seafoam|blue|indigo|magenta|fuchsia|violet|gray"}? (a colour other than none only for an id the menus list),"reset":bool=false,"useSet":"<name>"|""(the built-in set)? (loads it before the other changes),"saveSet":"<name>"? (saves the menus as they end up and uses it; New is a saveSet under a fresh name),"deleteSet":"<name>"?,"sets":{"<name>":{"hidden":[…],"colors":{…}}}? (replaces every saved set, as the dialog's OK does),"activeSet":"<name>"|""?} → the menus as they now are, plus sets, activeSet, defaultsName and modified (the menus differ from the set in use: the dialog marks it "(modified)"). <id>: a command id, a submenu id ("Edit > Paste Special") or a panel menu item id ("panel:<panel>/<command key>", "panel:info/info.colorSamplers")"##,
            menus,
            true
        ),
        CommandSpec {
            id: super::save_formats::COMMAND,
            label: "Customize Save Dialog File Formats…",
            menu: &["Edit"],
            shortcut: None,
            params: r#"{"list":true?,"enabled":[str,…]?,"disabled":[str,…]?} (omit all keys or pass list alone to read; pass both orders to replace them)"#,
            enabled: always,
            run: super::save_formats::command,
            journal: false,
        },
        spec!(
            "edit.toolbar",
            "Toolbar…",
            ["Edit"],
            None,
            r##"{"toolbar":[["<tool>",…],…]?,"extras":[["<tool>",…],…]?,"hidden":["<tool>",…]?,"showMore":bool?,"showColors":bool?,"showQuickMask":bool?,"showScreenMode":bool?,"showAddImages":bool?,"disableHiddenShortcuts":bool?,"reset":bool=false,"apply":bool=true,"loadPreset":{"path":".tbr"}|{"data":base64}?,"letters":{"<tool>":"<A-Z>"|""}?,"savePreset":true|{"path":".tbr"}?} (a .tbr toolbar preset: loading takes its lists, Show flags, `disableHiddenShortcuts` and tool letters, then the other params apply; `letters` sets tool letters as a preset does, with no conflict check; saving writes the result to the path, given back as `presetPath`, or without one returns it as base64 `preset`; with a preset loaded or `letters` given, `letters` gives the letter of each tool they set; a `hidden` list given with lists or a preset moves its tools to Extra Tools after them; `apply: false` keeps no setting, but still writes a `savePreset` path)"##,
            toolbar,
            true
        ),
    ]
}
