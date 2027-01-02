//! Preset panels: Window › Gradients, Patterns, Styles, Shapes, Tool Presets and Clone Source.
//!
//! Photoshop keeps presets in named groups (folders) that the panels show as thumbnail grids or
//! lists. The engine owns that data so every frontend (GUI, CLI, MCP) sees and edits the same
//! sets through `<kind>.presets.*` commands:
//!
//! - gradients ([`gradients`]): colour + transparency stops; the selected one drives the
//!   Gradient tool (`paint.gradient` without `colors`) and Gradient Fill layers;
//! - patterns ([`patterns`]): groups over the existing pattern library (`pattern.*`);
//! - styles ([`styles`]): layer effects (plus optional blending) applied to the selected layers;
//! - shapes ([`shapes`]): vector shapes for the Custom Shape tool, placed as shape layers;
//! - tool presets ([`tools`]): a tool plus its options (opaque JSON the shell fills in);
//! - clone sources ([`clone_source`]): five source slots with offset, scale, rotation and flip
//!   that `paint.cloneStamp` / `paint.healingBrush` follow;
//! - swatches ([`swatches`]): named colours in their own colour model (commands in
//!   `crate::swatch_cmds`, `.aco`/`.ase` import and export).
//! - curve presets ([`curves`]): the Curves dialog's gear menu (`curves.presets.*`), one file per
//!   preset in our own `.pcrv` format.
//! - Levels presets ([`levels`]): the Properties panel menu of a Levels layer (`levels.presets.*`,
//!   `levels.auto`), one `.plvl` file per preset.
//!
//! The built-in groups are our own (clean-room): colours, styles and shapes were designed here,
//! not copied from Photoshop's presets. User edits persist with the preferences document: see
//! [`PresetState::to_json`] (saved under `"presets"` by [`SavedPrefsExt::prefs_to_json`](crate::prefs::SavedPrefsExt::prefs_to_json)).

pub mod clone_source;
pub mod curves;
pub mod gradients;
pub mod levels;
pub mod patterns;
pub mod shapes;
pub mod styles;
pub mod swatches;
pub mod tools;

#[cfg(test)]
mod curves_preset_file_tests;
#[cfg(test)]
#[path = "presets_pattern_selection_persist_tests.rs"]
mod pattern_selection_persist_tests;
#[cfg(test)]
mod styles_apply_tests;
#[cfg(test)]
mod styles_history_tests;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use craft_tracked::Tracked;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

/// A named folder of presets, optionally holding one level of subgroups (the Gradients panel's
/// Legacy Gradients set, #17550; every other kind leaves it empty).
#[derive(Clone, Debug, PartialEq, Serialize, craft_ui_macros::PlainData)]
pub struct Group<T> {
    pub name: String,
    pub items: Vec<T>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subgroups: Vec<Group<T>>,
}

// Manual `Deserialize`: the derived impl would require `T: Default` for the recursive `subgroups` field
// (serde's imperfect derives), which most preset kinds do not implement.
impl<'de, T> Deserialize<'de> for Group<T>
where
    T: Deserialize<'de>,
{
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::{Error, IgnoredAny, MapAccess, Visitor};
        struct GroupVisitor<T>(std::marker::PhantomData<T>);
        impl<'de, T> Visitor<'de> for GroupVisitor<T>
        where
            T: Deserialize<'de>,
        {
            type Value = Group<T>;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a preset group")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Group<T>, A::Error> {
                let mut name: Option<String> = None;
                let mut items: Vec<T> = Vec::new();
                let mut subgroups: Vec<Group<T>> = Vec::new();
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "name" => name = Some(map.next_value()?),
                        "items" => items = map.next_value()?,
                        "subgroups" => subgroups = map.next_value()?,
                        _ => {
                            let _ = map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                let name = name.ok_or_else(|| Error::missing_field("name"))?;
                Ok(Group { name, items, subgroups })
            }
        }
        deserializer.deserialize_map(GroupVisitor(std::marker::PhantomData))
    }
}

impl<T> Group<T> {
    pub fn new(name: &str, items: Vec<T>) -> Self {
        Group { name: name.into(), items, subgroups: Vec::new() }
    }

    /// Every preset in this group, subgroups included.
    pub fn item_count(&self) -> usize {
        self.items.len() + self.subgroups.iter().map(Group::item_count).sum::<usize>()
    }

    /// Every preset in this group, subgroups included, in drawing order (subgroups first).
    pub fn all_items(&self) -> Vec<&T> {
        let mut out: Vec<&T> = self.subgroups.iter().flat_map(|g| g.all_items()).collect();
        out.extend(self.items.iter());
        out
    }
}

/// Anything with a display name (presets, pattern references).
pub trait Named {
    fn name(&self) -> &str;
    fn set_name(&mut self, n: String);
}

impl Named for String {
    fn name(&self) -> &str {
        self
    }
    fn set_name(&mut self, n: String) {
        *self = n;
    }
}

/// All preset sets plus the panel state the engine needs.
#[derive(Clone, Debug, craft_ui_macros::PlainData)]
pub struct PresetState {
    pub gradients: Vec<Group<gradients::GradientPreset>>,
    /// The Gradient tool's current gradient (Gradients panel selection / gradient picker).
    pub gradient: gradients::GradientPreset,
    pub styles: Vec<Group<styles::StylePreset>>,
    pub shapes: Vec<Group<shapes::ShapePreset>>,
    /// Pattern groups: pattern names per folder (patterns themselves live in the library).
    pub pattern_groups: Vec<Group<String>>,
    /// The pattern the Patterns panel selected (Fill, Pattern fill layers default to it).
    pub pattern: Option<String>,
    pub tool_presets: Vec<tools::ToolPreset>,
    /// Tool Presets › Sort by Tool is on: the list is in tool order, and new presets go to their sorted place.
    pub tool_presets_sorted: bool,
    /// The sets `tool.presets.save` wrote outside the tool presets folder, oldest first; the panel menu lists them by
    /// name while their file exists. A set saved into the folder is listed from there and is not kept here.
    pub tool_preset_sets: Vec<String>,
    /// The user's tool presets folder, whose set files the panel menu lists too. The desktop app sets it at start; it
    /// is not saved. `None` (headless, web) reads no folder; a set saved elsewhere is still dropped from the list once
    /// its file is gone, except on the web.
    pub tool_presets_folder: Option<std::path::PathBuf>,
    /// File › New: named snapshots, separate from the name of the document being created.
    pub documents: Vec<crate::document_preset_cmds::DocumentPreset>,
    /// File › New › Recent: the settings of documents recently created there, newest first.
    pub recent_documents: Vec<crate::document_preset_cmds::DocumentSettings>,
    /// File › Export › Export As: named export configurations.
    pub export_presets: Vec<crate::export_preset_cmds::ExportPreset>,
    pub clone: clone_source::CloneSources,
    /// The user defaults "Make Default" in the Layer Style dialog saves
    /// (effect kind → param set); "Reset to Default" restores them.
    #[plain_data(assume = "JSON values: plain data")]
    pub layer_defaults: BTreeMap<String, Value>,
    /// Session-only Satin settings, superseded by Make Default from any command source.
    #[plain_data(assume = "JSON values: plain data")]
    pub last_satin: Option<Value>,
    /// Swatches panel library.
    #[plain_data(assume = "craft-color-ui swatch groups: plain values and strings")]
    pub swatches: Vec<swatches::SwatchGroup>,
    /// The user contour library of the Layer Style dialog (`layer.layerStyle.contours.*`).
    pub contours: Vec<photocraft_doc::Contour>,
    /// The curve presets the Curves dialog saved or loaded (`curves.presets.*`, #14379).
    pub curves_presets: Vec<curves::CurvePreset>,
    /// The curve preset the Curves dialog has selected; `None` is the Default curve.
    pub curves_preset: Option<String>,
}

impl Default for PresetState {
    fn default() -> Self {
        PresetState {
            gradients: gradients::builtin(),
            gradient: gradients::GradientPreset::foreground_to_background(),
            styles: styles::builtin(),
            shapes: shapes::builtin(),
            pattern_groups: patterns::builtin_groups(),
            pattern: None,
            tool_presets: tools::builtin(),
            tool_presets_sorted: false,
            tool_preset_sets: Vec::new(),
            tool_presets_folder: None,
            documents: Vec::new(),
            recent_documents: Vec::new(),
            export_presets: Vec::new(),
            clone: Default::default(),
            layer_defaults: BTreeMap::new(),
            last_satin: None,
            swatches: craft::color_ui::palette::default_swatches(),
            contours: Vec::new(),
            curves_presets: Vec::new(),
            curves_preset: None,
        }
    }
}

/// What persists (user-visible preset sets, not transient panel state).
#[derive(Serialize, Deserialize)]
struct Persisted {
    #[serde(default)]
    gradients: Option<Vec<Group<gradients::GradientPreset>>>,
    #[serde(default)]
    gradient: Option<gradients::GradientPreset>,
    #[serde(default)]
    styles: Option<Vec<Group<styles::StylePreset>>>,
    /// The format of `styles`: [`styles::SAVED_VERSION`] when saved, absent in a library saved before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    styles_version: Option<u64>,
    #[serde(default)]
    shapes: Option<Vec<Group<shapes::ShapePreset>>>,
    #[serde(default)]
    pattern_groups: Option<Vec<Group<String>>>,
    #[serde(default)]
    pattern: Option<String>,
    // Read entry by entry (`tools::load`): a bad entry must not discard the rest.
    #[serde(default)]
    tool_presets: Option<Value>,
    #[serde(default)]
    tool_presets_sorted: Option<bool>,
    #[serde(default)]
    tool_preset_sets: Option<Vec<String>>,
    // Read this set independently: a bad entry must not discard the other preset kinds.
    #[serde(default)]
    documents: Option<Value>,
    #[serde(default)]
    recent_documents: Option<Value>,
    #[serde(default)]
    export_presets: Option<Value>,
    #[serde(default)]
    custom_shapes: Option<Vec<crate::edit_menu_cmds::CustomShape>>,
    #[serde(default)]
    layer_defaults: Option<BTreeMap<String, Value>>,
    swatches: Option<Vec<swatches::SwatchGroup>>,
    // Read entry by entry: a bad contour must not discard the other presets.
    #[serde(default)]
    contours: Option<Value>,
    // Read entry by entry: a bad curve preset must not discard the other presets.
    #[serde(default)]
    curves_presets: Option<Value>,
    /// The selected preset as the file has it, kept as a value: a name selects that preset, `null`
    /// (which is what saving with none selected writes) selects the Default curve, and no key at all
    /// leaves the session's choice alone.
    #[serde(default)]
    curves_preset: Option<Value>,
}

/// The libraries a new session starts with, built once: [`PresetState::to_saved_json`] compares
/// against them.
struct BuiltinLibraries {
    gradients: Vec<Group<gradients::GradientPreset>>,
    styles: Vec<Group<styles::StylePreset>>,
    shapes: Vec<Group<shapes::ShapePreset>>,
    pattern_groups: Vec<Group<String>>,
    tool_presets: Vec<tools::ToolPreset>,
    swatches: Vec<swatches::SwatchGroup>,
}

fn builtin_libraries() -> &'static BuiltinLibraries {
    static BUILTIN: std::sync::LazyLock<BuiltinLibraries> = std::sync::LazyLock::new(|| {
        let d = PresetState::default();
        BuiltinLibraries {
            gradients: d.gradients,
            styles: d.styles,
            shapes: d.shapes,
            pattern_groups: d.pattern_groups,
            tool_presets: d.tool_presets,
            swatches: d.swatches,
        }
    });
    &BUILTIN
}

impl PresetState {
    /// JSON of every preset set (`"presets"` key of `prefs.get`; copying presets between sessions).
    pub fn to_json(&self, s: &Session) -> Value {
        self.persisted(s, false)
    }

    /// [`Self::to_json`] for the settings file: a library equal to the set a new session starts
    /// with is left out, and [`PresetsExt::load_saved_presets_json`] gives that set for it (#20819).
    /// The built-in shapes, gradients and styles alone were about 97 KB of a fresh `config.toml`,
    /// which every launch reads twice.
    pub fn to_saved_json(&self, s: &Session) -> Value {
        self.persisted(s, true)
    }

    fn persisted(&self, s: &Session, leave_out_builtin: bool) -> Value {
        let builtin = leave_out_builtin.then(builtin_libraries);
        // A library to write: always, or (for the settings file) when it isn't the built-in set.
        fn keep<T: PartialEq + Clone>(set: &T, builtin: Option<&T>) -> Option<T> {
            (builtin != Some(set)).then(|| set.clone())
        }
        let styles = keep(&self.styles, builtin.map(|b| &b.styles));
        let p = Persisted {
            gradients: keep(&self.gradients, builtin.map(|b| &b.gradients)),
            gradient: Some(self.gradient.clone()),
            styles: styles.clone(),
            styles_version: styles.is_some().then_some(u64::from(styles::SAVED_VERSION)),
            shapes: keep(&self.shapes, builtin.map(|b| &b.shapes)),
            pattern_groups: keep(&self.pattern_groups, builtin.map(|b| &b.pattern_groups)),
            pattern: self.pattern.clone(),
            tool_presets: keep(&self.tool_presets, builtin.map(|b| &b.tool_presets)).map(|t| json!(tools::to_saved(&t))),
            tool_presets_sorted: Some(self.tool_presets_sorted),
            tool_preset_sets: Some(self.tool_preset_sets.clone()),
            documents: Some(json!(self.documents)),
            recent_documents: Some(json!(self.recent_documents)),
            export_presets: Some(json!(self.export_presets)),
            custom_shapes: Some(s.edit_state.custom_shapes.clone()),
            layer_defaults: Some(self.layer_defaults.clone()),
            swatches: keep(&self.swatches, builtin.map(|b| &b.swatches)),
            contours: Some(crate::contour_lib_cmds::to_json(&self.contours)),
            curves_presets: Some(curves::to_json(&self.curves_presets)),
            curves_preset: self.curves_preset.clone().map(Value::String),
        };
        serde_json::to_value(p).unwrap_or(Value::Null)
    }
}

/// The session's presets: its [`PresetState`] (a session slot of this module) and restoring them.
pub trait PresetsExt {
    /// Window › Gradients, Patterns (groups), Styles, Shapes, Tool Presets and Clone Source, with
    /// the revision every change moves (UIs key thumbnail caches on it).
    fn presets(&self) -> &Tracked<PresetState>;
    /// The presets, to change them.
    fn presets_mut(&mut self) -> &mut Tracked<PresetState>;
    /// Restore presets saved by [`PresetState::to_json`]. Missing or malformed sets keep their
    /// defaults (presets are never worth refusing to start over). Each set loads on its own: the
    /// shell writes back only the keys that changed, so one damaged set would otherwise discard
    /// every other set, saved document presets included, at each launch (#5602).
    fn load_presets_json(&mut self, v: Value);
    /// Restore the presets of the settings file, written by [`PresetState::to_saved_json`]:
    /// [`Self::load_presets_json`], except that a library the file leaves out is the built-in set,
    /// whatever the session held (another instance reset it, say).
    fn load_saved_presets_json(&mut self, v: Value);
}

impl PresetsExt for Session {
    fn presets(&self) -> &Tracked<PresetState> {
        self.slot_or_default::<Tracked<PresetState>>()
    }
    fn presets_mut(&mut self) -> &mut Tracked<PresetState> {
        self.slot_or_default_mut::<Tracked<PresetState>>()
    }
    fn load_saved_presets_json(&mut self, v: Value) {
        let b = builtin_libraries();
        let st = &mut **self.presets_mut();
        st.gradients = b.gradients.clone();
        st.styles = b.styles.clone();
        st.shapes = b.shapes.clone();
        st.pattern_groups = b.pattern_groups.clone();
        st.tool_presets = b.tool_presets.clone();
        st.swatches = b.swatches.clone();
        // The file can't hold the null that selects the Default curve: no key selects it here.
        st.curves_preset = None;
        self.load_presets_json(v);
        // A file with no presets at all (not an object) skips the loader's own sort: the built-in
        // set comes back sorted while the session's sort is on.
        let st = &mut **self.presets_mut();
        if st.tool_presets_sorted {
            tools::sort(&mut st.tool_presets);
        }
    }
    fn load_presets_json(&mut self, v: Value) {
        let Value::Object(mut m) = v else { return };
        fn take<T: serde::de::DeserializeOwned>(m: &mut serde_json::Map<String, Value>, key: &str) -> Option<T> {
            m.remove(key).filter(|v| !v.is_null()).and_then(|v| serde_json::from_value(v).ok())
        }
        let styles_version: Option<u64> = take(&mut m, "styles_version");
        let p = Persisted {
            gradients: take(&mut m, "gradients"),
            gradient: take(&mut m, "gradient"),
            styles: take(&mut m, "styles").map(|g| styles::upgrade_saved(g, styles_version)),
            styles_version,
            shapes: take(&mut m, "shapes"),
            pattern_groups: take(&mut m, "pattern_groups"),
            pattern: take(&mut m, "pattern"),
            tool_presets: take(&mut m, "tool_presets"),
            tool_presets_sorted: take(&mut m, "tool_presets_sorted"),
            tool_preset_sets: take(&mut m, "tool_preset_sets"),
            documents: take(&mut m, "documents"),
            recent_documents: take(&mut m, "recent_documents"),
            export_presets: take(&mut m, "export_presets"),
            custom_shapes: take(&mut m, "custom_shapes"),
            layer_defaults: take(&mut m, "layer_defaults"),
            swatches: {
                if let Some(saved) = m.get_mut("swatches") {
                    swatches::upgrade_saved(saved);
                }
                take(&mut m, "swatches")
            },
            contours: take(&mut m, "contours"),
            curves_presets: take(&mut m, "curves_presets"),
            // Read as it stands, null included: the difference between a null and no key at all is
            // the difference between "no preset is selected" and "this file says nothing".
            curves_preset: m.remove("curves_preset"),
        };
        if let Some(c) = p.custom_shapes {
            self.edit_state.custom_shapes = c;
        }
        let st = &mut **self.presets_mut();
        if let Some(g) = p.gradient {
            st.gradient = g;
        }
        let saved_current = st.gradient.clone();
        if let Some(g) = p.gradients {
            st.gradients = g;
            // Older imports could contain duplicate names, which alias panel selections.
            // Reserve all original names so a duplicate cannot steal a later preset's name.
            // Lookup is case-sensitive: Foo and FOO are already independently addressable.
            let mut reserved: std::collections::HashSet<String> =
                st.gradients.iter().flat_map(|group| group.items.iter().map(|item| item.name.clone())).collect();
            let mut seen = std::collections::HashSet::new();
            let mut next = std::collections::HashMap::<String, usize>::new();
            for group in &mut st.gradients {
                for item in &mut group.items {
                    if seen.insert(item.name.clone()) {
                        continue;
                    }
                    let suffix = next.entry(item.name.clone()).or_insert(2);
                    loop {
                        let candidate = format!("{} {}", item.name, suffix);
                        *suffix = suffix.saturating_add(1);
                        if reserved.insert(candidate.clone()) {
                            if *item == saved_current {
                                st.gradient.name = candidate.clone();
                            }
                            item.name = candidate;
                            break;
                        }
                    }
                }
            }
        }
        if let Some(g) = p.styles {
            st.styles = g;
        }
        if let Some(g) = p.shapes {
            st.shapes = g;
        }
        if let Some(g) = p.pattern_groups {
            st.pattern_groups = g;
        }
        if let Some(id) = p.pattern {
            st.pattern = Some(id);
        }
        tools::restore(st, p.tool_presets, p.tool_presets_sorted, p.tool_preset_sets);
        if let Some(d) = p.documents {
            st.documents = crate::document_preset_cmds::load(d);
        }
        if let Some(r) = p.recent_documents {
            st.recent_documents = crate::document_preset_cmds::load_recent(r);
        }
        if let Some(e) = p.export_presets {
            st.export_presets = crate::export_preset_cmds::load(e);
        }
        if let Some(d) = p.layer_defaults {
            st.layer_defaults = d;
        }
        if let Some(mut g) = p.swatches {
            // A hand-edited preferences file can't make the library unbounded.
            crate::swatch_cmds::cap_library(&mut g);
            st.swatches = g;
        }
        if let Some(c) = p.contours.filter(Value::is_array) {
            st.contours = crate::contour_lib_cmds::from_json(&c);
        }
        if let Some(c) = p.curves_presets.filter(Value::is_array) {
            st.curves_presets = curves::from_json(&c);
        }
        // The selection is read three ways, because the file says three things: a name selects that
        // preset, an explicit null (what saving with the Default curve writes) clears the selection,
        // and no key at all leaves the session alone. Either way a selection only means something
        // while that preset is in the list the same file just loaded: a hand-edited file, or a list
        // read entry by entry that dropped it, must not leave Delete aimed at a preset that is gone.
        if let Some(given) = p.curves_preset {
            let listed = matches!(&given, Value::String(name) if st.curves_presets.iter().any(|preset| &preset.name == name));
            st.curves_preset = match given {
                Value::String(name) if listed => Some(name),
                _ => None,
            };
        }
        if st.curves_preset.as_ref().is_some_and(|name| !st.curves_presets.iter().any(|preset| &preset.name == name)) {
            st.curves_preset = None;
        }
    }
}

/// Record a preset change: moves the presets' revision and marks the preferences document dirty
/// so the shell persists it.
pub(crate) fn presets_changed(s: &mut Session) {
    s.presets_mut().edit(|_| ());
    s.prefs.edit(|_| ());
}

// ------------------------------------------------------------------ shared helpers

pub(crate) fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

pub(crate) fn always(_: &Session) -> std::result::Result<(), String> {
    Ok(())
}

pub(crate) fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}

pub(crate) fn has_layer(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    d.active_layer.filter(|id| d.doc.layer(*id).is_some()).map(|_| ()).ok_or_else(|| "no active layer".into())
}

pub(crate) fn str_param<'a>(p: &'a Value, k: &str) -> Option<&'a str> {
    p.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

pub(crate) fn req_str<'a>(p: &'a Value, k: &str, cmd: &str) -> Result<&'a str> {
    str_param(p, k).ok_or_else(|| bad(cmd, format!("missing `{k}`")))
}

/// Locate a preset by name (optionally within `group`): (group index, item index).
pub(crate) fn find<T: Named>(groups: &[Group<T>], name: &str, group: Option<&str>) -> Option<(usize, usize)> {
    find_in(groups.iter().map(|g| (g.name.as_str(), g.items.iter().map(|i| i.name()))), name, group)
}

/// Where a preset lives: a group's own items, or one of its subgroups' items (group, subgroup, item).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Loc {
    Top(usize, usize),
    Sub(usize, usize, usize),
}

impl Loc {
    /// The item at this location.
    pub(crate) fn item<T: Named>(self, groups: &[Group<T>]) -> &T {
        match self {
            Loc::Top(gi, ii) => &groups[gi].items[ii],
            Loc::Sub(gi, si, ii) => &groups[gi].subgroups[si].items[ii],
        }
    }

    /// The item at this location, mutably (the indices are `find_loc`'s, so they are in range).
    pub(crate) fn item_mut<T: Named>(self, groups: &mut [Group<T>]) -> &mut T {
        match self {
            Loc::Top(gi, ii) => &mut groups[gi].items[ii],
            Loc::Sub(gi, si, ii) => &mut groups[gi].subgroups[si].items[ii],
        }
    }

    /// Remove the item at this location.
    pub(crate) fn take<T: Named>(self, groups: &mut [Group<T>]) -> T {
        match self {
            Loc::Top(gi, ii) => groups[gi].items.remove(ii),
            Loc::Sub(gi, si, ii) => groups[gi].subgroups[si].items.remove(ii),
        }
    }
}

/// Locate a preset by name in `groups` or their subgroups (in drawing order: a group's subgroups before its own
/// items), optionally within `group` (a top group or subgroup name). The deep counterpart of [`find`], for the
/// kinds that nest (#17550).
pub(crate) fn find_loc<T: Named>(groups: &[Group<T>], name: &str, group: Option<&str>) -> Option<Loc> {
    for (gi, g) in groups.iter().enumerate() {
        for (si, sg) in g.subgroups.iter().enumerate() {
            if group.is_none_or(|n| n == g.name || n == sg.name)
                && let Some(ii) = sg.items.iter().position(|i| i.name() == name)
            {
                return Some(Loc::Sub(gi, si, ii));
            }
        }
        if group.is_none_or(|n| n == g.name)
            && let Some(ii) = g.items.iter().position(|i| i.name() == name)
        {
            return Some(Loc::Top(gi, ii));
        }
    }
    None
}

/// The `group` param as given when a group or subgroup of `groups` has exactly that name (a saved or migrated library
/// can have both `Set` and ` Set `), else trimmed. `None` when it is missing or blank.
fn group_param<'a, T>(groups: &[Group<T>], p: &'a Value) -> Option<&'a str> {
    let mut names = groups.iter().flat_map(|g| std::iter::once(&g.name).chain(g.subgroups.iter().map(|sub| &sub.name)));
    let given = p.get("group").and_then(Value::as_str).filter(|name| !name.trim().is_empty());
    given.filter(|name| names.any(|n| n == name)).or_else(|| str_param(p, "group"))
}

/// Resolve an exact row path, retaining the legacy name/group lookup when absent. A path is `[name]` (the first
/// top-level preset of that name), `[group, name]` (a top-level preset of that group: the row of a library that holds
/// the same names in several groups) or `[group, subgroup, name]`.
pub(crate) fn find_param_loc<T: Named>(groups: &[Group<T>], name: &str, p: &Value) -> Option<Loc> {
    let Some(path) = p.get("presetPath") else {
        return find_loc(groups, name, group_param(groups, p));
    };
    let parts: Vec<&str> = path.as_array()?.iter().map(Value::as_str).collect::<Option<_>>()?;
    match parts.as_slice() {
        [item] if *item == name => groups.iter().enumerate().find_map(|(gi, g)| g.items.iter().position(|i| i.name() == name).map(|ii| Loc::Top(gi, ii))),
        [group, item] if *item == name => groups
            .iter()
            .enumerate()
            .filter(|(_, g)| g.name == *group)
            .find_map(|(gi, g)| g.items.iter().position(|i| i.name() == name).map(|ii| Loc::Top(gi, ii))),
        [parent, subgroup, item] if *item == name => groups.iter().enumerate().filter(|(_, g)| g.name == *parent).find_map(|(gi, g)| {
            g.subgroups
                .iter()
                .enumerate()
                .filter(|(_, sub)| sub.name == *subgroup)
                .find_map(|(si, sub)| sub.items.iter().position(|i| i.name() == name).map(|ii| Loc::Sub(gi, si, ii)))
        }),
        _ => None,
    }
}

/// The preset a `position` names exactly: the one at that index of the top group `group` (counted on through every top
/// group of that name), which must be `name` when that is given. A name alone can reach a subgroup's preset, or an earlier one of the same name.
fn find_position<T: Named>(groups: &[Group<T>], name: Option<&str>, position: &Value, p: &Value, cmd: &str) -> Result<Loc> {
    let group = group_param(groups, p).ok_or_else(|| bad(cmd, "missing `group`"))?;
    if !groups.iter().any(|g| g.name == group) {
        return Err(bad(cmd, format!("no group \"{group}\"")));
    }
    let position = position.as_u64().and_then(|i| usize::try_from(i).ok()).ok_or_else(|| bad(cmd, "position must be a nonnegative integer"))?;
    // Positions count on through a second group of the same name.
    let mut rows =
        groups.iter().enumerate().filter(|(_, g)| g.name == group).flat_map(|(gi, g)| g.items.iter().enumerate().map(move |(ii, item)| (gi, ii, item)));
    match rows.nth(position) {
        Some((gi, ii, item)) if name.is_none_or(|name| item.name() == name) => Ok(Loc::Top(gi, ii)),
        _ => {
            let wanted = name.map(|name| format!(" \"{name}\"")).unwrap_or_default();
            Err(bad(cmd, format!("no preset{wanted} at position {position} in group \"{group}\"")))
        }
    }
}

/// The preset named `name` in `groups` or their subgroups, optionally within `group`.
pub(crate) fn find_item<'a, T: Named>(groups: &'a [Group<T>], name: &str, group: Option<&str>) -> Option<&'a T> {
    find_loc(groups, name, group).map(|loc| loc.item(groups))
}

/// [`find`] over any list of `(group name, item names)`: the one lookup rule, for libraries whose
/// groups are not a [`Group`].
pub(crate) fn find_in<'a, I: IntoIterator<Item = &'a str>>(
    groups: impl IntoIterator<Item = (&'a str, I)>,
    name: &str,
    group: Option<&str>,
) -> Option<(usize, usize)> {
    groups
        .into_iter()
        .enumerate()
        .filter(|(_, (g, _))| group.is_none_or(|n| *g == n))
        .find_map(|(gi, (_, items))| items.into_iter().position(|i| i == name).map(|ii| (gi, ii)))
}

/// `base`, or `base {first}`, `base {first + 1}`… the first of them `taken` does not claim.
fn numbered_name(base: &str, first: usize, taken: impl Fn(&str) -> bool) -> String {
    if !taken(base) {
        return base.to_string();
    }
    (first..).map(|i| format!("{base} {i}")).find(|n| !taken(n)).unwrap_or_else(|| base.to_string())
}

/// A preset name unique under `taken`: `base`, `base 2`, `base 3`…
pub(crate) fn unique_name_by(base: &str, taken: impl Fn(&str) -> bool) -> String {
    numbered_name(base, 2, taken)
}

/// A group name unique under `taken`: `base`, `base 1`, `base 2`…
pub(crate) fn unique_group(base: &str, taken: impl Fn(&str) -> bool) -> String {
    numbered_name(base, 1, taken)
}

/// `base`, or `base 2`, `base 3`… so names stay unique across all groups (Photoshop allows
/// duplicates, but agents address presets by name).
pub(crate) fn unique_name<T: Named>(groups: &[Group<T>], base: &str) -> String {
    unique_name_by(base, |n| find_loc(groups, n, None).is_some())
}

/// The name of the [`Group`] that holds a library's presets outside the groups (#32118). No command can name a group so:
/// [`str_param`] takes an empty name for none.
pub(crate) const OUTSIDE_GROUPS: &str = "";

/// The groups of a library, and its presets outside them, which stand after the last group wherever they are stored.
pub fn split_outside<T>(groups: &[Group<T>]) -> (Vec<&Group<T>>, Vec<&T>) {
    let (outside, named): (Vec<_>, Vec<_>) = groups.iter().partition(|g| g.name == OUTSIDE_GROUPS);
    (named, outside.into_iter().flat_map(|g| &g.items).collect())
}

/// Index of `group` (created at the end when missing), or the first group (created as
/// "Presets" when there is none).
pub(crate) fn group_index<T>(groups: &mut Vec<Group<T>>, group: Option<&str>) -> usize {
    match group {
        Some(n) => groups.iter().position(|g| g.name == n).unwrap_or_else(|| {
            groups.push(Group::new(n, Vec::new()));
            groups.len() - 1
        }),
        None => {
            if groups.is_empty() {
                groups.push(Group::new("Presets", Vec::new()));
            }
            0
        }
    }
}

/// The `preset` param as given when a preset has exactly that name where `p` looks for it (Define Custom Shape keeps the
/// spaces around one), else trimmed.
fn preset_param<'a, T: Named>(groups: &[Group<T>], p: &'a Value, cmd: &str) -> Result<&'a str> {
    let exact = p.get("preset").and_then(Value::as_str).filter(|name| !name.trim().is_empty() && find_param_loc(groups, name, p).is_some());
    exact.map_or_else(|| req_str(p, "preset", cmd), Ok)
}

/// Generic group/item edits shared by every preset kind: `rename`, `delete`, `move`,
/// `newGroup`, `renameGroup`, `deleteGroup`.
pub(crate) fn edit_groups<T: Named>(groups: &mut Vec<Group<T>>, action: &str, p: &Value, cmd: &str) -> Result<Value> {
    match action {
        "rename" => {
            let name = preset_param(groups, p, cmd)?;
            let to = req_str(p, "name", cmd)?.to_string();
            let loc = find_param_loc(groups, name, p).ok_or_else(|| bad(cmd, format!("no preset \"{name}\"")))?;
            if name != to && find_loc(groups, &to, None).is_some() {
                return Err(bad(cmd, format!("a preset named \"{to}\" already exists")));
            }
            loc.item_mut(groups).set_name(to.clone());
            Ok(json!({"name": to}))
        }
        "delete" => {
            // A `position` names one row exactly, as it does for a move.
            if let Some(position) = p.get("position").filter(|value| !value.is_null()) {
                find_position(groups, Some(preset_param(groups, p, cmd)?), position, p, cmd)?.take(groups);
                return Ok(json!({"deleted": 1}));
            }
            let names: Vec<String> = match p.get("preset") {
                Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
                _ => vec![preset_param(groups, p, cmd)?.to_string()],
            };
            // All or nothing: a missing name deletes none of the others.
            if let Some(name) = names.iter().find(|n| find_param_loc(groups, n, p).is_none()) {
                return Err(bad(cmd, format!("no preset \"{name}\"")));
            }
            let mut names = names;
            names.sort();
            names.dedup();
            for name in &names {
                if let Some(loc) = find_param_loc(groups, name, p) {
                    loc.take(groups);
                }
            }
            Ok(json!({"deleted": names.len()}))
        }
        "move" => {
            let to = req_str(p, "to", cmd)?;
            let parent = str_param(p, "parent");
            // A `position` names the source exactly: the preset at that index of the top group `group`.
            let source_position = p.get("position").filter(|value| !value.is_null());
            let loc = if let Some(position) = source_position {
                let named = p.get("preset").is_some_and(|value| !value.is_null());
                let name = if named { Some(preset_param(groups, p, cmd)?) } else { None };
                find_position(groups, name, position, p, cmd)?
            } else {
                let name = preset_param(groups, p, cmd)?;
                find_param_loc(groups, name, p).ok_or_else(|| bad(cmd, format!("no preset \"{name}\"")))?
            };
            // The destination is a top group, a subgroup (named by `to` alone when no top group bears the name,
            // or by `parent` + `to`), or a new top group the missing-group fallback creates. Resolve it before
            // taking the preset out, so a missing subgroup destination errors without removing anything.
            enum Dest {
                Subgroup(usize, usize),
                Top(usize),
                NewTop,
            }
            let dest = if let Some(parent_name) = parent {
                let (gi, si) = groups
                    .iter()
                    .enumerate()
                    .find_map(|(gi, g)| if g.name == parent_name { g.subgroups.iter().position(|sg| sg.name == to).map(|si| (gi, si)) } else { None })
                    .ok_or_else(|| bad(cmd, format!("no subgroup \"{to}\" in \"{parent_name}\"")))?;
                Dest::Subgroup(gi, si)
            } else if let Some(ti) = groups.iter().position(|g| g.name == to) {
                Dest::Top(ti)
            } else if let Some((gi, si)) = groups.iter().enumerate().find_map(|(gi, g)| g.subgroups.iter().position(|sg| sg.name == to).map(|si| (gi, si))) {
                Dest::Subgroup(gi, si)
            } else {
                Dest::NewTop
            };
            if cmd == "gradient.presets.edit" && matches!(loc, Loc::Sub(..)) && matches!(dest, Dest::Top(_) | Dest::NewTop) {
                let name = loc.item(groups).name();
                let collision = groups.iter().any(|group| group.items.iter().any(|item| item.name() == name));
                if collision {
                    return Err(bad(cmd, format!("a top-level gradient named \"{name}\" already exists")));
                }
            }
            let item = loc.take(groups);
            let at = p.get("index").and_then(Value::as_u64).map(|i| i as usize);
            let items = match dest {
                Dest::Subgroup(gi, si) => &mut groups[gi].subgroups[si].items,
                Dest::Top(ti) => &mut groups[ti].items,
                Dest::NewTop => {
                    let ti = group_index(groups, Some(to));
                    &mut groups[ti].items
                }
            };
            let at = at.map_or(items.len(), |i| i.min(items.len()));
            items.insert(at, item);
            if source_position.is_some() { Ok(json!({"group": to, "position": at})) } else { Ok(json!({"group": to})) }
        }
        "newGroup" => {
            let base = str_param(p, "name").unwrap_or("Group");
            let taken = |n: &str| groups.iter().any(|g| g.name == n);
            let name = if taken(base) { (1..).map(|i| format!("{base} {i}")).find(|n| !taken(n)).unwrap_or_default() } else { base.to_string() };
            groups.push(Group::new(&name, Vec::new()));
            Ok(json!({"group": name}))
        }
        "renameGroup" => {
            let g = req_str(p, "group", cmd)?;
            let to = req_str(p, "name", cmd)?.to_string();
            // With `"parent"`, the group is a subgroup of that top group (#17550 review).
            if let Some(parent_name) = str_param(p, "parent") {
                let gi = groups.iter().position(|x| x.name == parent_name).ok_or_else(|| bad(cmd, format!("no group \"{parent_name}\"")))?;
                let si = groups[gi].subgroups.iter().position(|x| x.name == g).ok_or_else(|| bad(cmd, format!("no subgroup \"{g}\" in \"{parent_name}\"")))?;
                if g != to && groups[gi].subgroups.iter().any(|x| x.name == to) {
                    return Err(bad(cmd, format!("a subgroup named \"{to}\" already exists in \"{parent_name}\"")));
                }
                groups[gi].subgroups[si].name = to.clone();
                return Ok(json!({"group": to}));
            }
            let i = groups.iter().position(|x| x.name == g).ok_or_else(|| bad(cmd, format!("no group \"{g}\"")))?;
            if g != to && groups.iter().any(|x| x.name == to) {
                return Err(bad(cmd, format!("a group named \"{to}\" already exists")));
            }
            groups[i].name = to.clone();
            Ok(json!({"group": to}))
        }
        "deleteGroup" => {
            let g = req_str(p, "group", cmd)?;
            if let Some(parent_name) = str_param(p, "parent") {
                let gi = groups.iter().position(|x| x.name == parent_name).ok_or_else(|| bad(cmd, format!("no group \"{parent_name}\"")))?;
                let si = groups[gi].subgroups.iter().position(|x| x.name == g).ok_or_else(|| bad(cmd, format!("no subgroup \"{g}\" in \"{parent_name}\"")))?;
                let removed = groups[gi].subgroups.remove(si);
                return Ok(json!({"group": g, "deleted": removed.item_count()}));
            }
            let i = groups.iter().position(|x| x.name == g).ok_or_else(|| bad(cmd, format!("no group \"{g}\"")))?;
            let removed = groups.remove(i);
            Ok(json!({"group": g, "deleted": removed.item_count()}))
        }
        _ => Err(bad(cmd, format!("unknown action {action}"))),
    }
}

/// Params doc for the generic group commands.
pub(crate) const GROUP_EDIT_PARAMS: &str = r##"{"action":"rename|delete|move|newGroup|renameGroup|deleteGroup","preset":name|[names] (rename/delete/move),"presetPath":[names]? (exact row path),"group":name? (narrows the lookup; the group for renameGroup/deleteGroup),"parent":name? (the top group holding a subgroup destination/target: move/renameGroup/deleteGroup),"name":str (rename: new name; newGroup/renameGroup: group name),"to":group (move),"position":n? (move source, or the one gradient or style preset to delete, zero-based, requires group and matching preset),"index":n? (move destination, zero-based after removing the source)}"##;

/// Every preset-panel command.
pub fn specs() -> Vec<CommandSpec> {
    let mut v = gradients::specs();
    v.extend(patterns::specs());
    v.extend(styles::specs());
    v.extend(shapes::specs());
    v.extend(tools::specs());
    v.extend(clone_source::specs());
    v.extend(curves::specs());
    v.extend(levels::specs());
    v
}

/// Run another command's implementation from inside a preset command (checks `enabled`, but
/// doesn't journal it: the outer command is what an action replays).
pub(crate) fn call(s: &mut Session, id: &str, p: Value) -> Result<Value> {
    let spec = crate::registry::spec(id)?;
    (spec.enabled)(s).map_err(|why| EngineError::Disabled(id.to_string(), why))?;
    // A nested command answers to the session's authorization hook like a direct call.
    if let Some(gate) = s.authorize {
        gate(id, &p)?;
    }
    (spec.run)(s, &p)
}
