//! The Adjustments panel's presets (#27430): a preset adds a Pass Through group of one to three adjustment layers in
//! one history state. `adjustment.presets.list` tells what there is and what the active document takes;
//! `adjustment.presets.apply` adds one.
//!
//! The recipes, their names, their groups and the sample picture of the tiles ([`thumbnail`]) are PhotoCraft's own:
//! nothing here is taken from another application's presets (`ATTRIBUTION.md`).
//!
//! A preset is unavailable ([`unavailable`]) with no document, in a Bitmap or Indexed Color document, when the
//! command of one of its adjustments is disabled, and when it would look different in the document's colour mode:
//! Levels, Curves and Channel Mixer values are per channel of the document's mode, so a recipe that sets them is
//! written for RGB alone, and Light exists only where the document holds it.

use std::fmt;

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Adjustment, BlendMode, Document, Layer, LayerContent, LayerId, LayerMask, Size};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

/// Lists the presets, by group, with what the active document takes.
pub const LIST: &str = "adjustment.presets.list";
/// Adds a preset's group of adjustment layers.
pub const APPLY: &str = "adjustment.presets.apply";

/// One adjustment layer of a preset.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    /// The kind, as in `layer.newAdjustmentLayer.<kind>`.
    pub kind: &'static str,
    /// The kind's params, as that command reads them (a JSON object).
    pub params: &'static str,
    /// The layer's blend mode.
    pub blend: BlendMode,
}

/// A preset: a look made of one to three adjustment layers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Preset {
    /// The id `adjustment.presets.apply` takes.
    pub id: &'static str,
    /// The group it is listed in, one of [`GROUPS`].
    pub group: &'static str,
    /// Its name, in English.
    pub name: &'static str,
    /// Its layers, bottom first.
    pub steps: &'static [Step],
}

impl Preset {
    /// The name of the group of layers the preset adds, and of its history state after "Applied Preset ".
    pub fn title(&self) -> String {
        format!("{} - {}", self.group, self.name)
    }
}

const fn step(kind: &'static str, params: &'static str) -> Step {
    Step { kind, params, blend: BlendMode::Normal }
}

const fn blended(kind: &'static str, params: &'static str, blend: BlendMode) -> Step {
    Step { kind, params, blend }
}

/// The groups, in the panel's order.
pub const GROUPS: [&str; 4] = ["Tone", "Color", "Monochrome", "Stylized"];

/// Every preset, in the panel's order within its group.
pub const PRESETS: &[Preset] = &[
    Preset { id: "tone.openShadows", group: "Tone", name: "Open Shadows", steps: &[step("curves", r#"{"points":[[0,0],[64,86],[192,200],[255,255]]}"#)] },
    Preset { id: "tone.softContrast", group: "Tone", name: "Soft Contrast", steps: &[blended("blackWhite", "{}", BlendMode::SoftLight)] },
    Preset {
        id: "tone.punch",
        group: "Tone",
        name: "Punch",
        steps: &[step("brightnessContrast", r#"{"contrast":30}"#), step("vibrance", r#"{"vibrance":25}"#)],
    },
    Preset {
        id: "tone.matteFade",
        group: "Tone",
        name: "Matte Fade",
        steps: &[step("levels", r#"{"outBlack":28,"outWhite":240}"#), step("hueSaturation", r#"{"saturation":-15}"#)],
    },
    Preset {
        id: "color.warmGlow",
        group: "Color",
        name: "Warm Glow",
        steps: &[step("photoFilter", r#"{"filter":"warming85","density":35}"#), step("vibrance", r#"{"vibrance":15}"#)],
    },
    Preset {
        id: "color.coolMorning",
        group: "Color",
        name: "Cool Morning",
        steps: &[step("photoFilter", r#"{"filter":"cooling80","density":30}"#), step("brightnessContrast", r#"{"brightness":10}"#)],
    },
    Preset {
        id: "color.vivid",
        group: "Color",
        name: "Vivid",
        steps: &[step("vibrance", r#"{"vibrance":45,"saturation":10}"#), step("brightnessContrast", r#"{"contrast":12}"#)],
    },
    Preset {
        id: "color.muted",
        group: "Color",
        name: "Muted",
        steps: &[
            step("hueSaturation", r#"{"saturation":-35}"#),
            step("brightnessContrast", r#"{"contrast":-10}"#),
            step("photoFilter", r#"{"filter":"sepia","density":10}"#),
        ],
    },
    Preset { id: "monochrome.plainGray", group: "Monochrome", name: "Plain Gray", steps: &[step("blackWhite", "{}")] },
    Preset {
        id: "monochrome.darkSky",
        group: "Monochrome",
        name: "Dark Sky",
        steps: &[
            step("blackWhite", r#"{"reds":90,"yellows":70,"greens":30,"cyans":-20,"blues":-40,"magentas":60}"#),
            step("brightnessContrast", r#"{"contrast":20}"#),
        ],
    },
    Preset { id: "monochrome.sepiaWash", group: "Monochrome", name: "Sepia Wash", steps: &[step("blackWhite", r##"{"tint":true,"tintColor":"#e1d3b3"}"##)] },
    Preset {
        id: "monochrome.coldSteel",
        group: "Monochrome",
        name: "Cold Steel",
        steps: &[step("blackWhite", "{}"), step("photoFilter", r#"{"filter":"deepBlue","density":30}"#)],
    },
    Preset { id: "stylized.highKey", group: "Stylized", name: "High Key", steps: &[blended("hueSaturation", r#"{"saturation":-20}"#, BlendMode::Screen)] },
    Preset {
        id: "stylized.densePrint",
        group: "Stylized",
        name: "Dense Print",
        steps: &[blended("hueSaturation", r#"{"saturation":-10}"#, BlendMode::Multiply)],
    },
    Preset {
        id: "stylized.grit",
        group: "Stylized",
        name: "Grit",
        steps: &[blended("blackWhite", "{}", BlendMode::Overlay), step("vibrance", r#"{"vibrance":-20}"#)],
    },
    Preset {
        id: "stylized.splitTone",
        group: "Stylized",
        name: "Split Tone",
        steps: &[step("colorBalance", r#"{"shadows":[-15,0,20],"highlights":[15,0,-20]}"#)],
    },
    Preset { id: "stylized.channelSwap", group: "Stylized", name: "Channel Swap", steps: &[step("channelMixer", r#"{"red":[0,0,100,0],"blue":[100,0,0,0]}"#)] },
    Preset {
        id: "stylized.posterPop",
        group: "Stylized",
        name: "Poster Pop",
        steps: &[step("posterize", r#"{"levels":5}"#), step("vibrance", r#"{"vibrance":20}"#)],
    },
];

/// The preset with `id`.
pub fn find(id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|preset| preset.id == id)
}

/// The presets of `group`, in the panel's order.
pub fn in_group(group: &str) -> impl Iterator<Item = &'static Preset> + '_ {
    PRESETS.iter().filter(move |preset| preset.group == group)
}

fn bad(msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: APPLY.into(), msg: msg.into() }
}

/// A step's params as JSON. The recipes are literals a test parses, so the fallback is never taken.
fn params(step: &Step) -> Value {
    serde_json::from_str(step.params).unwrap_or_else(|_| json!({}))
}

/// The command that adds an adjustment layer of a step's kind.
fn layer_command(step: &Step) -> String {
    format!("layer.newAdjustmentLayer.{}", step.kind)
}

/// Whether a step's values are per channel of the document's colour mode, so they are written for RGB alone: Levels
/// and Curves run on the inks in CMYK and on lightness in Lab, and Channel Mixer mixes the mode's own channels.
fn written_for_rgb(step: &Step) -> bool {
    matches!(step.kind, "levels" | "curves" | "channelMixer") && params(step).as_object().is_some_and(|values| !values.is_empty())
}

/// Why the active document does not take a preset. [`fmt::Display`] is the English sentence the commands report; the
/// Adjustments panel builds its own from the parts, so each is translated (the kind is a name from
/// [`kind_label`], the reason of a disabled kind is the command's own).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unavailable {
    /// No document is open.
    NoDocument,
    /// The document is in Bitmap mode.
    Bitmap,
    /// The document is in Indexed Color mode.
    Indexed,
    /// The group and its layers would nest deeper than [`photocraft_doc::MAX_GROUP_DEPTH`].
    TooDeep,
    /// The command of one of the preset's adjustments is disabled, for `reason`.
    KindDisabled { kind: String, reason: String },
    /// A step of `kind` sets values per channel, which are written for RGB alone.
    WrittenForRgb { kind: String },
    /// A Light step, in a document that does not hold Light.
    LightNeedsRgb,
}

impl fmt::Display for Unavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoDocument => f.write_str("no document open"),
            Self::Bitmap => f.write_str("not available in Bitmap mode"),
            Self::Indexed => f.write_str("not available in Indexed Color mode"),
            Self::TooDeep => write!(f, "layers are already nested {} groups deep", photocraft_doc::MAX_GROUP_DEPTH),
            Self::KindDisabled { kind, reason } => write!(f, "{kind}: {reason}"),
            Self::WrittenForRgb { kind } => write!(f, "its {kind} settings are written for RGB documents"),
            Self::LightNeedsRgb => f.write_str("its Light settings are written for 8 and 16-bit RGB documents"),
        }
    }
}

/// Why the active document does not take `preset`; `None` when it does.
pub fn unavailable(s: &Session, preset: &Preset) -> Option<Unavailable> {
    if let Err(reason) = takes_presets(s) {
        return Some(reason);
    }
    let Some(state) = s.active() else { return Some(Unavailable::NoDocument) };
    let (mode, depth) = (state.doc.mode, state.doc.depth);
    // The group goes beside the active layer (beside its frame, for the image of one) and its layers one level deeper.
    let active_depth = state.active_layer.and_then(|id| state.doc.insertion_path(id)).map_or(0, |path| path.len());
    if active_depth > photocraft_doc::MAX_GROUP_DEPTH {
        return Some(Unavailable::TooDeep);
    }
    for step in preset.steps {
        if let Some(reason) = s.disabled_reason(&layer_command(step)) {
            return Some(Unavailable::KindDisabled { kind: kind_label(step, mode), reason });
        }
        if written_for_rgb(step) && mode != ColorMode::Rgb {
            return Some(Unavailable::WrittenForRgb { kind: kind_label(step, mode) });
        }
        if step.kind == "light" && !Adjustment::holds_light(mode, depth) {
            return Some(Unavailable::LightNeedsRgb);
        }
    }
    None
}

/// Whether the document takes presets at all: not Bitmap or Indexed Color, which take none.
fn takes_presets(s: &Session) -> std::result::Result<(), Unavailable> {
    let state = s.active().ok_or(Unavailable::NoDocument)?;
    match state.doc.mode {
        ColorMode::Bitmap => Err(Unavailable::Bitmap),
        ColorMode::Indexed => Err(Unavailable::Indexed),
        _ => Ok(()),
    }
}

/// Whether Apply can run at all: the document takes presets and at least one of them is available, so the command is
/// never reported enabled while every call is refused (the depth limit, Multichannel).
fn apply_enabled(s: &Session) -> std::result::Result<(), String> {
    takes_presets(s).map_err(|reason| reason.to_string())?;
    let mut reasons = Vec::new();
    for preset in PRESETS {
        match unavailable(s, preset) {
            None => return Ok(()),
            Some(reason) => reasons.push(reason),
        }
    }
    // A reason every preset shares is the command's; otherwise none of them speaks for the preset a call names.
    match reasons.split_first() {
        Some((first, rest)) if rest.iter().all(|r| r == first) => Err(first.to_string()),
        _ => Err("no preset is available in this document".into()),
    }
}

/// A step's adjustment for a document of `mode`.
fn adjustment(step: &Step, mode: ColorMode) -> Result<Adjustment> {
    crate::adjust_params::from_command_params(step.kind, &params(step), None, mode)
}

/// The name of a step's kind, as its layer is named.
pub fn kind_label(step: &Step, mode: ColorMode) -> String {
    adjustment(step, mode).map_or_else(|_| step.kind.to_string(), |adj| adj.layer_label().to_string())
}

fn blend_name(blend: BlendMode) -> Value {
    Value::String(blend.key().into())
}

fn list(s: &mut Session, _: &Value) -> Result<Value> {
    let groups: Vec<Value> = GROUPS
        .iter()
        .map(|group| {
            let presets: Vec<Value> = in_group(group)
                .map(|preset| {
                    let reason = unavailable(s, preset);
                    let layers: Vec<Value> =
                        preset.steps.iter().map(|step| json!({"kind": step.kind, "params": params(step), "mode": blend_name(step.blend)})).collect();
                    let available = reason.is_none();
                    let reason = reason.map(|reason| reason.to_string());
                    json!({"id": preset.id, "name": preset.name, "layers": layers, "available": available, "reason": reason})
                })
                .collect();
            json!({"name": group, "presets": presets})
        })
        .collect();
    Ok(json!({ "groups": groups }))
}

/// A white mask at the document's depth.
fn white_mask(depth: SampleType) -> Result<LayerMask> {
    super::mask_at_depth(LayerMask::reveal_all(), depth)
}

/// The preset's group with its layers, each under a white mask. The group has no mask yet.
fn build(preset: &Preset, mode: ColorMode, depth: SampleType, mut name_of: impl FnMut(&str) -> String) -> Result<Layer> {
    let mut children = Vec::with_capacity(preset.steps.len());
    for step in preset.steps {
        let mut adj = adjustment(step, mode)?;
        crate::adjust_params::fit_light(&mut adj, mode, depth);
        let mut layer = Layer::new(name_of(adj.layer_label()), LayerContent::Adjustment(adj));
        layer.blend = step.blend;
        layer.mask = Some(white_mask(depth)?);
        children.push(layer);
    }
    Ok(Layer::group(preset.title(), children))
}

/// The preset `p` names, if the active document takes it: a missing or unknown id is a params error, a preset the
/// document does not take is refused as disabled.
fn admitted(s: &Session, p: &Value) -> Result<&'static Preset> {
    let id = p.get("preset").and_then(Value::as_str).ok_or_else(|| bad("give \"preset\": a preset id (see adjustment.presets.list)"))?;
    let preset = find(id).ok_or_else(|| bad(format!("no preset `{id}` (see adjustment.presets.list)")))?;
    if let Some(reason) = unavailable(s, preset) {
        return Err(EngineError::Disabled(APPLY.into(), reason.to_string()));
    }
    Ok(preset)
}

/// The `admit` hook: Apply's refusals of the preset are asked before dispatch drops a floating selection, so a refused
/// call leaves the piece floating, the pixels and the selection as they were and adds no History step.
pub(crate) fn admit_apply(s: &Session, id: &str, p: &Value) -> Result<()> {
    if id != APPLY {
        return Ok(());
    }
    admitted(s, p).map(|_| ())
}

fn apply(s: &mut Session, p: &Value) -> Result<Value> {
    let preset = admitted(s, p)?;
    let view_before = crate::channel_cmds::view_before_step(s);
    let label = format!("Applied Preset {}", preset.title());
    // Several selected sibling layers: the group goes above the topmost of them, as New Group places it.
    let top = s.active().and_then(|st| crate::layer_place::selected_siblings_top(&st.doc, st.selected_layers()));
    let (group, layers) = s.edit(&label, |doc, active| {
        // The layers are named as the document's next of their kind; a recipe holds each kind once.
        let mut group = build(preset, doc.mode, doc.depth, |kind| doc.next_layer_name(kind))?;
        // The selection becomes the group's mask and is dropped; without one the mask is white.
        super::mask_new_layer(doc, &mut group, &Value::Null, APPLY, true)?;
        let layers: Vec<LayerId> = group.children().unwrap_or_default().iter().map(|layer| layer.id).collect();
        let background = crate::background_cmds::background_id(doc);
        // Directly above the anchor, as a new group goes: above an open group, not into it.
        let anchor = top.or(*active);
        let open_group =
            anchor.and_then(|a| doc.layer(a)).is_some_and(|l| l.artboard().is_none() && matches!(&l.content, LayerContent::Group(g) if g.expanded));
        let place = if open_group { crate::layer_place::Place::Above } else { crate::layer_place::Place::NewGroup };
        let id = crate::layer_place::insert_new(doc, anchor, group, place);
        crate::background_cmds::keep_background_at_bottom(background, doc)?;
        crate::cmd::layer_multi_cmds::check_group_depth(doc, "Applying the preset")?;
        *active = Some(id);
        Ok((id, layers))
    })?;
    // The group's mask is what the next stroke paints; undoing the step brings the view before it back, redoing it
    // targets the mask again.
    crate::channel_cmds::keep_view_for_undo(s, view_before);
    crate::channel_cmds::target_layer_mask(s);
    crate::channel_cmds::target_layer_mask_on_redo(s);
    Ok(json!({ "group": group.0, "layers": layers.iter().map(|id| id.0).collect::<Vec<_>>() }))
}

/// The side of the sample picture, in pixels.
pub const SAMPLE_SIDE: u32 = 96;

/// The sample picture the tiles show their preset on, drawn here: a sky that lightens to the horizon, a sun, two
/// ranges of hills, a field, and a row of colour patches along the bottom. RGB in 0..1 at pixel (`x`, `y`).
fn sample_pixel(x: u32, y: u32) -> [f32; 3] {
    let side = SAMPLE_SIDE as f32;
    let (u, v) = ((x as f32 + 0.5) / side, (y as f32 + 0.5) / side);
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| {
        let t = t.clamp(0.0, 1.0);
        [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
    };
    if v > 0.86 {
        // Six patches: red, yellow, green, cyan, blue, magenta, each a little short of pure.
        const PATCHES: [[f32; 3]; 6] = [[0.85, 0.2, 0.18], [0.92, 0.82, 0.2], [0.25, 0.7, 0.3], [0.2, 0.72, 0.8], [0.22, 0.3, 0.82], [0.78, 0.25, 0.7]];
        return PATCHES[((u * 6.0) as usize).min(5)];
    }
    let far = 0.52 + 0.06 * (u * 7.0).sin() + 0.03 * (u * 17.0 + 1.0).sin();
    let near = 0.66 + 0.05 * (u * 4.0 + 2.0).sin();
    if v > near {
        return mix([0.3, 0.5, 0.2], [0.62, 0.6, 0.28], (v - near) / (0.86 - near));
    }
    if v > far {
        return mix([0.36, 0.44, 0.5], [0.24, 0.36, 0.3], (v - far) / (near - far).max(0.01));
    }
    let sky = mix([0.2, 0.42, 0.78], [0.86, 0.88, 0.9], v / 0.6);
    let (dx, dy) = (u - 0.72, v - 0.2);
    let from_sun = (dx * dx + dy * dy).sqrt();
    mix([1.0, 0.95, 0.7], sky, (from_sun - 0.08) / 0.1)
}

/// The sample picture with `preset` on it, as `side` x `side` RGBA bytes (sRGB values, opaque), the look the panel's
/// tile shows; `None` draws the sample alone. Rendered by the compositor from the layers Apply would add.
pub fn thumbnail(preset: Option<&Preset>, side: u32) -> Result<Vec<u8>> {
    let side = side.clamp(1, 512);
    let mut doc = Document::new("Preset sample", Size { width: side, height: side }, ColorMode::Rgb, SampleType::U8);
    let mut picture = Layer::raster("Sample", PixelFormat::RGBA8);
    let area = Rect::new(0, 0, side as i32, side as i32);
    let mut data = Vec::with_capacity(side as usize * side as usize * 4);
    for y in 0..side {
        for x in 0..side {
            // The sample is drawn at its own size and read at the nearest pixel.
            let at = |i: u32| (u64::from(i) * u64::from(SAMPLE_SIDE) / u64::from(side)) as u32;
            data.extend_from_slice(&sample_pixel(at(x), at(y)));
            data.push(1.0);
        }
    }
    picture.surface_mut().ok_or_else(|| EngineError::Other("the sample layer holds no pixels".into()))?.write_region(area, &data);
    doc.layers.push(picture);
    if let Some(preset) = preset {
        let mut group = build(preset, doc.mode, doc.depth, str::to_string)?;
        group.mask = Some(white_mask(doc.depth)?);
        doc.layers.push(group);
    }
    let out = photocraft_compose::composite_to_surface(&doc, area, PixelFormat::RGBA8, Some([1.0; 3])).read_region(area);
    Ok(out.iter().map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8).collect())
}

/// The preset commands. Neither has a menu entry: the Adjustments panel's Presets tab runs them.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: LIST,
            label: "List Adjustment Presets",
            menu: &[],
            shortcut: None,
            params: r##"{} → {groups:[{name,presets:[{id,name,layers:[{kind,params,mode}],available,reason}]}]} (the Adjustments panel's presets; available = the active document takes the preset, reason = why not)"##,
            enabled: |_| Ok(()),
            run: list,
            journal: false,
        },
        CommandSpec {
            id: APPLY,
            label: "Apply Adjustment Preset",
            menu: &[],
            shortcut: None,
            params: r##"{"preset":text} (an id from adjustment.presets.list; adds a Pass Through group "<Group> - <Preset>" with the preset's adjustment layers above the active layer (above the top one of several selected non-group sibling layers), in one history state "Applied Preset <Group> - <Preset>"; a selection becomes the group's mask and is dropped; refused when the document does not take the preset) → {group, layers}"##,
            enabled: apply_enabled,
            run: apply,
            journal: true,
        },
    ]
}

#[cfg(test)]
#[path = "adjustment_presets_apply_tests.rs"]
mod adjustment_presets_apply_tests;
