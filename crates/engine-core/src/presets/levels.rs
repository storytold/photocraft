//! The Levels entries of the Properties panel menu from the engine side (photocraft #25709):
//! Save Levels Preset…, Load Levels Preset… and Auto Options…, so the CLI, the control channel and
//! MCP can do what the menu does.
//!
//! A preset is a name plus the Levels settings in the form [`image.adjustments.levels`] already
//! takes (`inBlack`, `gamma`, `inWhite`, `outBlack`, `outWhite` and the channel keys), so the file
//! holds no second Levels model that could drift from the adjustment itself. The file ([`EXT`],
//! `Levels.plvl`) is UTF-8 JSON. Loading validates the tone space and restores stored channel
//! values, including input pairs closer together than the editing command allows. A Lab preset also holds the
//! layer's stored `master` record, which the Lab `levels` shape has no place for:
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
    /// A Lab layer's stored master record. Lab has no composite in the `levels` shape (its top-level keys are
    /// lightness), yet a PSD can hold one there that the layer must keep, so a Lab preset carries it here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    master: Option<Value>,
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
    let Adjustment::Levels { master, per_channel, space, black } = adj else { return Err(bad("levels preset", "not a Levels adjustment")) };
    let levels = adjust_params::levels_records(master, per_channel, *space, black, |v| json!(f64::from(v) * 255.0));
    let master = (*space == ToneSpace::Lab).then(|| adjust_params::levels_record(master, &|v| json!(f64::from(v) * 255.0)));
    let file = File { version: VERSION, name: Some(name.to_owned()), space: space_name(*space).to_owned(), levels, master };
    serde_json::to_vec_pretty(&file).map_err(|e| EngineError::Other(format!("cannot write the Levels preset: {e}")))
}

/// The five settings of one channel, as the preset's `levels` object and each channel object in it name them.
const SETTINGS: [&str; 5] = ["inBlack", "gamma", "inWhite", "outBlack", "outWhite"];

/// The name and the Levels adjustment a preset file holds, for a Levels layer of tone space `target` in a
/// document of `mode`. A file that is empty, is not a preset, is of another version, was saved from a layer of
/// another tone space, names non-null channels from another space, names no Levels setting or contains
/// invalid channel values is refused before the layer changes.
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
    if file.space != here {
        return Err(bad(cmd, format!("the preset declares {} Levels, but the target layer uses {here} Levels", file.space)));
    }
    let named = |key: &&str| file.levels.get(*key).is_some_and(|value| !value.is_null());
    for space in [ToneSpace::Rgb, ToneSpace::Cmyk, ToneSpace::Lab] {
        if space != target
            && let Some(key) = adjust_params::channel_keys(space).iter().find(|key| named(key))
        {
            return Err(bad(cmd, format!("`levels.{key}` belongs to {} Levels, but the preset targets {here} Levels", space_name(space))));
        }
    }
    // A file whose keys are all unknown (misspelled, or none) would otherwise load as the neutral Levels.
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
    // The Lab master record: an object naming a setting, and only in a Lab preset.
    if let Some(master) = &file.master {
        if target != ToneSpace::Lab {
            return Err(bad(cmd, format!("`master` belongs to Lab Levels, but the preset targets {here} Levels")));
        }
        let names_a_setting = master.as_object().is_some_and(|o| SETTINGS.iter().any(|setting| o.get(*setting).is_some_and(|value| !value.is_null())));
        if !names_a_setting {
            return Err(bad(cmd, "`master` must be an object naming a Levels setting"));
        }
    }
    let adj = adjust_params::levels_from_preset(&file.levels, target, mode, file.master.as_ref())?;
    let name: String = file.name.unwrap_or_default().trim().chars().take(MAX_NAME).collect();
    Ok((name, adj))
}

fn save(s: &mut Session, p: &Value) -> Result<Value> {
    save_with(s, p, crate::file_cmds::write_file)
}

fn save_with(s: &Session, p: &Value, write: impl FnOnce(&str, &[u8]) -> Result<()>) -> Result<Value> {
    let (_, adj) = levels_layer(s, p, SAVE)?;
    let path = match p.get("path") {
        None | Some(Value::Null) => None,
        Some(Value::String(path)) if !path.trim().is_empty() => Some(path.as_str()),
        Some(_) => return Err(bad(SAVE, "`path` must be a non-empty file name")),
    };
    let name = match p.get("name") {
        None | Some(Value::Null) => path.and_then(|path| std::path::Path::new(path).file_stem()).map(|stem| stem.to_string_lossy().into_owned()),
        Some(Value::String(name)) if !name.trim().is_empty() => Some(name.trim().to_owned()),
        Some(_) => return Err(bad(SAVE, "`name` must be a non-empty string")),
    };
    let name: String = name.unwrap_or_else(|| "Levels".to_owned()).chars().take(MAX_NAME).collect();
    let bytes = to_bytes(&name, adj)?;
    let mut out = json!({"name": name});
    match path {
        Some(path) => {
            write(path, &bytes)?;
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
    let per_channel_auto = algorithm == "perChannel";
    let snap_neutral_midtones = match p.get("snapNeutralMidtones") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(v)) => per_channel_auto && *v,
        Some(_) => return Err(bad(AUTO, "`snapNeutralMidtones` must be true or false")),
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
    let rendered = photocraft_compose::render(&below, area).into_px();
    let mut histograms = [[0u64; 256]; 3];
    for px in &rendered {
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
    // Auto sets the inputs and gamma (1.0 unless Snap Neutral Midtones computes per-channel gammas); outputs stay.
    let with_inputs = |channel: &LevelsChannel, (in_black, in_white): (f32, f32), gamma: f32| LevelsChannel { in_black, in_white, gamma, ..channel.clone() };
    let whole = (0.0, 1.0);
    let (master, per_channel) = if per_channel_auto {
        let [r, g, b] = per_channel;
        let [hr, hg, hb] = &histograms;
        let ends = [clipped_inputs(hr), clipped_inputs(hg), clipped_inputs(hb)];
        let gammas =
            if snap_neutral_midtones { photocraft_algo::tone::auto_levels::snap_neutral_midtones_rgba(&rendered, ends, st.doc.depth) } else { [1.0; 3] };
        (with_inputs(master, whole, 1.0), [with_inputs(r, ends[0], gammas[0]), with_inputs(g, ends[1], gammas[1]), with_inputs(b, ends[2], gammas[2])])
    } else {
        // One pair of points for every channel, from the three histograms together, so colours keep their balance.
        // Snap Neutral Midtones leaves Enhance Monochromatic Contrast unchanged (#28044).
        let mut combined = [0u64; 256];
        for histogram in &histograms {
            for (sum, count) in combined.iter_mut().zip(histogram) {
                *sum += count;
            }
        }
        let [r, g, b] = per_channel;
        (with_inputs(master, clipped_inputs(&combined), 1.0), [with_inputs(r, whole, 1.0), with_inputs(g, whole, 1.0), with_inputs(b, whole, 1.0)])
    };
    let adj = Adjustment::Levels { master, per_channel, space: *space, black: black.clone() };
    let levels = adjust_params::to_params(&adj);
    set_levels(s, id, adj)?;
    Ok(json!({"layer": id.0, "algorithm": algorithm, "snapNeutralMidtones": snap_neutral_midtones, "levels": levels}))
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
            params: r##"{"layer":id? (a Levels adjustment layer; default: the active layer),"path":".plvl file"?,"data":base64 bytes?} → {layer, name, levels: params for image.adjustments.levels} (Properties panel menu › Load Levels Preset…; one history state; damaged files and foreign tone spaces or channel keys are refused before the layer changes; stored channel values, and a Lab layer's stored master record, are restored as saved)"##,
            enabled: on_levels_layer,
            run: load,
            journal: true,
        },
        CommandSpec {
            id: AUTO,
            label: "Auto Color Correction Options",
            menu: &[],
            shortcut: None,
            params: r##"{"algorithm":"monochromatic|perChannel"="monochromatic","snapNeutralMidtones":bool=false,"layer":id? (a Levels adjustment layer; default: the active layer)} → {layer, algorithm, snapNeutralMidtones, levels} (Properties panel menu › Auto Options…: sets the layer's inputs from the image below it, 0.1 % clipped at each end; monochromatic moves every channel alike, perChannel each channel by its own histogram; snapNeutralMidtones adjusts perChannel gammas to bring near-gray midtones toward neutral, and the reply reports true only for perChannel with snapping enabled; RGB documents and Levels layers with RGB channels only)"##,
            enabled: auto_enabled,
            run: auto,
            journal: true,
        },
    ]
}

#[cfg(test)]
mod tests {
    use photocraft_doc::adjust::{LevelsChannel, ToneSpace};
    use photocraft_doc::{Adjustment, ColorMode, LayerContent, LayerId};
    use serde_json::{Value, json};

    use super::{LOAD, SAVE, clipped_inputs, from_bytes, save_with, to_bytes};
    use crate::Session;

    fn levels_session(mode: &str) -> (Session, LayerId) {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode})).unwrap();
        s.execute("layer.newAdjustmentLayer.levels", json!({})).unwrap();
        let layer = s.active().unwrap().active_layer.unwrap();
        (s, layer)
    }

    fn adjustment(s: &Session, layer: LayerId) -> &Adjustment {
        let LayerContent::Adjustment(adj) = &s.active().unwrap().doc.layer(layer).unwrap().content else { panic!("not an adjustment") };
        adj
    }

    #[test]
    fn save_preserves_whitespace_in_the_destination_path() {
        let (s, layer) = levels_session("rgb");
        // Check the path at the write boundary, before any file system can normalize it.
        for path in [" Punchy.plvl", "Punchy.plvl "] {
            let mut written = None;
            let reply = save_with(&s, &json!({"path": path}), |destination, bytes| {
                written = Some(destination.to_owned());
                let (_, saved) = from_bytes(bytes, ColorMode::Rgb, ToneSpace::Rgb).unwrap();
                assert_eq!(&saved, adjustment(&s, layer));
                Ok(())
            })
            .unwrap();
            assert_eq!(written.as_deref(), Some(path));
            assert_eq!(reply["path"], json!(path));
        }
        assert!(save_with(&s, &json!({"path": "  "}), |_, _| panic!("a blank path reached the writer")).is_err());
    }

    #[test]
    fn mixed_space_presets_leave_the_layer_and_history_unchanged() {
        for (space, valid, foreign) in [("cmyk", "cyan", "red"), ("rgb", "red", "lightness"), ("lab", "lightness", "cyan")] {
            let (mut s, layer) = levels_session(space);
            let before = adjustment(&s, layer).clone();
            let history = s.active().unwrap().history.entries();
            let mut file = json!({"photoCraftLevelsPreset": 1, "space": space, "levels": {(valid): {"gamma": 2}, (foreign): {"gamma": 3}}});
            let encode = |file: &serde_json::Value| photocraft_paint::tile::b64_encode(&serde_json::to_vec(file).unwrap());
            let err = s.execute(LOAD, json!({"data": encode(&file)})).unwrap_err().to_string();
            assert!(err.contains(foreign), "{err}");
            assert_eq!(adjustment(&s, layer), &before);
            assert_eq!(s.active().unwrap().history.entries(), history);

            file["levels"][foreign] = serde_json::Value::Null;
            s.execute(LOAD, json!({"data": encode(&file)})).unwrap();
            assert_ne!(adjustment(&s, layer), &before, "a null channel is omitted");
        }
    }

    #[test]
    fn presets_keep_adjacent_points_from_an_imported_psd() {
        let (mut s, layer) = levels_session("rgb");
        // Synthesize the stored record before export. The ordinary Levels command would widen this pair.
        s.edit("Levels fixture", |doc, _| {
            let LayerContent::Adjustment(Adjustment::Levels { master, per_channel, .. }) = &mut doc.layer_mut(layer).unwrap().content else {
                panic!("not Levels")
            };
            master.in_black = 100.0 / 255.0;
            master.in_white = 101.0 / 255.0;
            per_channel[0].in_black = 254.0 / 255.0;
            per_channel[0].in_white = 1.0;
            Ok(())
        })
        .unwrap();
        let bytes = photocraft_io::export(&s.active().unwrap().doc, "levels.psd", &Default::default()).unwrap().bytes;
        let doc = photocraft_io::import("levels.psd", &bytes).unwrap().document;
        let layer = doc.layers.iter().find(|layer| matches!(&layer.content, LayerContent::Adjustment(Adjustment::Levels { .. }))).unwrap().id;
        s.add_document(doc, None);
        s.execute("layer.select", json!({"layer": layer.0})).unwrap();
        let imported = adjustment(&s, layer).clone();
        let Adjustment::Levels { master, .. } = &imported else { panic!("not Levels") };
        assert_eq!((master.in_black, master.in_white), (100.0 / 255.0, 101.0 / 255.0));

        let preset = s.execute(SAVE, json!({"layer": layer.0})).unwrap();
        s.execute("layer.setAdjustment", json!({"layer": layer.0})).unwrap();
        assert_ne!(adjustment(&s, layer), &imported);
        s.execute(LOAD, json!({"layer": layer.0, "data": preset["data"]})).unwrap();
        assert_eq!(adjustment(&s, layer), &imported);
    }

    #[test]
    fn a_lab_preset_keeps_the_stored_master_record_of_an_imported_psd() {
        let (mut s, layer) = levels_session("lab");
        // A Lab block can hold a master record the Lab parameter shape has no key for.
        s.edit("Levels fixture", |doc, _| {
            let LayerContent::Adjustment(Adjustment::Levels { master, per_channel, .. }) = &mut doc.layer_mut(layer).unwrap().content else {
                panic!("not Levels")
            };
            master.in_black = 100.0 / 255.0;
            master.in_white = 101.0 / 255.0;
            per_channel[0].gamma = 1.5;
            Ok(())
        })
        .unwrap();
        let bytes = photocraft_io::export(&s.active().unwrap().doc, "levels.psd", &Default::default()).unwrap().bytes;
        let doc = photocraft_io::import("levels.psd", &bytes).unwrap().document;
        let layer = doc.layers.iter().find(|layer| matches!(&layer.content, LayerContent::Adjustment(Adjustment::Levels { .. }))).unwrap().id;
        s.add_document(doc, None);
        s.execute("layer.select", json!({"layer": layer.0})).unwrap();
        let imported = adjustment(&s, layer).clone();
        let Adjustment::Levels { master, space, .. } = &imported else { panic!("not Levels") };
        assert_eq!(*space, ToneSpace::Lab);
        assert_eq!((master.in_black, master.in_white), (100.0 / 255.0, 101.0 / 255.0));

        let preset = s.execute(SAVE, json!({"layer": layer.0})).unwrap();
        s.edit("Neutral master", |doc, _| {
            let LayerContent::Adjustment(Adjustment::Levels { master, .. }) = &mut doc.layer_mut(layer).unwrap().content else { panic!("not Levels") };
            *master = LevelsChannel::default();
            Ok(())
        })
        .unwrap();
        assert_ne!(adjustment(&s, layer), &imported);
        s.execute(LOAD, json!({"layer": layer.0, "data": preset["data"]})).unwrap();
        assert_eq!(adjustment(&s, layer), &imported);
    }

    #[test]
    fn a_master_record_is_read_only_from_a_lab_preset_and_must_name_a_setting() {
        let file = |space: &str, levels: serde_json::Value, master: serde_json::Value| {
            serde_json::to_vec(&json!({"photoCraftLevelsPreset": 1, "space": space, "levels": levels, "master": master})).unwrap()
        };
        let rgb = file("rgb", json!({"red": {"gamma": 2}}), json!({"inBlack": 100, "inWhite": 101}));
        assert!(from_bytes(&rgb, ColorMode::Rgb, ToneSpace::Rgb).is_err());
        for master in [json!({}), json!({"inBlakc": 100}), json!([1]), json!(5)] {
            let lab = file("lab", json!({"lightness": {"gamma": 2}}), master.clone());
            assert!(from_bytes(&lab, ColorMode::Lab, ToneSpace::Lab).is_err(), "{master} loaded");
        }
        let lab = file("lab", json!({"lightness": {"gamma": 2}}), json!({"inBlack": 100, "inWhite": 101}));
        let (_, loaded) = from_bytes(&lab, ColorMode::Lab, ToneSpace::Lab).unwrap();
        let Adjustment::Levels { master, .. } = loaded else { panic!("not Levels") };
        assert_eq!((master.in_black, master.in_white), (100.0 / 255.0, 101.0 / 255.0));
    }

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

    #[test]
    fn presets_preserve_stored_limits_and_refuse_values_beyond_them() {
        let file = |levels| serde_json::to_vec(&json!({"photoCraftLevelsPreset": 1, "space": "rgb", "levels": levels})).unwrap();
        let levels = file(json!({"inBlack": -255, "inWhite": 65535, "gamma": 655.35, "outWhite": 65535}));
        let (_, loaded) = from_bytes(&levels, ColorMode::Rgb, ToneSpace::Rgb).unwrap();
        let Adjustment::Levels { master, .. } = loaded else { panic!("not Levels") };
        assert_eq!((master.in_black, master.in_white, master.gamma, master.out_white), (-1.0, 257.0, 655.35, 257.0));
        for invalid in [json!({"inBlack": -256}), json!({"inWhite": 65536}), json!({"gamma": 655.36}), json!({"outWhite": 65536})] {
            assert!(from_bytes(&file(invalid), ColorMode::Rgb, ToneSpace::Rgb).is_err());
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

    fn measured_strips_session(mode: &str) -> Session {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 340, "height": 120, "mode": mode, "background": "transparent"})).unwrap();
        s.edit("strips", |doc, _| {
            let surf = doc.layers[0].surface_mut().unwrap();
            for i in 0..17 {
                let top = [60 + 6 * i, 50 + 5 * i, 30 + 4 * i];
                let bottom = if i == 8 { [130, 110, 100] } else { [70 + 5 * i; 3] };
                for (y, c) in [(0, top), (60, bottom)] {
                    let mut px = c.map(|v| v as f32 / 255.0).to_vec();
                    px.resize(surf.format().channels() - 1, 0.0);
                    px.push(1.0);
                    surf.fill_rect(photocraft_geom::Rect::new(i * 20, y, i * 20 + 20, y + 60), &px);
                }
            }
            Ok(())
        })
        .unwrap();
        s
    }

    #[test]
    fn levels_auto_supports_snap_neutral_midtones_and_defaults_off() {
        let mut s = measured_strips_session("rgb");
        s.execute("layer.newAdjustmentLayer.levels", json!({})).unwrap();
        let layer = s.active().unwrap().active_layer.unwrap();

        // Off by default: omitted, null, and false all give gamma 1.0.
        let reply = s.execute(super::AUTO, json!({"layer": layer.0, "algorithm": "perChannel"})).unwrap();
        assert_eq!(reply["snapNeutralMidtones"], json!(false));
        let default_adj = adjustment(&s, layer).clone();
        let Adjustment::Levels { per_channel, .. } = &default_adj else { panic!("not Levels") };
        assert_eq!(per_channel.each_ref().map(|c| c.gamma), [1.0; 3]);

        for snap in [json!(false), Value::Null] {
            let reply = s.execute(super::AUTO, json!({"layer": layer.0, "algorithm": "perChannel", "snapNeutralMidtones": snap})).unwrap();
            assert_eq!(reply["snapNeutralMidtones"], json!(false));
            assert_eq!(adjustment(&s, layer), &default_adj);
        }

        // Per Channel + Snap computes per-channel gammas and renders within 3 levels of the reference table.
        let reply = s.execute(super::AUTO, json!({"layer": layer.0, "algorithm": "perChannel", "snapNeutralMidtones": true})).unwrap();
        assert_eq!(reply["snapNeutralMidtones"], json!(true));
        let snapped = adjustment(&s, layer).clone();
        let Adjustment::Levels { per_channel, .. } = &snapped else { panic!("not Levels") };
        assert!(per_channel[0].gamma > 1.0 && per_channel[2].gamma < 1.0, "{per_channel:?}");
        let rendered = photocraft_compose::render(&s.active().unwrap().doc, s.active().unwrap().doc.bounds()).into_px();
        for (half, strip, want) in [(0, 8, [148, 103, 47]), (1, 4, [102, 103, 105]), (1, 12, [199, 204, 202])] {
            let x = (strip * 20 + 10) as usize;
            let y = (half * 60 + 30) as usize;
            let px = rendered[y * 340 + x];
            let got = [0, 1, 2].map(|c| (px[c] * 255.0).round() as i32);
            assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 3), "half {half}, strip {strip}: got {got:?}, want {want:?}");
        }

        // Enhance Monochromatic Contrast is unchanged by Snap Neutral Midtones.
        s.execute(super::AUTO, json!({"layer": layer.0, "algorithm": "monochromatic", "snapNeutralMidtones": false})).unwrap();
        let mono_off = adjustment(&s, layer).clone();
        for params in [
            json!({"layer": layer.0, "snapNeutralMidtones": true}),
            json!({"layer": layer.0, "algorithm": null, "snapNeutralMidtones": true}),
            json!({"layer": layer.0, "algorithm": "monochromatic", "snapNeutralMidtones": true}),
        ] {
            let reply = s.execute(super::AUTO, params).unwrap();
            assert_eq!(reply["algorithm"], "monochromatic");
            assert_eq!(reply["snapNeutralMidtones"], json!(false));
            assert_eq!(adjustment(&s, layer), &mono_off);
        }

        // Non-bool snapNeutralMidtones is refused without modifying the layer or history.
        let before = adjustment(&s, layer).clone();
        let states = s.active().unwrap().history.past_len();
        assert!(s.execute(super::AUTO, json!({"layer": layer.0, "snapNeutralMidtones": "yes"})).is_err());
        assert_eq!(adjustment(&s, layer), &before);
        assert_eq!(s.active().unwrap().history.past_len(), states);
    }

    #[test]
    fn image_auto_tone_supports_snap_neutral_midtones_for_per_channel_and_dark_light() {
        let strip_rgb = |s: &Session, half: i32, strip: i32| {
            let px = s.active().unwrap().doc.layers[0].surface().unwrap().pixel(strip * 20 + 10, half * 60 + 30);
            [0, 1, 2].map(|c| (px[c] * 255.0).round() as i32)
        };
        // Per Channel + Snap via image.autoTone.
        let mut s = measured_strips_session("rgb");
        s.execute("image.autoTone", json!({"algorithm": "perChannel", "snapNeutralMidtones": true})).unwrap();
        for (half, strip, want) in [(0, 8, [148, 103, 47]), (1, 4, [102, 103, 105]), (1, 12, [199, 204, 202])] {
            let got = strip_rgb(&s, half, strip);
            assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 3), "perChannel ({half},{strip}): got {got:?}, want {want:?}");
        }
        // Dark & Light + Snap via image.autoTone.
        let mut s = measured_strips_session("rgb");
        s.execute("image.autoTone", json!({"algorithm": "darkLight", "snapNeutralMidtones": true})).unwrap();
        let got = strip_rgb(&s, 1, 4);
        assert!(got.iter().zip([95, 98, 102]).all(|(g, w)| (g - w).abs() <= 3), "darkLight bottom 4: got {got:?}");

        // Invalid param and CMYK are refused without changing pixels.
        let mut cmyk = measured_strips_session("cmyk");
        let states = cmyk.active().unwrap().history.past_len();
        assert!(cmyk.execute("image.autoTone", json!({"snapNeutralMidtones": true})).is_err());
        assert!(cmyk.execute("image.autoTone", json!({"snapNeutralMidtones": 1})).is_err());
        assert_eq!(cmyk.active().unwrap().history.past_len(), states);
    }

    fn rgb_row_session(depth: u32, colors: &[[u8; 3]]) -> Session {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": colors.len(), "height": 1, "depth": depth, "mode": "rgb", "background": "transparent"})).unwrap();
        s.edit("pixels", |doc, _| {
            let pixels = colors.iter().flat_map(|rgb| rgb.map(|v| f32::from(v) / 255.0).into_iter().chain([1.0])).collect::<Vec<_>>();
            let bounds = doc.bounds();
            doc.layers[0].surface_mut().unwrap().write_region(bounds, &pixels);
            Ok(())
        })
        .unwrap();
        s
    }

    #[test]
    fn snap_neutral_midtones_matches_levels_curve_at_each_depth() {
        for depth in [8, 16, 32] {
            for (command, algorithm) in [("image.autoTone", "perChannel"), ("image.autoTone", "darkLight"), (super::AUTO, "perChannel")] {
                let mut s = rgb_row_session(depth, &[[125, 0, 0], [255, 255, 255], [130, 130, 130]]);
                if command == super::AUTO {
                    s.execute("layer.newAdjustmentLayer.levels", json!({})).unwrap();
                }
                s.execute(command, json!({"algorithm": algorithm, "snapNeutralMidtones": true})).unwrap();
                let doc = &s.active().unwrap().doc;
                let pixel = photocraft_compose::render(doc, doc.bounds()).into_px()[2];
                assert!(pixel[..3].iter().all(|v| (v * 255.0 - 90.0).abs() <= 1.1), "{command} {algorithm} at {depth} bits: {pixel:?}");
            }
        }
    }

    #[test]
    fn image_auto_tone_snap_preserves_flat_channel_endpoints() {
        let adjusted = |snap| {
            let mut s = rgb_row_session(8, &[[130, 0, 255], [130, 255, 0]]);
            s.execute("image.autoTone", json!({"snapNeutralMidtones": snap})).unwrap();
            let doc = &s.active().unwrap().doc;
            photocraft_compose::render(doc, doc.bounds()).into_px()
        };
        let without_snap = adjusted(false);
        assert!(without_snap.iter().all(|p| p[0] < 0.1), "{without_snap:?}");
        assert_eq!(adjusted(true), without_snap);
    }

    #[test]
    fn action_file_refuses_auto_tone_with_snap_neutral_midtones_and_accepts_false() {
        use crate::actions_cmds::{Action, ActionStep, ActionsExt};
        let mut s = crate::session();
        let steps = |p: serde_json::Value| vec![ActionStep::new("image.autoTone", p)];
        s.actions_mut().list.push(Action::new("SnapFalse", steps(json!({"snapNeutralMidtones": false})))).unwrap();
        s.actions_mut().list.push(Action::new("SnapNull", steps(json!({"snapNeutralMidtones": null})))).unwrap();
        s.actions_mut().list.push(Action::new("SnapTrue", steps(json!({"snapNeutralMidtones": true})))).unwrap();
        s.actions_mut().list.push(Action::new("SnapPerChannel", steps(json!({"algorithm": "perChannel", "snapNeutralMidtones": true})))).unwrap();
        s.execute("actions.save", json!({"action": "SnapFalse"})).unwrap();
        s.execute("actions.save", json!({"action": "SnapNull"})).unwrap();
        assert!(s.execute("actions.save", json!({"action": "SnapTrue"})).is_err());
        assert!(s.execute("actions.save", json!({"action": "SnapPerChannel"})).is_err());
    }
}
