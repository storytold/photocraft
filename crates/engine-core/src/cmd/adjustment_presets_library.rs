//! The Adjustments panel's own presets and preset groups (#27438): `adjustment.presets.save` keeps the selected
//! adjustment layers as a preset, `adjustment.presets.newGroup` adds a group (in a group, too), and
//! `adjustment.presets.rename` and `adjustment.presets.delete` change presets and groups, the built-in ones included.
//!
//! The library is the built-in presets ([`PRESETS`], the seed) with the user's changes on top. It lives in a session
//! slot; with a preset store attached it persists in `adjustment-presets.json` (`preset_store`). None of these
//! commands is a document step: no History state, and the document stays as saved.
//!
//! A preset keeps its adjustment layers' kinds, settings, order and blend modes. Masks, opacity and clipping are not
//! kept: Apply makes every layer under a white mask at 100 %, as the built-in presets do.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use base64::Engine as _;
use photocraft_color::{BlendMode, ColorMode};
use photocraft_doc::{Adjustment, Document, Layer, LayerContent, LayerId};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{GROUPS, Preset};
use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

/// Saves the selected adjustment layers as a preset.
pub const SAVE: &str = "adjustment.presets.save";
/// Adds a preset group.
pub const NEW_GROUP: &str = "adjustment.presets.newGroup";
/// Renames a preset or a group.
pub const RENAME: &str = "adjustment.presets.rename";
/// Deletes a preset, or a group with everything in it.
pub const DELETE: &str = "adjustment.presets.delete";

/// The longest name, in characters.
pub const MAX_NAME_CHARS: usize = 255;
/// How deep groups nest: a top-level group is at depth 1.
pub const MAX_GROUP_DEPTH: usize = 8;
/// The most presets and groups together.
pub const MAX_ENTRIES: usize = 10_000;
/// The most adjustment layers in one preset.
pub const MAX_STEPS: usize = 64;
/// The longest side of an own preset's picture, in pixels (the panel's tiles show 120 px pictures).
pub const PICTURE_SIDE: u32 = 120;
/// The largest picture kept with a preset, in bytes of PNG.
const MAX_PICTURE_BYTES: usize = 1 << 20;
/// The most changes kept while no preset store is attached, to merge into the stored library when it is.
pub(crate) const MAX_PENDING: usize = 1_000;
/// How deep a selected group's layers are read for adjustment layers.
const MAX_LAYER_DEPTH: usize = 64;

/// The stored library's `format`.
pub const FORMAT: &str = "photocraft-adjustment-presets";

/// One adjustment layer of an own preset.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnStep {
    /// The kind, as in `layer.newAdjustmentLayer.<kind>`.
    pub kind: String,
    /// Its complete settings, as `adjust_params::to_params` writes them.
    pub params: Value,
    /// The layer's blend mode.
    pub blend: BlendMode,
}

/// What a preset adds.
#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    /// A built-in preset.
    Builtin(&'static Preset),
    /// One the user saved.
    Own {
        /// Its layers, bottom first.
        steps: Vec<OwnStep>,
        /// The colour mode of the document it was saved from: per-channel settings are written for it.
        mode: ColorMode,
        /// The picture of that document as it was saved, a PNG.
        picture: Option<Arc<Vec<u8>>>,
    },
}

/// A preset in the library.
#[derive(Clone, Debug, PartialEq)]
pub struct LibPreset {
    /// The id the commands take: a built-in's own id, `own.<n>` for one the user saved.
    pub id: String,
    /// Its name as shown.
    pub name: String,
    /// What it adds.
    pub body: Body,
}

impl LibPreset {
    /// The built-in preset this is, if it is one.
    pub fn builtin(&self) -> Option<&'static Preset> {
        match self.body {
            Body::Builtin(preset) => Some(preset),
            Body::Own { .. } => None,
        }
    }

    /// Whether the name is the built-in's own (so the panel shows it translated).
    pub fn builtin_name(&self) -> bool {
        self.builtin().is_some_and(|preset| preset.name == self.name)
    }

    /// The picture kept with an own preset, a PNG.
    pub fn picture(&self) -> Option<&Arc<Vec<u8>>> {
        match &self.body {
            Body::Own { picture, .. } => picture.as_ref(),
            Body::Builtin(_) => None,
        }
    }
}

/// A group of presets, with groups in it after its presets.
#[derive(Clone, Debug, PartialEq)]
pub struct LibGroup {
    /// The id the commands take: a built-in group's is its name in lower case, `group.<n>` for one the user made.
    pub id: String,
    /// Its name as shown.
    pub name: String,
    /// The built-in group's name, for one of [`GROUPS`].
    pub builtin: Option<&'static str>,
    /// Its presets, in order.
    pub presets: Vec<LibPreset>,
    /// The groups in it, in order.
    pub groups: Vec<LibGroup>,
}

impl LibGroup {
    /// Whether the name is the built-in group's own (so the panel shows it translated).
    pub fn builtin_name(&self) -> bool {
        self.builtin.is_some_and(|name| name == self.name)
    }
}

/// A change made while no preset store was attached: attaching makes it again on the stored library.
#[derive(Clone, Debug)]
enum Op {
    Save { group: Option<String>, preset: LibPreset },
    NewGroup { parent: Option<String>, name: String },
    Rename { id: String, name: String },
    Delete { id: String },
}

/// The Adjustments panel's preset library (a session slot).
#[derive(Clone, Debug)]
pub struct AdjustmentLibrary {
    /// The top-level groups, in order.
    pub groups: Vec<LibGroup>,
    /// The number the next own preset's or group's id takes; ids are never reused.
    next_id: u64,
    /// Counts the changes, for the store's sync and the panel's pictures.
    rev: u64,
    /// Built-in presets and groups the user deleted.
    deleted_builtins: BTreeSet<String>,
    /// A preset store was attached: its library is the one shown.
    attached: bool,
    /// The changes made before that, with the ids they made.
    pending: Vec<(Op, Vec<String>)>,
    /// How many stores were attached: a store's load makes the ids made before it anew ([`Self::remapped`]).
    generation: u32,
    /// The ids made before the last attach, with the ids they have now.
    remap: HashMap<String, String>,
}

impl Default for AdjustmentLibrary {
    fn default() -> Self {
        AdjustmentLibrary {
            groups: seed_groups(&BTreeSet::new()),
            next_id: 1,
            rev: 0,
            deleted_builtins: BTreeSet::new(),
            attached: false,
            pending: Vec::new(),
            generation: 0,
            remap: HashMap::new(),
        }
    }
}

/// A built-in group's id.
fn builtin_group_id(name: &str) -> String {
    name.to_ascii_lowercase()
}

fn builtin_preset(preset: &'static Preset) -> LibPreset {
    LibPreset { id: preset.id.into(), name: preset.name.into(), body: Body::Builtin(preset) }
}

/// The built-in groups with their presets, less the ones in `deleted`.
fn seed_groups(deleted: &BTreeSet<String>) -> Vec<LibGroup> {
    GROUPS
        .iter()
        .filter(|name| !deleted.contains(&builtin_group_id(name)))
        .map(|name| LibGroup {
            id: builtin_group_id(name),
            name: (*name).into(),
            builtin: Some(name),
            presets: super::in_group(name).filter(|preset| !deleted.contains(preset.id)).map(builtin_preset).collect(),
            groups: Vec::new(),
        })
        .collect()
}

/// Where an id is: the path of indices to its group, and the preset's index in it (`None`: the id is the group's).
type Place = (Vec<usize>, Option<usize>);

fn locate(groups: &[LibGroup], id: &str) -> Option<Place> {
    fn walk(groups: &[LibGroup], id: &str, path: &mut Vec<usize>) -> Option<Option<usize>> {
        for (at, group) in groups.iter().enumerate() {
            path.push(at);
            if group.id == id {
                return Some(None);
            }
            if let Some(preset) = group.presets.iter().position(|preset| preset.id == id) {
                return Some(Some(preset));
            }
            // The depth is capped where groups are made and loaded.
            if let Some(found) = walk(&group.groups, id, path) {
                return Some(found);
            }
            path.pop();
        }
        None
    }
    let mut path = Vec::new();
    walk(groups, id, &mut path).map(|preset| (path, preset))
}

fn group_at<'a>(groups: &'a [LibGroup], path: &[usize]) -> Option<&'a LibGroup> {
    let (first, rest) = path.split_first()?;
    let group = groups.get(*first)?;
    if rest.is_empty() { Some(group) } else { group_at(&group.groups, rest) }
}

fn group_at_mut<'a>(groups: &'a mut [LibGroup], path: &[usize]) -> Option<&'a mut LibGroup> {
    let (first, rest) = path.split_first()?;
    let group = groups.get_mut(*first)?;
    if rest.is_empty() { Some(group) } else { group_at_mut(&mut group.groups, rest) }
}

/// Every preset and group, counted.
fn entries(groups: &[LibGroup]) -> usize {
    groups.iter().map(|group| 1 + group.presets.len() + entries(&group.groups)).sum()
}

/// Built-in ids in `group`: its own, if built in, and its built-in presets', at every depth.
fn builtin_ids(group: &LibGroup, out: &mut Vec<String>) {
    if group.builtin.is_some() {
        out.push(group.id.clone());
    }
    out.extend(group.presets.iter().filter(|preset| preset.builtin().is_some()).map(|preset| preset.id.clone()));
    for inner in &group.groups {
        builtin_ids(inner, out);
    }
}

impl Op {
    fn command(&self) -> &'static str {
        match self {
            Op::Save { .. } => SAVE,
            Op::NewGroup { .. } => NEW_GROUP,
            Op::Rename { .. } => RENAME,
            Op::Delete { .. } => DELETE,
        }
    }
}

impl AdjustmentLibrary {
    /// Counts the library's changes.
    pub fn revision(&self) -> u64 {
        self.rev
    }

    /// The preset with `id` and the group it is in.
    pub fn preset(&self, id: &str) -> Option<(&LibGroup, &LibPreset)> {
        let (path, Some(at)) = locate(&self.groups, id)? else { return None };
        let group = group_at(&self.groups, &path)?;
        Some((group, group.presets.get(at)?))
    }

    /// The group with `id`.
    pub fn group(&self, id: &str) -> Option<&LibGroup> {
        let (path, None) = locate(&self.groups, id)? else { return None };
        group_at(&self.groups, &path)
    }

    fn fresh_id(&mut self, prefix: &str, cmd: &str) -> Result<String> {
        let next = self.next_id.checked_add(1).ok_or_else(|| bad(cmd, "no ids are left for new presets and groups"))?;
        let id = format!("{prefix}.{}", self.next_id);
        self.next_id = next;
        Ok(id)
    }

    /// The path of the group `id` names; a preset's id or an unknown one is refused.
    fn group_path(&self, id: &str, cmd: &str, key: &str) -> Result<Vec<usize>> {
        match locate(&self.groups, id) {
            Some((path, None)) => Ok(path),
            Some((_, Some(_))) => Err(bad(cmd, format!("\"{key}\": `{id}` is a preset, not a group"))),
            None => Err(bad(cmd, format!("\"{key}\": no group `{id}` (see adjustment.presets.list)"))),
        }
    }

    /// Makes `op`: what it answers and the ids it made (a Save: its preset's, then the group's when it made one).
    fn make(&mut self, op: &Op) -> Result<(Value, Vec<String>)> {
        let cmd = op.command();
        if matches!(op, Op::Save { .. } | Op::NewGroup { .. }) && entries(&self.groups) >= MAX_ENTRIES {
            return Err(bad(cmd, full_message_text()));
        }
        let made = match op {
            Op::Save { group, preset } => {
                let mut made_group = None;
                let path = match group {
                    Some(id) => self.group_path(id, SAVE, "group")?,
                    None => {
                        // No group named: the first one, which is in view at the top of the panel.
                        if self.groups.is_empty() {
                            let id = self.fresh_id("group", SAVE)?;
                            made_group = Some(id.clone());
                            self.groups.push(LibGroup { id, name: "Presets".into(), builtin: None, presets: Vec::new(), groups: Vec::new() });
                        }
                        vec![0]
                    }
                };
                let id = self.fresh_id("own", SAVE)?;
                let group = group_at_mut(&mut self.groups, &path).ok_or_else(|| bad(SAVE, "the group is gone"))?;
                group.presets.insert(0, LibPreset { id: id.clone(), ..preset.clone() });
                let group = group.id.clone();
                (json!({"id": id, "group": group}), std::iter::once(id).chain(made_group).collect())
            }
            Op::NewGroup { parent, name } => {
                let path = match parent {
                    Some(id) => Some(self.group_path(id, NEW_GROUP, "parent")?),
                    None => None,
                };
                if path.as_ref().map_or(0, Vec::len) + 1 > MAX_GROUP_DEPTH {
                    return Err(bad(NEW_GROUP, format!("groups nest at most {MAX_GROUP_DEPTH} deep")));
                }
                let id = self.fresh_id("group", NEW_GROUP)?;
                let group = LibGroup { id: id.clone(), name: name.clone(), builtin: None, presets: Vec::new(), groups: Vec::new() };
                match path {
                    // After the parent's presets and its other groups.
                    Some(path) => group_at_mut(&mut self.groups, &path).ok_or_else(|| bad(NEW_GROUP, "the group is gone"))?.groups.push(group),
                    None => self.groups.push(group),
                }
                (json!({"id": id, "group": parent}), vec![id])
            }
            Op::Rename { id, name } => {
                let (path, preset) = locate(&self.groups, id).ok_or_else(|| unknown(RENAME, id))?;
                let group = group_at_mut(&mut self.groups, &path).ok_or_else(|| unknown(RENAME, id))?;
                match preset {
                    Some(at) => group.presets.get_mut(at).ok_or_else(|| unknown(RENAME, id))?.name.clone_from(name),
                    None => group.name.clone_from(name),
                }
                (json!({"id": id, "name": name}), Vec::new())
            }
            Op::Delete { id } => {
                let (path, preset) = locate(&self.groups, id).ok_or_else(|| unknown(DELETE, id))?;
                let mut gone = Vec::new();
                match preset {
                    Some(at) => {
                        let group = group_at_mut(&mut self.groups, &path).ok_or_else(|| unknown(DELETE, id))?;
                        if at < group.presets.len() {
                            let preset = group.presets.remove(at);
                            if preset.builtin().is_some() {
                                gone.push(preset.id);
                            }
                        }
                    }
                    None => {
                        let (last, parent) = path.split_last().ok_or_else(|| unknown(DELETE, id))?;
                        let siblings = if parent.is_empty() {
                            &mut self.groups
                        } else {
                            &mut group_at_mut(&mut self.groups, parent).ok_or_else(|| unknown(DELETE, id))?.groups
                        };
                        if *last < siblings.len() {
                            builtin_ids(&siblings.remove(*last), &mut gone);
                        }
                    }
                }
                self.deleted_builtins.extend(gone);
                (json!({ "deleted": id }), Vec::new())
            }
        };
        self.rev = self.rev.wrapping_add(1);
        Ok(made)
    }

    /// Why a Save or New Group would be refused whatever it names: the library is full, or the store is still loading
    /// and the changes that wait for it are as many as it keeps.
    pub fn refusal(&self, cmd: &str) -> Option<String> {
        if entries(&self.groups) >= MAX_ENTRIES {
            return Some(full_message(cmd));
        }
        (!self.attached && self.pending.len() >= MAX_PENDING).then(|| loading_message(cmd))
    }

    /// Makes `op` and, until a store is attached, keeps it to make again on the stored library.
    fn run(&mut self, op: Op) -> Result<Value> {
        // A change that could not be made again once the store is attached is refused, not lost then.
        if !self.attached && self.pending.len() >= MAX_PENDING {
            return Err(bad(op.command(), loading_message_text()));
        }
        let (answer, made) = self.make(&op)?;
        if !self.attached {
            self.pending.push((op, made));
        }
        Ok(answer)
    }

    /// The library a preset store holds (`None`: none stored, or the file could not be read) with the changes made
    /// before it was attached made again on it. Returns whether any were, and how many could not be made again.
    pub(crate) fn attach(&mut self, stored: Option<AdjustmentLibrary>) -> (bool, usize) {
        let pending = std::mem::take(&mut self.pending);
        let mut library = stored.unwrap_or_default();
        library.attached = true;
        library.rev = self.rev.wrapping_add(1);
        let base = library.rev;
        // Ids made before the store was attached are made anew on the stored library. One whose change could not be
        // made again maps to nothing, and the changes to it are dropped rather than made to a stored entry that
        // happens to have the same id.
        let mut ids: HashMap<String, Option<String>> = HashMap::new();
        let mut lost = 0;
        for (mut op, made) in pending {
            let is_group = |id: &String| matches!(locate(&library.groups, id), Some((_, None)));
            let kept = match &mut op {
                // A parent that is gone, or that could not be made again, leaves the new entry where one with no
                // parent goes.
                Op::Save { group, .. } | Op::NewGroup { parent: group, .. } => {
                    *group = group.take().and_then(|id| ids.get(&id).cloned().unwrap_or(Some(id))).filter(is_group);
                    true
                }
                Op::Rename { id, .. } | Op::Delete { id } => match ids.get(id) {
                    Some(Some(new)) => {
                        *id = new.clone();
                        true
                    }
                    Some(None) => false,
                    None => true,
                },
            };
            let answer = if kept { library.make(&op).ok() } else { None };
            lost += usize::from(answer.is_none());
            let remade = answer.as_ref().map(|(value, new)| match &op {
                // A group a Save made is the group the preset went into now.
                Op::Save { .. } => new.first().cloned().into_iter().chain(value.get("group").and_then(Value::as_str).map(str::to_string)).collect(),
                _ => new.clone(),
            });
            for (at, old) in made.into_iter().enumerate() {
                ids.insert(old, remade.as_ref().and_then(|new: &Vec<String>| new.get(at).cloned()));
            }
        }
        let changed = library.rev != base;
        library.generation = self.generation.wrapping_add(1);
        library.remap = ids.into_iter().filter_map(|(old, new)| Some((old, new?))).collect();
        *self = library;
        (changed, lost)
    }

    /// How many stores were attached: what the panel and its dialogs hold by id from before the last one may name other
    /// entries now, unless [`Self::remapped`] says where it went. A session with no store never changes it.
    pub fn generation(&self) -> u32 {
        self.generation
    }

    /// Where an id made before the last attach went: the same id for a built-in's and one the store did not take
    /// (`None` for an entry that could not be made again).
    pub fn remapped(&self, id: &str) -> Option<String> {
        let made = id.starts_with("own.") || id.starts_with("group.");
        if !made {
            return Some(id.to_string());
        }
        self.remap.get(id).cloned()
    }

    /// Whether a preset store was attached. Ids made before it may name other entries once it is ([`Self::attach`]).
    pub fn is_attached(&self) -> bool {
        self.attached
    }
}

/// Why a library with [`MAX_ENTRIES`] entries takes no more.
fn full_message_text() -> String {
    format!("the library holds {MAX_ENTRIES} presets and groups, the most it takes")
}

fn loading_message_text() -> String {
    format!("the presets are still loading and {MAX_PENDING} changes wait for them; try again")
}

fn loading_message(cmd: &str) -> String {
    bad(cmd, loading_message_text()).to_string()
}

fn full_message(cmd: &str) -> String {
    bad(cmd, full_message_text()).to_string()
}

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

fn unknown(cmd: &str, id: &str) -> EngineError {
    bad(cmd, format!("no preset or group `{id}` (see adjustment.presets.list)"))
}

/// The session's preset library.
pub fn library(s: &Session) -> &AdjustmentLibrary {
    s.slot_or_default::<AdjustmentLibrary>()
}

/// For a session that never attaches a preset store (the headless automation session): the library shown is the one
/// kept, so changes wait for no store and are not refused as if one were loading. They last for the session.
pub fn without_preset_store(s: &mut Session) {
    let library = library_mut(s);
    library.attached = true;
    library.pending.clear();
}

pub(crate) fn library_mut(s: &mut Session) -> &mut AdjustmentLibrary {
    s.slot_or_default_mut::<AdjustmentLibrary>()
}

/// The name `p` gives in `key`, trimmed: an empty or blank one is refused, as is one over [`MAX_NAME_CHARS`].
fn name_param(p: &Value, key: &str, cmd: &str) -> Result<String> {
    let name = p.get(key).and_then(Value::as_str).ok_or_else(|| bad(cmd, format!("give \"{key}\": text")))?.trim();
    if name.is_empty() {
        return Err(bad(cmd, "the name is empty: give the preset or group a name"));
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(bad(cmd, format!("the name is longer than {MAX_NAME_CHARS} characters")));
    }
    Ok(name.to_string())
}

fn id_param<'a>(p: &'a Value, key: &str, cmd: &str) -> Result<Option<&'a str>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(id)) => Ok(Some(id)),
        Some(_) => Err(bad(cmd, format!("\"{key}\" must be an id (text)"))),
    }
}

/// An adjustment layer's step, when its adjustment comes back the same from its params: it would otherwise apply as
/// something else, so it is refused.
fn step_of(layer: &Layer, adj: &Adjustment, mode: ColorMode) -> Result<Option<OwnStep>> {
    if matches!(adj, Adjustment::Unsupported { .. }) {
        return Ok(None);
    }
    let kind = crate::cmd::adjust_params::adjustment_kind(adj);
    let params = match adj {
        Adjustment::ColorLookup { .. } => color_lookup_params(adj),
        _ => exact_colors(adj, crate::adjust_params::to_params(adj)),
    };
    let back_is_same = |params: &Value| crate::adjust_params::from_params(kind, params, None, mode).is_ok_and(|back| back == *adj);
    if back_is_same(&params) {
        return Ok(Some(OwnStep { kind: kind.into(), params, blend: layer.blend }));
    }
    // A Photo Filter density the panel's tenth of a percent does not give back: the reader divides an f32 by 100, so
    // one of the f32 values next to density × 100 does.
    if let Adjustment::PhotoFilter { density, .. } = adj {
        let near = (density * 100.0).to_bits();
        for bits in near.saturating_sub(4)..=near.saturating_add(4) {
            let mut exact = params.clone();
            exact["density"] = json!(f64::from(f32::from_bits(bits)));
            if back_is_same(&exact) {
                return Ok(Some(OwnStep { kind: kind.into(), params: exact, blend: layer.blend }));
            }
        }
    }
    Err(bad(SAVE, format!("the settings of “{}” can't be kept in a preset", layer.name)))
}

/// `to_params` writes colours as "#rrggbb", rounded to bytes; a preset keeps them as they are, as [r, g, b] in 0..1,
/// which the params take too. A Gradient Map drawn from a gradient keeps that gradient's params.
fn exact_colors(adj: &Adjustment, mut params: Value) -> Value {
    match adj {
        Adjustment::BlackWhite { tint: Some(color), .. } => params["tintColor"] = json!(color),
        Adjustment::PhotoFilter { color, .. } => params["color"] = json!(color),
        Adjustment::GradientMap { stops, source: None, .. } => {
            params["stops"] = json!(stops.iter().map(|(at, color)| json!([at, color])).collect::<Vec<_>>());
        }
        _ => {}
    }
    params
}

/// A Color Lookup's params with its table: `to_params` keeps only its options, so the look goes by its built-in id, or
/// the file it was read from goes along (base64), or "none".
fn color_lookup_params(adj: &Adjustment) -> Value {
    let mut params = crate::adjust_params::to_params(adj);
    let Adjustment::ColorLookup { name, lut, source, .. } = adj else { return params };
    match (lut, source) {
        (None, _) => params["lut"] = json!("none"),
        (Some(_), Some(source)) => {
            let format = match source.format {
                photocraft_doc::adjust::LutFormat::Cube => "cube",
                photocraft_doc::adjust::LutFormat::ThreeDl => "3dl",
                photocraft_doc::adjust::LutFormat::Look => "look",
            };
            params["data"] = json!(base64::engine::general_purpose::STANDARD.encode(source.bytes.as_slice()));
            params["dataEncoding"] = json!("base64");
            params["fileName"] = json!(name);
            params["lutFormat"] = json!(format);
            params["dataOrder"] = json!(if source.data_order_bgr { "bgr" } else { "rgb" });
            params["tableOrder"] = json!(if source.table_order_rgb { "rgb" } else { "bgr" });
        }
        (Some(_), None) => {
            if let Some((id, _)) = craft_cms::lutfile::BUILTIN.iter().find(|(_, title)| title == name) {
                params["lut"] = json!(id);
            }
        }
    }
    params
}

/// The steps of `layer`: an adjustment layer's, or a group's shown adjustment layers', bottom first. A layer hidden
/// is left out, as the picture shows the look without it, whether it is selected or inside a selected group.
fn collect(layer: &Layer, mode: ColorMode, depth: usize, seen: &mut BTreeSet<LayerId>, out: &mut Vec<OwnStep>) -> Result<()> {
    if !layer.visible || !seen.insert(layer.id) || depth > MAX_LAYER_DEPTH {
        return Ok(());
    }
    match &layer.content {
        LayerContent::Adjustment(adj) => out.extend(step_of(layer, adj, mode)?),
        LayerContent::Group(_) => {
            for child in layer.children().unwrap_or_default() {
                collect(child, mode, depth + 1, seen, out)?;
            }
        }
        _ => {}
    }
    if out.len() > MAX_STEPS {
        return Err(bad(SAVE, format!("a preset holds at most {MAX_STEPS} adjustment layers")));
    }
    Ok(())
}

/// Whether `id` shows in the picture as far as its own and its groups' eyes go: a layer in a hidden group is hidden too.
fn shown(doc: &Document, id: LayerId) -> bool {
    let index = doc.layers.index();
    let mut at = Some(id);
    while let Some(current) = at {
        if !doc.layer(current).is_some_and(|layer| layer.visible) {
            return false;
        }
        at = index.parent(current);
    }
    true
}

/// Whether Save has something to keep: one of the selected layers is an adjustment layer, or a group holding one.
/// Save itself still refuses an adjustment whose settings don't come back the same.
pub fn savable(s: &Session) -> bool {
    fn holds(layer: &Layer, depth: usize) -> bool {
        layer.visible
            && match &layer.content {
                LayerContent::Adjustment(adj) => !matches!(adj, Adjustment::Unsupported { .. }),
                LayerContent::Group(_) => depth < MAX_LAYER_DEPTH && layer.children().unwrap_or_default().iter().any(|child| holds(child, depth + 1)),
                _ => false,
            }
    }
    let Some(state) = s.active() else { return false };
    state.selected_layers().iter().filter(|id| shown(&state.doc, **id)).filter_map(|id| state.doc.layer(*id)).any(|layer| holds(layer, 0))
}

/// Why Save would refuse the selected layers before it asks for a name: an adjustment whose settings don't come back the
/// same, or too many layers; `None` when it takes them. Save itself refuses the same.
pub fn save_refusal(s: &Session) -> Option<String> {
    let state = s.active()?;
    if let Some(why) = library(s).refusal(SAVE) {
        return Some(why);
    }
    let index = state.doc.layers.index();
    let mut ids = state.selected_layers().to_vec();
    ids.sort_by(|a, b| index.path(*a).cmp(&index.path(*b)));
    ids.dedup();
    let (mut steps, mut seen) = (Vec::new(), BTreeSet::new());
    ids.into_iter()
        .filter(|id| shown(&state.doc, *id))
        .filter_map(|id| state.doc.layer(id))
        .find_map(|layer| collect(layer, state.doc.mode, 0, &mut seen, &mut steps).err())
        .map(|e| e.to_string())
}

/// The picture of `doc` as a PNG, at most [`PICTURE_SIDE`] a side.
fn picture_of(doc: &Document) -> Option<Arc<Vec<u8>>> {
    let image = photocraft_compose::thumbnail(doc, PICTURE_SIDE);
    let img = photocraft_codecs::Image::from_u8(image.width, image.height, photocraft_codecs::ChannelLayout::Rgba, image.pixels).ok()?;
    let png = photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).ok()?;
    (png.len() <= MAX_PICTURE_BYTES).then(|| Arc::new(png))
}

/// A PNG picture as width, height and RGBA bytes (for the panel's tiles).
pub fn decode_picture(png: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    // The size from the PNG header first, so a small file can't claim a huge image.
    let side = |at: usize| png.get(at..at + 4).and_then(|b| <[u8; 4]>::try_from(b).ok()).map(u32::from_be_bytes);
    if png.get(..8) != Some(b"\x89PNG\r\n\x1a\n".as_slice()) || png.get(12..16) != Some(b"IHDR".as_slice()) {
        return None;
    }
    let (w, h) = (side(16)?, side(20)?);
    if w == 0 || h == 0 || w > 4 * PICTURE_SIDE || h > 4 * PICTURE_SIDE {
        return None;
    }
    let image = photocraft_codecs::decode(png).ok()?;
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 || width > 4 * PICTURE_SIDE || height > 4 * PICTURE_SIDE {
        return None;
    }
    let rgba = image.convert(photocraft_codecs::ChannelLayout::Rgba, photocraft_codecs::SampleType::U8).data().to_vec();
    (rgba.len() == width as usize * height as usize * 4).then_some((width, height, rgba))
}

fn save(s: &mut Session, p: &Value) -> Result<Value> {
    let name = name_param(p, "name", SAVE)?;
    let group = id_param(p, "group", SAVE)?.map(str::to_string);
    if let Some(id) = &group {
        library(s).group_path(id, SAVE, "group")?;
    }
    let state = s.active().ok_or_else(|| EngineError::Disabled(SAVE.into(), "no document open".into()))?;
    let doc = &state.doc;
    let ids: Vec<LayerId> = match p.get("layers") {
        None | Some(Value::Null) => state.selected_layers().to_vec(),
        Some(Value::Array(ids)) => {
            ids.iter().map(|id| id.as_u64().map(LayerId).ok_or_else(|| bad(SAVE, "\"layers\" must be layer ids (numbers)"))).collect::<Result<_>>()?
        }
        Some(_) => return Err(bad(SAVE, "\"layers\" must be an array of layer ids")),
    };
    if ids.len() > MAX_ENTRIES {
        return Err(bad(SAVE, "too many layers"));
    }
    // Bottom to top, as the layers stack, whatever order they were named in.
    let index = doc.layers.index();
    let mut ids = ids;
    ids.sort_by(|a, b| index.path(*a).cmp(&index.path(*b)));
    ids.dedup();
    let mut steps = Vec::new();
    let mut seen = BTreeSet::new();
    let mut hidden = false;
    for id in ids {
        let layer = doc.layer(id).ok_or_else(|| bad(SAVE, format!("no layer {}", id.0)))?;
        if !shown(doc, id) {
            hidden = true;
            continue;
        }
        collect(layer, doc.mode, 0, &mut seen, &mut steps)?;
    }
    if steps.is_empty() && hidden {
        return Err(bad(SAVE, "the layers are hidden: a preset keeps the adjustment layers that are shown"));
    }
    if steps.is_empty() {
        return Err(bad(SAVE, "none of the layers is an adjustment layer: a preset keeps adjustment layers only"));
    }
    let body = Body::Own { steps, mode: doc.mode, picture: picture_of(doc) };
    let preset = LibPreset { id: String::new(), name, body };
    library_mut(s).run(Op::Save { group, preset })
}

fn new_group(s: &mut Session, p: &Value) -> Result<Value> {
    let name = name_param(p, "name", NEW_GROUP)?;
    let parent = id_param(p, "parent", NEW_GROUP)?.map(str::to_string);
    library_mut(s).run(Op::NewGroup { parent, name })
}

fn rename(s: &mut Session, p: &Value) -> Result<Value> {
    let id = id_param(p, "id", RENAME)?.ok_or_else(|| bad(RENAME, "give \"id\": a preset or group id (see adjustment.presets.list)"))?.to_string();
    let name = name_param(p, "name", RENAME)?;
    library_mut(s).run(Op::Rename { id, name })
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let id = id_param(p, "id", DELETE)?.ok_or_else(|| bad(DELETE, "give \"id\": a preset or group id (see adjustment.presets.list)"))?.to_string();
    library_mut(s).run(Op::Delete { id })
}

/// The library commands. None has a menu entry: the Adjustments panel's Presets tab runs them.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: SAVE,
            label: "Save Adjustment Preset",
            menu: &[],
            shortcut: None,
            params: r##"{"name":text, "group":id?, "layers":[layerId]?} (keeps the adjustment layers of the layers given, else of the selected layers, as a preset first in the group given, else in the first group; a group layer gives its adjustment layers; kinds, settings, order and blend modes are kept, masks, opacity and clipping are not; the picture is the document's; not a History step) → {id, group}"##,
            enabled: super::super::has_doc,
            run: save,
            journal: false,
        },
        CommandSpec {
            id: NEW_GROUP,
            label: "New Adjustment Preset Group",
            menu: &[],
            shortcut: None,
            params: r##"{"name":text, "parent":id?} (adds an empty group, last in the group given or at the top level; not a History step) → {id, group} (group = the parent, null at the top level)"##,
            enabled: |_| Ok(()),
            run: new_group,
            journal: false,
        },
        CommandSpec {
            id: RENAME,
            label: "Rename Adjustment Preset",
            menu: &[],
            shortcut: None,
            params: r##"{"id":text, "name":text} (a preset or group id from adjustment.presets.list, built-in ones too; names repeat freely, ids tell them apart; not a History step) → {id, name}"##,
            enabled: |_| Ok(()),
            run: rename,
            journal: false,
        },
        CommandSpec {
            id: DELETE,
            label: "Delete Adjustment Preset",
            menu: &[],
            shortcut: None,
            params: r##"{"id":text} (a preset, or a group with everything in it; built-in ones too; asks nothing; not a History step) → {deleted}"##,
            enabled: |_| Ok(()),
            run: delete,
            journal: false,
        },
    ]
}

// The stored library (`adjustment-presets.json`).

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileLibrary {
    format: String,
    version: u32,
    next_id: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    deleted_builtins: Vec<String>,
    groups: Vec<FileGroup>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileGroup {
    id: String,
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    builtin: Option<String>,
    #[serde(default)]
    presets: Vec<FilePreset>,
    #[serde(default)]
    groups: Vec<FileGroup>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FilePreset {
    id: String,
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    builtin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    color_mode: Option<ColorMode>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    layers: Vec<FileStep>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    picture: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct FileStep {
    kind: String,
    params: Value,
    mode: String,
}

fn file_group(group: &LibGroup) -> FileGroup {
    FileGroup {
        id: group.id.clone(),
        name: group.name.clone(),
        builtin: group.builtin.map(str::to_string),
        presets: group.presets.iter().map(file_preset).collect(),
        groups: group.groups.iter().map(file_group).collect(),
    }
}

fn file_preset(preset: &LibPreset) -> FilePreset {
    match &preset.body {
        Body::Builtin(builtin) => FilePreset {
            id: preset.id.clone(),
            name: preset.name.clone(),
            builtin: Some(builtin.id.into()),
            color_mode: None,
            layers: Vec::new(),
            picture: None,
        },
        Body::Own { steps, mode, picture } => FilePreset {
            id: preset.id.clone(),
            name: preset.name.clone(),
            builtin: None,
            color_mode: Some(*mode),
            layers: steps.iter().map(|step| FileStep { kind: step.kind.clone(), params: step.params.clone(), mode: step.blend.key().into() }).collect(),
            picture: picture.as_ref().map(|png| base64::engine::general_purpose::STANDARD.encode(png.as_slice())),
        },
    }
}

/// The library as the store keeps it.
pub(crate) fn encode_file(library: &AdjustmentLibrary) -> std::result::Result<Vec<u8>, String> {
    let file = FileLibrary {
        format: FORMAT.into(),
        version: 1,
        next_id: library.next_id,
        deleted_builtins: library.deleted_builtins.iter().cloned().collect(),
        groups: library.groups.iter().map(file_group).collect(),
    };
    serde_json::to_vec(&file).map_err(|e| e.to_string())
}

/// Checks a stored library as it is read; any fault refuses the whole file.
struct Reader {
    ids: BTreeSet<String>,
    entries: usize,
}

impl Reader {
    fn id(&mut self, id: String) -> std::result::Result<String, String> {
        if id.is_empty() || id.len() > 64 {
            return Err(format!("an id of {} bytes", id.len()));
        }
        if !self.ids.insert(id.clone()) {
            return Err(format!("the id `{id}` is used twice"));
        }
        self.entries += 1;
        if self.entries > MAX_ENTRIES {
            return Err(format!("more than {MAX_ENTRIES} presets and groups"));
        }
        Ok(id)
    }

    fn name(name: String) -> std::result::Result<String, String> {
        if name.trim().is_empty() || name.chars().count() > MAX_NAME_CHARS {
            return Err("a name that is empty or too long".into());
        }
        Ok(name)
    }

    fn group(&mut self, group: FileGroup, depth: usize) -> std::result::Result<LibGroup, String> {
        if depth > MAX_GROUP_DEPTH {
            return Err(format!("groups nested more than {MAX_GROUP_DEPTH} deep"));
        }
        let builtin = match group.builtin {
            Some(name) => Some(*GROUPS.iter().find(|known| **known == name).ok_or_else(|| format!("an unknown built-in group `{name}`"))?),
            None => None,
        };
        let id = self.id(group.id)?;
        if builtin.is_some_and(|name| builtin_group_id(name) != id) {
            return Err(format!("the built-in group `{id}` has another id"));
        }
        let name = Self::name(group.name)?;
        let presets = group.presets.into_iter().map(|preset| self.preset(preset)).collect::<std::result::Result<_, _>>()?;
        let groups = group.groups.into_iter().map(|inner| self.group(inner, depth + 1)).collect::<std::result::Result<_, _>>()?;
        Ok(LibGroup { id, name, builtin, presets, groups })
    }

    fn preset(&mut self, preset: FilePreset) -> std::result::Result<LibPreset, String> {
        let id = self.id(preset.id)?;
        let name = Self::name(preset.name)?;
        let body = match preset.builtin {
            Some(builtin) => {
                let found = super::find(&builtin).ok_or_else(|| format!("an unknown built-in preset `{builtin}`"))?;
                if found.id != id {
                    return Err(format!("the built-in preset `{builtin}` has another id"));
                }
                Body::Builtin(found)
            }
            None => {
                let mode = preset.color_mode.ok_or_else(|| format!("the preset `{id}` has no colour mode"))?;
                if preset.layers.is_empty() || preset.layers.len() > MAX_STEPS {
                    return Err(format!("the preset `{id}` has {} layers", preset.layers.len()));
                }
                let steps = preset.layers.into_iter().map(|step| Self::step(step, mode)).collect::<std::result::Result<_, _>>()?;
                let picture = match preset.picture {
                    Some(text) => {
                        let png = base64::engine::general_purpose::STANDARD.decode(text).map_err(|e| format!("the picture of `{id}`: {e}"))?;
                        if png.len() > MAX_PICTURE_BYTES {
                            return Err(format!("the picture of `{id}` is too large"));
                        }
                        Some(Arc::new(png))
                    }
                    None => None,
                };
                Body::Own { steps, mode, picture }
            }
        };
        Ok(LibPreset { id, name, body })
    }

    fn step(step: FileStep, mode: ColorMode) -> std::result::Result<OwnStep, String> {
        let blend = BlendMode::from_key(&step.mode).ok_or_else(|| format!("an unknown blend mode `{}`", step.mode))?;
        if step.kind == "unsupported" || !step.params.is_object() {
            return Err(format!("a layer of kind `{}` PhotoCraft can't apply", step.kind));
        }
        crate::adjust_params::from_params(&step.kind, &step.params, None, mode).map_err(|e| format!("a layer of kind `{}`: {e}", step.kind))?;
        Ok(OwnStep { kind: step.kind, params: step.params, blend })
    }
}

/// A stored library, checked whole: any fault refuses the file. Built-in presets and groups neither in it nor deleted
/// (ones a later build added) are added to it.
pub(crate) fn decode_file(bytes: &[u8]) -> std::result::Result<AdjustmentLibrary, String> {
    let file: FileLibrary = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if file.format != FORMAT {
        return Err("not a file of adjustment presets".into());
    }
    if file.version != 1 {
        return Err(format!("unsupported version {}", file.version));
    }
    let mut reader = Reader { ids: BTreeSet::new(), entries: 0 };
    let groups: Vec<LibGroup> = file.groups.into_iter().map(|group| reader.group(group, 1)).collect::<std::result::Result<_, _>>()?;
    let deleted_builtins: BTreeSet<String> = file.deleted_builtins.into_iter().collect();
    // Past every id the file holds, whatever its counter says, so a new id is never one in use.
    let used = reader.ids.iter().filter_map(|id| id.strip_prefix("own.").or_else(|| id.strip_prefix("group."))).filter_map(|n| n.parse::<u64>().ok()).max();
    let next_id = used.map_or(Some(1), |n| n.checked_add(1)).ok_or("no ids are left")?.max(file.next_id);
    let mut library =
        AdjustmentLibrary { groups, next_id, rev: 0, deleted_builtins, attached: false, pending: Vec::new(), generation: 0, remap: HashMap::new() };
    for seed in seed_groups(&library.deleted_builtins) {
        if !reader.ids.contains(&seed.id) {
            let presets: Vec<LibPreset> = seed.presets.into_iter().filter(|preset| !reader.ids.contains(&preset.id)).collect();
            reader.ids.extend(presets.iter().map(|preset| preset.id.clone()));
            library.groups.push(LibGroup { presets, ..seed });
            continue;
        }
        let missing: Vec<LibPreset> = seed.presets.into_iter().filter(|preset| !reader.ids.contains(&preset.id)).collect();
        if let Some((path, None)) = locate(&library.groups, &seed.id)
            && let Some(group) = group_at_mut(&mut library.groups, &path)
        {
            group.presets.extend(missing);
        }
    }
    if entries(&library.groups) > MAX_ENTRIES {
        return Err(format!("more than {MAX_ENTRIES} presets and groups with the built-in ones"));
    }
    Ok(library)
}
