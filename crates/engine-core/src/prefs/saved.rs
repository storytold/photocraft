//! The settings file's document: the preferences together with Edit › Color Settings and the
//! preset libraries ([`SavedPrefs`]), how it is read, and the session methods that move it in and
//! out.

use crate::color_cmds::ColorExt;
use crate::presets::PresetsExt;
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    InvalidPref, PREFS_VERSION, Preferences, SECTIONS, SMALL_ADDRESS_SPACE, accepted_effect_cache_mb, keyed, migrate_integrations, read_lenient, set_path,
    strip_nulls, theme_ids,
};
use crate::Session;

/// Everything PhotoCraft keeps in its settings file: the preferences at the top level (their
/// sections as `[general]`, `[interface]`, ...), Edit › Color Settings as `colorSettings` and the
/// preset libraries as `presets`. The type the settings store holds
/// (`craft::settings::SettingsStore<SavedPrefs>`); [`SavedPrefsExt::saved_prefs`] and
/// [`SavedPrefsExt::set_saved_prefs`] move it in and out of the session.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SavedPrefs {
    /// The preferences.
    #[serde(flatten)]
    pub prefs: Preferences,
    /// Edit › Color Settings.
    pub color_settings: crate::color_cmds::ColorSettings,
    /// The preset libraries, as [`PresetState::to_json`](crate::presets::PresetState::to_json) writes them.
    pub presets: Value,
}

/// Written through [`strip_nulls`]: TOML has no null, and the store refuses a document holding one
/// at any depth. A null in these files always means "not set", which a missing key reads as too.
impl Serialize for SavedPrefs {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut v = self.prefs.to_json();
        if let Value::Object(m) = &mut v {
            // Match inks by RGB when SettingsStore merges concurrent saves.
            m.insert("toolColors".into(), super::tool_colors::encode(&self.prefs.tool_colors));
            m.insert("colorSettings".into(), serde_json::to_value(&self.color_settings).map_err(serde::ser::Error::custom)?);
            m.insert("presets".into(), self.presets.clone());
            // The default dark theme stays out of the file. A build before version 4 takes its id for a choice, as its
            // own default is another id, and writes it to the suite's selection, where every Craft app follows it.
            if let Some(interface) = m.get_mut("interface").and_then(Value::as_object_mut)
                && interface.get("darkTheme").is_some_and(|id| id == theme_ids::MEDIUM_GRAY)
            {
                interface.remove("darkTheme");
            }
        }
        strip_nulls(&mut v);
        v.serialize(serializer)
    }
}

/// The key of Preferences › Type › Show Font Names in English in the `type` section, which the migrations to version 3
/// reset when it holds `true`, which cannot be told from the old default.
const FONT_NAMES_IN_ENGLISH: &str = "showFontNamesInEnglish";

impl craft::settings::Settings for SavedPrefs {
    const APP_ID: &'static str = "photocraft";
    /// 3: Show Font Names in English stored as chosen (before, a stored `true` cannot be told from the old default).
    /// 4: `craft.artcraft` is the navy theme (before, the mid grey: [`theme_ids::MEDIUM_GRAY`]). A build that reads up to
    /// version 3 opens the file read-only, so it cannot save the old meaning of the id over a choice made since.
    const SCHEMA_VERSION: u32 = 4;

    fn migrate(from: u32, doc: &mut craft::settings::DocumentMut) -> Result<(), craft::settings::MigrateError> {
        if from == 1
            && let Some(options) = doc.get_mut("toolOptions").and_then(|v| v.as_table_like_mut())
        {
            let flat = options.remove("transform_reference_point");
            let nested = options.get_mut("transform").and_then(|v| v.as_table_like_mut()).and_then(|v| v.remove("showReferencePoint"));
            let legacy = nested.filter(|v| v.as_bool().is_some()).or_else(|| flat.filter(|v| v.as_bool().is_some()));
            if let Some(legacy) = legacy
                && doc.get("tools").is_none_or(|tools| tools.is_table_like() && tools.get("showReferencePoint").is_none())
            {
                doc["tools"]["showReferencePoint"] = legacy;
            }
        }
        // Every key is saved, chosen or not: before version 3 a stored `true` for Show Font Names in English cannot be
        // told from the old default, so an explicit choice is reset too; it is off now as in the reference application
        // (#10321).
        if from == 2
            && let Some(type_prefs) = doc.get_mut("type").and_then(|v| v.as_table_like_mut())
            && type_prefs.get(FONT_NAMES_IN_ENGLISH).and_then(|v| v.as_bool()) == Some(true)
        {
            type_prefs.remove(FONT_NAMES_IN_ENGLISH);
        }
        if from == 3 {
            theme_ids::move_in_document(doc);
        }
        Ok(())
    }
}

/// Reads a `preferences.json` written by [`SavedPrefsExt::prefs_to_json`] (the file before
/// `config.toml`), with its migrations: the old shift-key default, the single-theme preference,
/// the `sr` catalog, the renamed command ids, the transform reference point, a stored `true` for Show Font Names in
/// English and the medium gray theme's own id. Missing keys
/// keep their defaults and unknown keys are ignored. A value of the wrong type (a
/// hand-edited `"recentFileCount": "ten"`) keeps its default and everything else still loads
/// (#6611); the returned list names those values. Only text that isn't a JSON object fails as a
/// whole.
pub fn parse_prefs_json(s: &str) -> std::result::Result<(SavedPrefs, Vec<InvalidPref>), String> {
    let mut v: Value = serde_json::from_str(s).map_err(|e| format!("preferences: {e}"))?;
    if !v.is_object() {
        return Err("preferences: expected a JSON object".into());
    }
    // Files before version 2 hold Use Shift Key for Tool Switch off because that was the default
    // when they were written: every key is saved, chosen or not. Like Photoshop it is on by
    // default now (#3528), so those files take the new default (#5647: a tool letter pressed again
    // kept cycling its group).
    if v.get("version").and_then(Value::as_u64).unwrap_or(0) < 2
        && let Some(tools) = v.get_mut("tools").and_then(Value::as_object_mut)
        && tools.get("useShiftKeyForToolSwitch") == Some(&json!(false))
    {
        tools.remove("useShiftKeyForToolSwitch");
    }
    // Likewise Show Font Names in English before version 3: a stored `true` cannot be told from the old default, so an
    // explicit choice is reset too. It is off now (#10321), so a non-English interface lists fonts by their own names.
    if v.get("version").and_then(Value::as_u64).unwrap_or(0) < 3
        && let Some(type_prefs) = v.get_mut("type").and_then(Value::as_object_mut)
        && type_prefs.get(FONT_NAMES_IN_ENGLISH) == Some(&json!(true))
    {
        type_prefs.remove(FONT_NAMES_IN_ENGLISH);
    }
    if v.get("version").and_then(Value::as_u64).unwrap_or(0) < 4
        && let Some(interface) = v.get_mut("interface").and_then(Value::as_object_mut)
    {
        theme_ids::move_in_json(interface);
    }
    // Saved preferences before appearance modes had one concrete theme. Preserve its appearance
    // instead of silently switching established users to Auto.
    if let Some(interface) = v.get_mut("interface").and_then(Value::as_object_mut)
        && !interface.contains_key("appearanceMode")
        && let Some((id, dark)) = interface.get("theme").and_then(Value::as_str).and_then(theme_ids::alias)
    {
        let (mode, slot) = if dark { ("dark", "darkTheme") } else { ("light", "lightTheme") };
        interface.insert("appearanceMode".into(), json!(mode));
        // A partially migrated file may already contain a newer theme selection (#5139).
        interface.entry(slot).or_insert_with(|| json!(id));
    }
    // The Serbian interface catalog was `sr`; since the catalogs moved to craft-i18n it is
    // `sr-latn`, the same Latin text.
    if let Some(language) = v.get_mut("interface").and_then(|interface| interface.get_mut("language"))
        && language.as_str().is_some_and(|code| code.eq_ignore_ascii_case("sr"))
    {
        *language = json!("sr-latn");
    }
    if let Some(integrations) = v.get_mut("integrations") {
        migrate_integrations(integrations);
    }
    migrate_reference_point(&mut v);
    remap_command_ids(&mut v);
    let color = v.as_object_mut().and_then(|m| m.remove("colorSettings"));
    let presets = v.as_object_mut().and_then(|m| m.remove("presets")).unwrap_or(Value::Null);
    let mut invalid = Vec::new();
    let prefs: Preferences = read_lenient(v, &[], &mut invalid);
    let color_settings = color.map(|c| read_lenient(c, &["colorSettings"], &mut invalid)).unwrap_or_default();
    Ok((SavedPrefs { prefs, color_settings, presets }, invalid))
}

/// The transform bar's remembered visibility became a Tools preference. A file that already
/// has the preference keeps its value, including an explicit false.
fn migrate_reference_point(v: &mut Value) {
    let Some(prefs) = v.as_object_mut() else { return };
    let Some(options) = prefs.get_mut("toolOptions").and_then(Value::as_object_mut) else { return };
    let flat = options.remove("transform_reference_point");
    let nested = options.get_mut("transform").and_then(Value::as_object_mut).and_then(|v| v.remove("showReferencePoint"));
    let legacy = nested.filter(Value::is_boolean).or_else(|| flat.filter(Value::is_boolean));
    if let Some(legacy) = legacy
        && let Some(tools) = prefs.entry("tools").or_insert_with(|| json!({})).as_object_mut()
    {
        tools.entry("showReferencePoint").or_insert(legacy);
    }
}

/// [`parse_prefs_json`] as the settings store's legacy import calls it
/// (`craft::settings::LegacyFile::parse`): the file's bytes in, the values reset as the store's
/// section errors out.
pub fn parse_legacy_prefs(bytes: &[u8]) -> std::result::Result<(SavedPrefs, Vec<craft::settings::SectionError>), String> {
    let text = std::str::from_utf8(bytes).map_err(|e| format!("preferences: {e}"))?;
    let (mut saved, invalid) = parse_prefs_json(text)?;
    remap_legacy_window_ids(&mut saved.prefs);
    Ok((saved, invalid.iter().map(reset_value).collect()))
}

/// Old JSON could store a floating Properties window with its high bit set. Dock window IDs
/// identify windows, while panel names hold their placement references. Give each out-of-range
/// ID one unused TOML integer, shared across the live, named and old Reset layouts.
fn remap_legacy_window_ids(prefs: &mut Preferences) {
    const MAX_TOML_ID: u64 = i64::MAX as u64;
    let windows: Vec<_> = std::iter::once(&mut prefs.panel_layout)
        .chain(prefs.workspaces.values_mut())
        .filter_map(|layout| layout.get_mut("docking")?.as_object_mut())
        .flat_map(|workspace| workspace.iter_mut())
        .filter(|(name, _)| matches!(name.as_str(), "layout" | "saved"))
        .filter_map(|(_, layout)| layout.get_mut("floating")?.as_array_mut())
        .flatten()
        .filter_map(|window| window.get_mut("id"))
        .collect();
    let used: BTreeSet<_> = windows.iter().filter_map(|id| id.as_u64()).collect();
    let free = (1..=MAX_TOML_ID).filter(|id| !used.contains(id));
    let remapped: BTreeMap<_, _> = used.range((MAX_TOML_ID + 1)..).copied().zip(free).collect();
    for id in windows {
        if let Some(replacement) = id.as_u64().and_then(|old| remapped.get(&old)) {
            *id = json!(replacement);
        }
    }
}

/// [`parse_legacy_prefs`] over the store's read of the one legacy path ([`store_options`] names only
/// [`LEGACY_PREFS_FILE`]): a missing file or a failed read is no import.
pub fn parse_legacy_slots(
    reads: &[std::result::Result<Option<&[u8]>, &std::io::Error>],
) -> std::result::Result<(SavedPrefs, Vec<craft::settings::SectionError>), String> {
    match reads.first() {
        Some(Ok(Some(bytes))) => parse_legacy_prefs(bytes),
        Some(Ok(None)) | None => Err(format!("{LEGACY_PREFS_FILE} is missing")),
        Some(Err(e)) => Err(format!("{LEGACY_PREFS_FILE}: {e}")),
    }
}

/// The file the preferences lived in before `config.toml`, in the same folder. The settings store imports it while
/// there is no `config.toml` and never writes or removes it, so an older build still finds it.
pub const LEGACY_PREFS_FILE: &str = "preferences.json";

/// The settings store's options for the folder `dir` (in memory without one): `config.toml` there, importing
/// [`LEGACY_PREFS_FILE`] through [`parse_legacy_prefs`] while there is none.
#[cfg(not(target_arch = "wasm32"))]
pub fn store_options(dir: Option<&std::path::Path>) -> craft::settings::OpenOptions<SavedPrefs> {
    let location = dir.map_or(craft::settings::Location::Memory, |dir| craft::settings::Location::Dir(dir.to_path_buf()));
    let legacy = dir.map(|dir| craft::settings::LegacyFile { paths: vec![dir.join(LEGACY_PREFS_FILE)], parse: parse_legacy_slots }).into_iter().collect();
    craft::settings::OpenOptions::new(location).legacy(legacy)
}

/// The preferences saved in `dir` as the app's settings store loads them, read without opening the store
/// (`craft::settings::SettingsStore::read`, which writes nothing): the launch reads before the window opens and
/// `photocraft-cli mcp`. Defaults without a folder.
#[cfg(not(target_arch = "wasm32"))]
pub fn read_saved(dir: Option<&std::path::Path>) -> SavedPrefs {
    craft::settings::SettingsStore::read(&store_options(dir)).0
}

/// Takes the session's form of the preset libraries as what `store` loaded (#20819): a file an
/// older version wrote spells out the built-in libraries, which the session leaves out. Only the
/// store's value and merge base change; nothing is written. The file takes the new form at its
/// next save, and as the left-out libraries are then in neither this store's base nor its value,
/// that save leaves alone a library another instance changed meanwhile, whenever it saved.
/// Returns whether the form differed.
#[cfg(not(target_arch = "wasm32"))]
pub fn settle_loaded(store: &mut craft::settings::SettingsStore<SavedPrefs>, session: &Session) -> bool {
    let presets = session.saved_prefs().presets;
    store.update_loaded(|p| p.presets = presets)
}

/// A value the load reset, in the form the settings store reports it: the dotted key path as the
/// section, the value the file held as the message.
pub fn reset_value(bad: &InvalidPref) -> craft::settings::SectionError {
    craft::settings::SectionError { section: bad.path(), message: format!("unreadable value {}", bad.value) }
}

/// Applies [`theme_ids::command_id`] once to the saved command ids: the keys of `shortcuts`,
/// `alternateShortcuts` and `menus.colors`, and the items of `menus.hidden`.
fn remap_command_ids(v: &mut Value) {
    fn remap_keys(map: Option<&mut Value>) {
        if let Some(Value::Object(m)) = map {
            *m = std::mem::take(m).into_iter().map(|(id, item)| (theme_ids::command_id(&id), item)).collect();
        }
    }
    remap_keys(v.get_mut("shortcuts"));
    remap_keys(v.get_mut("alternateShortcuts"));
    if let Some(menus) = v.get_mut("menus") {
        remap_keys(menus.get_mut("colors"));
        if let Some(Value::Array(hidden)) = menus.get_mut("hidden") {
            for id in hidden {
                if let Value::String(s) = id {
                    *s = theme_ids::command_id(s);
                }
            }
        }
    }
}

/// The settings file on a session: preferences, colour settings and presets together.
pub trait SavedPrefsExt {
    /// Everything persisted as one JSON document: the preferences plus `colorSettings`.
    fn prefs_to_json(&self) -> String;
    /// [`Self::prefs_to_json`] as a JSON tree (frontends merge it with what storage holds).
    fn prefs_value(&self) -> Value;
    /// Restore preferences saved by [`Self::prefs_to_json`]: [`parse_prefs_json`], then
    /// [`Self::set_saved_prefs`]. The returned list names the values both left at their
    /// defaults. Only text that isn't a JSON object fails as a whole.
    fn load_prefs_json(&mut self, s: &str) -> std::result::Result<Vec<InvalidPref>, String>;
    /// Everything the settings file holds, as the session has it now, except that a Memory Usage the
    /// load converted stays as the file had it until it is changed or reset.
    fn saved_prefs(&self) -> SavedPrefs;
    /// Takes `saved` as the session's preferences, colour settings and presets, from either source
    /// (the settings file, or an older `preferences.json` through [`parse_prefs_json`]), and
    /// applies the engine-side ones. Values that read but that this build no longer accepts are
    /// put back to their defaults (or the nearest accepted value) and returned.
    fn set_saved_prefs(&mut self, saved: SavedPrefs) -> Vec<InvalidPref>;
}

impl SavedPrefsExt for Session {
    fn prefs_to_json(&self) -> String {
        serde_json::to_string_pretty(&self.prefs_value()).unwrap_or_default()
    }

    fn prefs_value(&self) -> Value {
        let mut prefs = self.prefs().clone();
        self.prefs.keep_stored_memory(&mut prefs.performance);
        let mut v = prefs.to_json();
        if let Value::Object(m) = &mut v {
            m.insert("colorSettings".into(), serde_json::to_value(&self.color().settings).unwrap_or(Value::Null));
            m.insert("version".into(), json!(PREFS_VERSION));
            m.insert("presets".into(), self.presets().to_json(self));
        }
        v
    }

    fn load_prefs_json(&mut self, s: &str) -> std::result::Result<Vec<InvalidPref>, String> {
        let (saved, mut invalid) = parse_prefs_json(s)?;
        invalid.extend(self.set_saved_prefs(saved));
        // Loading the preferences is the launch: the settings read only then take effect (#14319).
        self.prefs.launch();
        Ok(invalid)
    }

    fn saved_prefs(&self) -> SavedPrefs {
        // As the file holds them, without nulls (`strip_nulls`): otherwise the store, which loaded
        // them from the file, never finds them equal and every launch rewrites the file.
        let mut presets = self.presets().to_saved_json(self);
        strip_nulls(&mut presets);
        let mut prefs = self.prefs().clone();
        self.prefs.keep_stored_memory(&mut prefs.performance);
        SavedPrefs { prefs, color_settings: self.color().settings.clone(), presets }
    }

    fn set_saved_prefs(&mut self, saved: SavedPrefs) -> Vec<InvalidPref> {
        let SavedPrefs { mut prefs, color_settings, presets } = saved;
        let mut invalid = Vec::new();
        // The retired read-only mode becomes Ignore, preserving the user's opt-out from automatic writes.
        let raw = &mut prefs.raw_defaults;
        raw.set_ignore_sidecars(raw.ignore_xmp_sidecars || !raw.write_xmp_sidecars);
        // An Effect Cache the field no longer accepts (above the 32-bit cap, saved before the cap
        // or by a 64-bit build; a hand-edited 0) loads as the nearest value it does. Otherwise
        // Apply from another Preferences tab, which validates every value, would reject it.
        prefs.performance.effect_cache_mb = accepted_effect_cache_mb(prefs.performance.effect_cache_mb, SMALL_ADDRESS_SPACE);
        let stored_performance = prefs.performance.clone();
        prefs.performance.adopt_memory_percent(crate::memory::reachable_memory());
        prefs.global_light = super::normalize_global_light(prefs.global_light);
        // Open Recent slots change with the file list. Old bindings must not reserve keys,
        // even after switching to a saved shortcut set.
        let active = (&mut prefs.shortcuts, &mut prefs.alternate_shortcuts);
        let sets = prefs.shortcut_sets.values_mut().map(|set| (&mut set.shortcuts, &mut set.alternate_shortcuts));
        for (main, alternates) in std::iter::once(active).chain(sets) {
            main.retain(|id, _| !id.starts_with("file.openRecent."));
            alternates.retain(|id, _| !id.starts_with("file.openRecent."));
        }
        invalid.extend(settle_tool_keys(&mut prefs));
        // Also a merge of another window's save: documents that are open keep their proof profile.
        crate::color_cmds::replace_settings(self, color_settings);
        // A number outside 0..MAX reads, but `validate_settings` would then refuse every later
        // Color Settings edit: reset it like an unreadable value.
        let gain = self.color().settings.spot_dot_gain;
        if !(gain.is_finite() && (0.0..=photocraft_compose::multichannel::MAX_SPOT_DOT_GAIN).contains(&gain)) {
            invalid.push(InvalidPref { keys: vec!["colorSettings".into(), "spotDotGain".into()], value: json!(gain) });
            self.color_mut().settings.spot_dot_gain = photocraft_compose::multichannel::SPOT_DOT_GAIN;
        }
        // A field value outside 1.00..3.00 (a hand-edited file) loads as the default, as an
        // unreadable one does; `validate_settings` would refuse every later edit otherwise.
        let gamma = self.color().settings.blend_text_gamma;
        if !(gamma.is_finite() && (crate::color_cmds::MIN_TEXT_GAMMA..=photocraft_compose::psblend::MAX_TEXT_GAMMA).contains(&gamma)) {
            invalid.push(InvalidPref { keys: vec!["colorSettings".into(), "blendTextGamma".into()], value: json!(gamma) });
            self.color_mut().settings.blend_text_gamma = photocraft_compose::psblend::TEXT_GAMMA;
        }
        // Desaturate Monitor Colors By past 100 % (a hand-edited file) loads as the default, for
        // the same reason (#14244).
        let desaturate = self.color().settings.desaturate_monitor_colors;
        if desaturate > crate::color_cmds::MAX_MONITOR_DESATURATION {
            invalid.push(InvalidPref { keys: vec!["colorSettings".into(), "desaturateMonitorColors".into()], value: json!(desaturate) });
            self.color_mut().settings.desaturate_monitor_colors = crate::color_cmds::DEFAULT_MONITOR_DESATURATION;
        }
        photocraft_compose::psblend::set_text_gamma(self.color().settings.text_gamma());
        photocraft_compose::multichannel::set_spot_dot_gain(self.color().settings.spot_dot_gain);
        self.prefs.edit(|p| *p = prefs);
        self.prefs.loaded_memory(&stored_performance);
        self.load_saved_presets_json(presets);
        self.apply_prefs();
        invalid
    }
}

/// A tool's key read from the settings that is not a letter A-Z goes, and the tool keeps its default; the load
/// reports it like any value it put back (#14308). Shift with a letter is stored as the letter, as the dialog stores it.
fn settle_tool_keys(prefs: &mut Preferences) -> Vec<InvalidPref> {
    let mut invalid = Vec::new();
    prefs.shortcuts.retain(|id, key| {
        if !super::shortcuts::is_tool_key(id) {
            return true;
        }
        if !super::shortcuts::tool_key_allowed(key) {
            invalid.push(InvalidPref { keys: vec!["shortcuts".into(), id.clone()], value: json!(key) });
            return false;
        }
        if let Some(stored) = super::shortcuts::tool_key_stored(key) {
            *key = stored;
        }
        true
    });
    invalid
}

/// Full JSON view used by `prefs.get`: preferences plus `colorSettings`.
pub(super) fn prefs_view(s: &Session) -> Value {
    let mut v = s.prefs().to_json();
    if let Value::Object(m) = &mut v {
        m.insert("colorSettings".into(), serde_json::to_value(&s.color().settings).unwrap_or(Value::Null));
    }
    // Old clients read the single-theme preference: the theme the appearance mode shows.
    if let Some(interface) = v.get_mut("interface").and_then(Value::as_object_mut) {
        interface.insert("theme".into(), json!(s.prefs().interface.shown_theme()));
    }
    v
}

/// The preferences and colour settings a `prefs.set` batch builds before the session keeps them.
pub(super) struct Candidate {
    pub(super) prefs: Preferences,
    pub(super) color: crate::color_cmds::ColorSettings,
}

impl Candidate {
    /// The session's preferences and colour settings as they are.
    pub(super) fn of(s: &Session) -> Self {
        Self { prefs: s.prefs().clone(), color: s.color().settings.clone() }
    }
}

/// Set one dotted path, routing `colorSettings.*` to the colour state.
/// Batches defer colour validation until their complete candidate is staged. Returns
/// whether colour settings were touched, including whole-section/root-object updates.
pub(super) fn set_pref(s: &mut Session, path: &str, value: Value, validate_color: bool) -> std::result::Result<bool, String> {
    let mut candidate = Candidate::of(s);
    let color_changed = stage_pref(s, &mut candidate, path, value, validate_color)?;
    if color_changed {
        crate::color_cmds::replace_settings(s, candidate.color);
    }
    s.prefs.edit(|p| *p = candidate.prefs);
    Ok(color_changed)
}

/// Refuses `next` when it changes the deleted workspaces of `current`. The live list is the shell's, and a deletion is
/// judged as its own command: a write by `prefs.set` or `prefs.reset` would skip both.
pub(super) fn keeps_deleted_workspaces(current: &Preferences, next: &Preferences) -> std::result::Result<(), String> {
    if next.deleted_workspaces == current.deleted_workspaces {
        return Ok(());
    }
    Err("`deletedWorkspaces` is read-only: use `window.workspace.deleteWorkspace` and `workspace.restoreDefaults`".into())
}

/// [`set_pref`] on `candidate` instead of the session, which it only reads.
pub(super) fn stage_pref(s: &Session, candidate: &mut Candidate, path: &str, value: Value, validate_color: bool) -> std::result::Result<bool, String> {
    // The section itself or a path inside it: `colorSettingsworkingRgb`, `colorSettings.` and
    // `colorSettings..workingRgb` are none, and the authorization policy doesn't treat them as one.
    if let Some(rest) =
        path.strip_prefix("colorSettings").filter(|r| r.is_empty() || r.strip_prefix('.').is_some_and(|c| c.split('.').all(|part| !part.is_empty())))
    {
        let mut cur = serde_json::to_value(&candidate.color).map_err(|e| e.to_string())?;
        let rest = rest.trim_start_matches('.');
        if rest.is_empty() {
            cur = value;
        } else {
            set_path(&mut cur, rest, value)?;
        }
        let next = serde_json::from_value(cur).map_err(|e| format!("invalid value for `{path}`: {e}"))?;
        if validate_color {
            crate::color_cmds::validate_settings(&next)?;
        }
        candidate.color = next;
        return Ok(true);
    }
    let mut next = candidate.prefs.clone();
    let mut color_changed = false;
    if path.is_empty() || SECTIONS.iter().any(|(id, _)| *id == path) || matches!(path, "shortcuts" | "alternateShortcuts" | "menus" | "toolbar" | "globalLight")
    {
        // Whole section (or everything): merge the object key by key so each value is checked.
        let obj = value.as_object().ok_or_else(|| format!("`{path}` needs an object"))?;
        let current = candidate.prefs.interface.clone();
        let applies = |p: &str, v: &Value| p != "interface.theme" || current.section_theme_changes(v);
        for (k, v) in obj {
            let p = if path.is_empty() { k.clone() } else { format!("{path}.{k}") };
            if path.is_empty() && k == "colorSettings" {
                color_changed |= stage_pref(s, candidate, "colorSettings", v.clone(), validate_color)?;
                continue;
            }
            // A map keyed by command id or set name takes its object whole (its keys hold dots).
            if v.is_object() && keyed(&format!("{p}.")).is_none() && next.get(&p).is_some_and(|c| c.is_object()) {
                for (k2, v2) in v.as_object().into_iter().flatten() {
                    let p2 = format!("{p}.{k2}");
                    if applies(&p2, v2) {
                        next.set_inner(&p2, v2.clone(), true)?;
                    }
                }
            } else if applies(&p, v) {
                next.set_inner(&p, v.clone(), true)?;
            }
        }
    } else {
        next.set_inner(path, value, true)?;
    }
    keeps_deleted_workspaces(&candidate.prefs, &next)?;
    if next.actions.create_single_history_state != candidate.prefs.actions.create_single_history_state && crate::action_history::history_policy_in_use(s) {
        return Err("cannot change action history settings during playback".into());
    }
    candidate.prefs = next;
    Ok(color_changed)
}
