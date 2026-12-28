//! The Levels entries of the Properties panel menu from the engine side (photocraft #25709):
//! Save Levels Preset…, Load Levels Preset… and Auto Options…, so the CLI, the control channel and
//! MCP can do what the menu does.
//!
//! A preset is a name plus the Levels settings in the form [`image.adjustments.levels`] already
//! takes (`inBlack`, `gamma`, `inWhite`, `outBlack`, `outWhite` and the channel keys), so the file
//! holds no second Levels model that could drift from the adjustment itself. The file ([`EXT`],
//! `Levels.plvl`) is UTF-8 JSON, read through the engine's own parser
//! ([`crate::adjust_params::from_params`]), which is what rejects a damaged or nonsensical file:
//!
//! ```text
//! { "photoCraftLevelsPreset": 1, "name": "My Levels", "space": "rgb", "levels": { "inBlack": 12, "gamma": 1.2, … } }
//! ```
//!
//! There is no user preset list yet (the Levels Preset dropdown is #9263): Save writes a Levels
//! layer's settings to a file, and Load reads a file into a Levels layer as one history state.
//!
//! [`image.adjustments.levels`]: crate::adjust_params

use photocraft_doc::adjust::{LevelsChannel, ToneSpace};
use photocraft_doc::{Adjustment, ColorMode, LayerContent, LayerId};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::bad;
use crate::adjust_params;
use crate::commands::{CommandSpec, layer_param};
use crate::{EngineError, Result, Session};

/// The extension of PhotoCraft's Levels preset file.
pub const EXT: &str = "plvl";
/// The file format this reads and writes.
const VERSION: u32 = 1;
/// Largest accepted preset file; a preset is five numbers per channel.
pub const MAX_FILE_BYTES: u64 = 1 << 16;
/// Longest preset name kept, in characters.
const MAX_NAME: usize = 255;

pub const SAVE: &str = "levels.presets.save";
pub const LOAD: &str = "levels.presets.load";
pub const AUTO: &str = "levels.auto";

/// The Auto algorithms [`AUTO`] has, as its `algorithm` names them. The first is the default: what the
/// Levels Auto button does on the composite channel.
pub const ALGORITHMS: [&str; 2] = ["monochromatic", "perChannel"];

/// The file's JSON shape.
#[derive(Serialize, Deserialize)]
struct File {
    #[serde(rename = "photoCraftLevelsPreset")]
    version: u32,
    #[serde(default)]
    name: Option<String>,
    /// The colour mode family the channel keys belong to: `rgb`, `cmyk` or `lab`.
    space: String,
    levels: Value,
}

fn space_name(space: ToneSpace) -> &'static str {
    match space {
        ToneSpace::Rgb => "rgb",
        ToneSpace::Cmyk => "cmyk",
        ToneSpace::Lab => "lab",
    }
}

/// The Levels adjustment layer a command works on: `layer`, else the active layer.
fn levels_layer<'a>(s: &'a Session, p: &Value, cmd: &str) -> Result<(LayerId, &'a Adjustment)> {
    let id = layer_param(s, p)?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    match st.doc.layer(id).map(|layer| &layer.content) {
        Some(LayerContent::Adjustment(adj @ Adjustment::Levels { .. })) => Ok((id, adj)),
        Some(_) => Err(bad(cmd, "the layer must be a Levels adjustment layer")),
        None => Err(EngineError::NoLayer(id)),
    }
}

/// Enabled while the active layer is a Levels adjustment layer.
pub fn on_levels_layer(s: &Session) -> std::result::Result<(), String> {
    let active = s.active().and_then(|st| st.doc.layer(st.active_layer?));
    match active.map(|layer| &layer.content) {
        Some(LayerContent::Adjustment(Adjustment::Levels { .. })) => Ok(()),
        _ => Err("select a Levels adjustment layer".into()),
    }
}

/// Whether [`AUTO`] can work on the Levels layer `adj` of a document of `mode`: it measures the red, green and blue
/// channels, so both the document and the layer's own tone space (which the channel keys set, whatever the mode is)
/// must be RGB.
pub fn auto_possible(mode: ColorMode, adj: &Adjustment) -> std::result::Result<(), String> {
    if mode != ColorMode::Rgb {
        return Err("Auto Options needs an RGB document".into());
    }
    match adj {
        Adjustment::Levels { space: ToneSpace::Rgb, .. } => Ok(()),
        _ => Err("Auto Options needs a Levels layer with RGB channels".into()),
    }
}

/// [`on_levels_layer`] for a layer and document [`auto_possible`] accepts.
fn auto_enabled(s: &Session) -> std::result::Result<(), String> {
    on_levels_layer(s)?;
    let st = s.active().ok_or("no document is open")?;
    let layer = st.active_layer.and_then(|id| st.doc.layer(id)).ok_or("select a Levels adjustment layer")?;
    match &layer.content {
        LayerContent::Adjustment(adj) => auto_possible(st.doc.mode, adj),
        _ => Err("select a Levels adjustment layer".into()),
    }
}

/// The preset file of `adj`'s settings under `name`, unrounded, so loading it gives back the same settings.
pub fn to_bytes(name: &str, adj: &Adjustment) -> Result<Vec<u8>> {
    let Adjustment::Levels { space, .. } = adj else { return Err(bad("levels preset", "not a Levels adjustment")) };
    let levels = adjust_params::to_dialog_params(adj);
    let file = File { version: VERSION, name: Some(name.to_owned()), space: space_name(*space).to_owned(), levels };
    serde_json::to_vec_pretty(&file).map_err(|e| EngineError::Other(format!("cannot write the Levels preset: {e}")))
}

/// The five settings of one channel, as the preset's `levels` object and each channel object in it name them.
const SETTINGS: [&str; 5] = ["inBlack", "gamma", "inWhite", "outBlack", "outWhite"];

/// The name and the Levels adjustment a preset file holds, for a Levels layer of tone space `target` in a
/// document of `mode`. A file that is empty, is not a preset, is of another version, was saved from a layer of
/// another colour mode, names no Levels setting or holds settings the Levels command refuses is an error;
/// nothing is read partly.
pub fn from_bytes(bytes: &[u8], mode: ColorMode, target: ToneSpace) -> Result<(String, Adjustment)> {
    let cmd = "levels preset file";
    if bytes.is_empty() {
        return Err(bad(cmd, "the file is empty"));
    }
    let file: File = serde_json::from_slice(bytes).map_err(|e| bad(cmd, format!("not a Levels preset file: {e}")))?;
    if file.version != VERSION {
        return Err(bad(cmd, format!("Levels preset format version {} is not supported", file.version)));
    }
    if !file.levels.is_object() {
        return Err(bad(cmd, "`levels` must be an object"));
    }
    let here = space_name(target);
    let foreign = |space: &str| bad(cmd, format!("the preset was saved in a {space} document and this one is {here}"));
    if file.space != here {
        return Err(foreign(&file.space));
    }
    // Neutral settings of the layer's own space: keys that name no channel keep that space, and nothing of the
    // layer's current settings is left in the result.
    let neutral = Adjustment::Levels { master: LevelsChannel::default(), per_channel: Default::default(), space: target, black: LevelsChannel::default() };
    let adj = adjust_params::from_params("levels", &file.levels, Some(&neutral), mode)?;
    // The parser takes the space from the channel keys it finds, whatever `space` says.
    match &adj {
        Adjustment::Levels { space, .. } if *space == target => {}
        Adjustment::Levels { space, .. } => return Err(foreign(space_name(*space))),
        _ => return Err(bad(cmd, "not a Levels preset file")),
    }
    // A file whose keys are all unknown (misspelled, or none) would otherwise load as the neutral Levels.
    let named = |key: &&str| file.levels.get(*key).is_some_and(|value| !value.is_null());
    if !SETTINGS.iter().chain(&["gray"]).chain(adjust_params::channel_keys(target)).any(named) {
        return Err(bad(cmd, "`levels` names no Levels setting"));
    }
    // Lab has no composite: its parser reads lightness from the top-level keys and never looks at `gray`, so a
    // file that names only `gray` would load as the neutral Levels.
    if target == ToneSpace::Lab && named(&"gray") {
        return Err(bad(cmd, "`levels.gray` is not a Levels setting of a Lab layer"));
    }
    // A channel object that names none of the five settings would likewise reset that channel.
    for key in std::iter::once(&"gray").chain(adjust_params::channel_keys(target)) {
        if let Some(channel) = file.levels.get(*key).and_then(Value::as_object)
            && !SETTINGS.iter().any(|setting| channel.get(*setting).is_some_and(|value| !value.is_null()))
        {
            return Err(bad(cmd, format!("`levels.{key}` names no Levels setting")));
        }
    }
    let name: String = file.name.unwrap_or_default().trim().chars().take(MAX_NAME).collect();
    Ok((name, adj))
}

fn save(s: &mut Session, p: &Value) -> Result<Value> {
    let (_, adj) = levels_layer(s, p, SAVE)?;
    let path = match p.get("path") {
        None | Some(Value::Null) => None,
        Some(Value::String(path)) if !path.trim().is_empty() => Some(path.trim().to_owned()),
        Some(_) => return Err(bad(SAVE, "`path` must be a non-empty file name")),
    };
    let name = match p.get("name") {
        None | Some(Value::Null) => path.as_deref().and_then(|path| std::path::Path::new(path).file_stem()).map(|stem| stem.to_string_lossy().into_owned()),
        Some(Value::String(name)) if !name.trim().is_empty() => Some(name.trim().to_owned()),
        Some(_) => return Err(bad(SAVE, "`name` must be a non-empty string")),
    };
    let name: String = name.unwrap_or_else(|| "Levels".to_owned()).chars().take(MAX_NAME).collect();
    let bytes = to_bytes(&name, adj)?;
    let mut out = json!({"name": name});
    match path {
        Some(path) => {
            crate::file_cmds::write_file(&path, &bytes)?;
            out["path"] = json!(path);
        }
        None => out["data"] = json!(photocraft_paint::tile::b64_encode(&bytes)),
    }
    Ok(out)
}

/// Replaces the Levels layer `id`'s settings with `adj` as one "Modify Levels Layer" state.
fn set_levels(s: &mut Session, id: LayerId, adj: Adjustment) -> Result<()> {
    let label = format!("Modify {} Layer", adj.layer_label());
    s.edit(&label, |doc, _| {
        let layer = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        match &mut layer.content {
            LayerContent::Adjustment(current @ Adjustment::Levels { .. }) => {
                *current = adj;
                Ok(())
            }
            _ => Err(EngineError::Other("not a Levels adjustment layer".into())),
        }
    })
}

fn load(s: &mut Session, p: &Value) -> Result<Value> {
    let (id, current) = levels_layer(s, p, LOAD)?;
    let Adjustment::Levels { space: target, .. } = current else { return Err(bad(LOAD, "the layer must be a Levels adjustment layer")) };
    let target = *target;
    let mode = s.active().ok_or(EngineError::NoDocument)?.doc.mode;
    let (bytes, stem) = crate::preset_import_cmds::file_bytes_limited(p, LOAD, &format!(".{EXT} file"), MAX_FILE_BYTES)?;
    let (name, adj) = from_bytes(&bytes, mode, target)?;
    let levels = adjust_params::to_params(&adj);
    set_levels(s, id, adj)?;
    Ok(json!({"layer": id.0, "name": if name.is_empty() { stem } else { name }, "levels": levels}))
}

/// The black and white input of a 256-bin histogram with 0.1 % clipped at each end, as Image › Auto
/// Contrast finds them; the whole range when the two would come closer than Levels allows.
fn clipped_inputs(histogram: &[u64; 256]) -> (f32, f32) {
    let (black, white) = crate::edit_cmds::clip_points(histogram, 0.001);
    // In whole levels: the difference of two f32 fractions two levels apart can round to just under 2/255.
    if ((white - black) * 255.0).round() < 2.0 { (0.0, 1.0) } else { (black, white) }
}

fn auto(s: &mut Session, p: &Value) -> Result<Value> {
    let (id, adj) = levels_layer(s, p, AUTO)?;
    let algorithm = match p.get("algorithm") {
        None | Some(Value::Null) => ALGORITHMS[0],
        Some(v) => ALGORITHMS
            .into_iter()
            .find(|name| v.as_str() == Some(name))
            .ok_or_else(|| bad(AUTO, format!("`algorithm` must be one of {}", ALGORITHMS.join(", "))))?,
    };
    let st = s.active().ok_or(EngineError::NoDocument)?;
    auto_possible(st.doc.mode, adj).map_err(|message| bad(AUTO, message))?;
    let area = st.doc.bounds();
    if u64::from(area.width()) * u64::from(area.height()) > photocraft_compose::MAX_RENDER_PIXELS {
        return Err(bad(AUTO, "the canvas is too large to analyse"));
    }
    // What the layer adjusts: the composite of everything below it.
    let mut below = (*st.doc).clone();
    crate::adjust_cmds::hide_from(&mut below.layers, id);
    let mut histograms = [[0u64; 256]; 3];
    for px in photocraft_compose::render(&below, area).into_px() {
        if px[3] <= 0.0 {
            continue;
        }
        for (histogram, value) in histograms.iter_mut().zip(px) {
            let bin = (value.clamp(0.0, 1.0) * 255.0).round() as usize;
            if let Some(count) = histogram.get_mut(bin) {
                *count += 1;
            }
        }
    }
    let Adjustment::Levels { master, per_channel, space, black } = adj else { return Err(bad(AUTO, "the layer must be a Levels adjustment layer")) };
    // Auto sets the inputs and puts gamma back to 1; the outputs stay as the layer has them.
    let with_inputs = |channel: &LevelsChannel, (in_black, in_white): (f32, f32)| LevelsChannel { in_black, in_white, gamma: 1.0, ..channel.clone() };
    let whole = (0.0, 1.0);
    let (master, per_channel) = if algorithm == "perChannel" {
        let [r, g, b] = per_channel;
        let [hr, hg, hb] = &histograms;
        (with_inputs(master, whole), [with_inputs(r, clipped_inputs(hr)), with_inputs(g, clipped_inputs(hg)), with_inputs(b, clipped_inputs(hb))])
    } else {
        // One pair of points for every channel, from the three histograms together, so colours keep their balance.
        let mut combined = [0u64; 256];
        for histogram in &histograms {
            for (sum, count) in combined.iter_mut().zip(histogram) {
                *sum += count;
            }
        }
        let [r, g, b] = per_channel;
        (with_inputs(master, clipped_inputs(&combined)), [with_inputs(r, whole), with_inputs(g, whole), with_inputs(b, whole)])
    };
    let adj = Adjustment::Levels { master, per_channel, space: *space, black: black.clone() };
    let levels = adjust_params::to_params(&adj);
    set_levels(s, id, adj)?;
    Ok(json!({"layer": id.0, "algorithm": algorithm, "levels": levels}))
}

/// The Levels layer commands of the Properties panel menu (#25709).
pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: SAVE,
            label: "Save Levels Preset…",
            menu: &[],
            shortcut: None,
            params: r##"{"layer":id? (a Levels adjustment layer; default: the active layer),"path":".plvl file"?,"name":str? (default: `path`'s file name)} → {name, path} or, without `path`, {name, data: base64 of the file} (Properties panel menu › Save Levels Preset…; the layer is not changed)"##,
            enabled: on_levels_layer,
            run: save,
            journal: false,
        },
        CommandSpec {
            id: LOAD,
            label: "Load Levels Preset…",
            menu: &[],
            shortcut: None,
            params: r##"{"layer":id? (a Levels adjustment layer; default: the active layer),"path":".plvl file"?,"data":base64 bytes?} → {layer, name, levels: params for image.adjustments.levels} (Properties panel menu › Load Levels Preset…; one history state; a damaged file or one saved from a Levels layer of another colour mode is refused and the layer keeps its settings)"##,
            enabled: on_levels_layer,
            run: load,
            journal: true,
        },
        CommandSpec {
            id: AUTO,
            label: "Auto Color Correction Options",
            menu: &[],
            shortcut: None,
            params: r##"{"algorithm":"monochromatic|perChannel"="monochromatic","layer":id? (a Levels adjustment layer; default: the active layer)} → {layer, algorithm, levels} (Properties panel menu › Auto Options…: sets the layer's inputs from the image below it, 0.1 % clipped at each end; monochromatic moves every channel alike, perChannel each channel by its own histogram; RGB documents and Levels layers with RGB channels only)"##,
            enabled: auto_enabled,
            run: auto,
            journal: true,
        },
    ]
}

#[cfg(test)]
mod tests {
    use photocraft_doc::adjust::{LevelsChannel, ToneSpace};
    use photocraft_doc::{Adjustment, ColorMode};

    use super::{clipped_inputs, from_bytes, to_bytes};

    /// A preset holds the settings it was saved from, not the rounded figures the dialog shows: a layer set by a
    /// script to values between those figures loads back unchanged.
    #[test]
    fn saved_settings_load_back_unrounded() {
        let channel =
            LevelsChannel { in_black: 12.3456 / 255.0, in_white: 240.1234 / 255.0, gamma: 1.2345, out_black: 3.4567 / 255.0, out_white: 250.9876 / 255.0 };
        let saved = Adjustment::Levels { master: channel.clone(), per_channel: Default::default(), space: ToneSpace::Rgb, black: LevelsChannel::default() };
        let (_, loaded) = from_bytes(&to_bytes("p", &saved).unwrap(), ColorMode::Rgb, ToneSpace::Rgb).unwrap();
        let Adjustment::Levels { master, .. } = loaded else { panic!("not a Levels adjustment") };
        assert_eq!(master.gamma, channel.gamma);
        for (got, want) in [
            (master.in_black, channel.in_black),
            (master.in_white, channel.in_white),
            (master.out_black, channel.out_black),
            (master.out_white, channel.out_white),
        ] {
            assert!((got - want).abs() < 1e-6, "loaded {got}, saved {want}");
        }
    }

    /// Lab Levels has no composite channel, so a `gray` object in a Lab preset names nothing the layer has: the file
    /// is refused instead of loading as the neutral Levels. A Lab preset that names lightness still loads.
    #[test]
    fn a_lab_preset_with_a_gray_channel_is_refused() {
        let file = |levels: &str| format!(r#"{{"photoCraftLevelsPreset": 1, "space": "lab", "levels": {levels}}}"#).into_bytes();
        for levels in [r#"{"gray": {"gamma": "wide"}}"#, r#"{"gray": {"gamma": 2}}"#] {
            assert!(from_bytes(&file(levels), ColorMode::Lab, ToneSpace::Lab).is_err(), "{levels} loaded");
        }
        let (_, loaded) = from_bytes(&file(r#"{"lightness": {"gamma": 2}}"#), ColorMode::Lab, ToneSpace::Lab).unwrap();
        let Adjustment::Levels { per_channel: [lightness, ..], .. } = loaded else { panic!("not a Levels adjustment") };
        assert!(lightness.gamma > 1.0, "the lightness setting is read: {}", lightness.gamma);
    }

    /// Two levels apart is the closest Levels allows, wherever in the range the pair sits: Auto keeps those points
    /// instead of falling back to the whole range for some positions and not for others.
    #[test]
    fn inputs_two_levels_apart_are_kept_at_every_position() {
        for low in 0..=253usize {
            let mut histogram = [0u64; 256];
            histogram[low] = 1000;
            histogram[low + 2] = 1000;
            let (black, white) = clipped_inputs(&histogram);
            assert!(black > 0.0 || low == 0, "level {low}: the black input moved to the darkest level, got {black}");
            assert!(white < 1.0 || low == 253, "level {low}: the white input moved to the lightest level, got {white}");
        }
    }
}
