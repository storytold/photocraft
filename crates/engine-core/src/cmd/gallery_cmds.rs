//! Filter › Filter Gallery… (`filter.filterGallery`) and one command per gallery filter
//! (`filter.gallery.<key>`, not in menus).
//!
//! `filter.filterGallery {effects:[{filter, params, visible}]}` applies a stack of effect layers
//! in order (the gallery dialog's effect list, bottom to top). Like every filter it goes through
//! [`crate::filters::run_filter`]: selection, smart objects (recorded as a smart filter),
//! history, channels and `filter.lastFilter` all work. The foreground/background colours the
//! Sketch filters read are recorded as explicit params, so smart filters re-render identically.

use photocraft_algo::{FilterParams, GalleryEffect, GalleryFilter, GalleryParamKind};
use serde_json::{Map, Value, json};

use crate::commands::CommandSpec;
use crate::filters_ext::DRAWN_SEED;
use crate::{EngineError, Result, Session};

/// The command that applies a whole stack.
pub(crate) const GALLERY: &str = "filter.filterGallery";

/// Whether `id` is the command of a single gallery filter that draws a new pattern on every run.
pub(crate) fn draws_new_pattern(id: &str) -> bool {
    id.strip_prefix("filter.gallery.").and_then(GalleryFilter::from_key).is_some_and(GalleryFilter::draws_new_pattern)
}

/// The settings of each effect in the stack `p` whose filter draws a new pattern.
fn random_effects(p: &mut Value) -> impl Iterator<Item = &mut serde_json::Map<String, Value>> {
    let effects = p.get_mut("effects").and_then(Value::as_array_mut).into_iter().flatten();
    effects.filter_map(|item| {
        let filter = item.get("filter").and_then(Value::as_str).and_then(GalleryFilter::from_key);
        filter.filter(|filter| filter.draws_new_pattern())?;
        let nested = item.get("params").is_some_and(Value::is_object);
        if nested { item["params"].as_object_mut() } else { item.as_object_mut() }
    })
}

/// The seed an effect names, else the one the gallery window drew for its preview, else 0.
fn effect_seed(p: &Value) -> u32 {
    match crate::filters_ext::seed(p) {
        0 => p.get(DRAWN_SEED).and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok()).unwrap_or(0),
        seed => seed,
    }
}

/// Gives each effect of the stack `p` that draws a new pattern and has no seed one of its own, so a smart filter keeps its
/// pattern.
pub(crate) fn resolve_seeds(p: &mut Value) {
    let fresh = crate::filters_ext::fresh_seed();
    for (k, params) in random_effects(p).enumerate() {
        let settings = Value::Object(std::mem::take(params));
        let seed = Some(effect_seed(&settings)).filter(|seed| *seed != 0).unwrap_or_else(|| fresh.wrapping_add(k as u32).max(1));
        if let Value::Object(settings) = settings {
            *params = settings;
        }
        params.remove(DRAWN_SEED);
        params.insert("seed".into(), json!(seed));
    }
}

/// Removes the seeds that the gallery window drew from the stack `p`, which is about to be journaled.
pub(crate) fn forget_drawn_seeds(p: &mut Value) {
    random_effects(p).for_each(|params| drop(params.remove(DRAWN_SEED)));
}

/// Straight RGBA colour from `[r, g, b(, a)]` (0–1) or `#rrggbb`.
fn colour(v: Option<&Value>) -> Option<[f32; 4]> {
    match v? {
        Value::Array(a) if a.len() >= 3 => {
            let c = |j: usize, d: f32| a.get(j).and_then(Value::as_f64).map_or(d, |v| v as f32);
            Some([c(0, 0.0), c(1, 0.0), c(2, 0.0), c(3, 1.0)])
        }
        Value::String(h) if h.len() == 7 && h.starts_with('#') => {
            let ch = |j: usize| h.get(j..j + 2).and_then(|s| u8::from_str_radix(s, 16).ok()).map_or(0.0, |v| v as f32 / 255.0);
            Some([ch(1), ch(3), ch(5), 1.0])
        }
        _ => None,
    }
}

/// One effect from its params object (`fallback` supplies colours not given per effect).
pub fn effect_from_json(filter: GalleryFilter, p: &Value, fallback: &Value) -> GalleryEffect {
    let mut e = GalleryEffect::new(filter);
    for prm in filter.params() {
        let Some(v) = p.get(prm.key) else { continue };
        match (&prm.kind, v) {
            (GalleryParamKind::Choice(_), Value::String(name)) => {
                e.set_choice(prm.key, name);
            }
            (_, Value::Bool(b)) => e.set(prm.key, *b as u8 as f32),
            (_, v) => {
                if let Some(n) = v.as_f64() {
                    e.set(prm.key, n as f32);
                }
            }
        }
    }
    let pick = |k: &str| colour(p.get(k)).or_else(|| colour(fallback.get(k)));
    if let Some(c) = pick("foreground") {
        e.foreground = c;
    }
    if let Some(c) = pick("background") {
        e.background = c;
    }
    if let Some(c) = pick("glowColor") {
        e.color = c;
    }
    if filter.draws_new_pattern() {
        e.seed = effect_seed(p);
    }
    e
}

/// The effect stack of a `filter.filterGallery` params object. Entries are
/// `{"filter": "<key>", "params": {...}, "visible": bool}` (params may also sit beside
/// `filter`); hidden entries are skipped.
pub fn effects_from_json(p: &Value) -> std::result::Result<Vec<GalleryEffect>, String> {
    let Some(list) = p.get("effects").and_then(Value::as_array) else { return Ok(Vec::new()) };
    if list.len() > 32 {
        return Err("too many effects in filterGallery stack (max 32)".into());
    }
    let mut out = Vec::new();
    for (k, item) in list.iter().enumerate() {
        if item.get("visible").and_then(Value::as_bool) == Some(false) {
            continue;
        }
        let key = item.get("filter").and_then(Value::as_str).ok_or_else(|| format!("effect {k}: missing `filter`"))?;
        let f = GalleryFilter::from_key(key).ok_or_else(|| format!("effect {k}: unknown gallery filter `{key}`"))?;
        let params = item.get("params").filter(|v| v.is_object()).unwrap_or(item);
        out.push(effect_from_json(f, params, p));
    }
    Ok(out)
}

/// Algorithm parameters for the ids this module owns.
pub fn params_for(id: &str, p: &Value) -> Option<FilterParams> {
    if id == "filter.filterGallery" {
        return Some(FilterParams::FilterGallery { effects: effects_from_json(p).unwrap_or_default() });
    }
    let f = id.strip_prefix("filter.gallery.").and_then(GalleryFilter::from_key)?;
    Some(FilterParams::FilterGallery { effects: vec![effect_from_json(f, p, &Value::Null)] })
}

/// An unknown choice name or a wrong-typed choice is a bad-params error, for one gallery filter
/// or each effect of a `filter.filterGallery` stack. Checked only for new invocations (via
/// `filters::validate_params`); stored smart filters keep decoding tolerantly.
pub(crate) fn validate_params(id: &str, p: &Value) -> Result<()> {
    let bad = |msg: String| EngineError::BadParams { cmd: id.into(), msg };
    if id == "filter.filterGallery" {
        for (k, item) in p.get("effects").and_then(Value::as_array).into_iter().flatten().enumerate() {
            let Some(f) = item.get("filter").and_then(Value::as_str).and_then(GalleryFilter::from_key) else { continue };
            let params = item.get("params").filter(|v| v.is_object()).unwrap_or(item);
            check_choices(f, params).map_err(|m| bad(format!("effect {k}: {m}")))?;
        }
        return Ok(());
    }
    match id.strip_prefix("filter.gallery.").and_then(GalleryFilter::from_key) {
        Some(f) => check_choices(f, p).map_err(bad),
        None => Ok(()),
    }
}

fn check_choices(f: GalleryFilter, p: &Value) -> std::result::Result<(), String> {
    for prm in f.params() {
        let (Some(v), GalleryParamKind::Choice(names)) = (p.get(prm.key), &prm.kind) else { continue };
        let ok = match v {
            Value::String(name) => names.iter().any(|n| n.eq_ignore_ascii_case(name)),
            // A choice index, clamped as the dialog stores it.
            Value::Number(_) => true,
            _ => false,
        };
        if !ok {
            return Err(format!("`{}` must be one of {}", prm.key, names.join("|")));
        }
    }
    Ok(())
}

/// Whether the command reads the foreground/background colours.
pub(crate) fn uses_colours(id: &str) -> bool {
    id == "filter.filterGallery" || id.strip_prefix("filter.gallery.").and_then(GalleryFilter::from_key).is_some_and(GalleryFilter::uses_colours)
}

/// The gallery catalogue for dialogs and agents: categories, filters and parameter notation.
pub fn catalogue() -> Value {
    let filters: Vec<Value> = GalleryFilter::ALL
        .iter()
        .map(|f| json!({"key": f.key(), "name": f.name(), "category": f.category(), "command": f.command_id(), "params": f.params_doc()}))
        .collect();
    json!({"categories": photocraft_algo::GALLERY_CATEGORIES, "filters": filters})
}

/// Whether the call only asks for the catalogue: it reads no pixels and edits nothing.
pub(crate) fn is_catalogue_query(id: &str, p: &Value) -> bool {
    id == "filter.filterGallery" && p.get("list").and_then(Value::as_bool) == Some(true)
}

/// Check a new gallery stack before the pixel-layer check can offer rasterization.
/// Individual effects and existing smart filters keep their own rendering paths.
pub(crate) fn mode_refusal(s: &Session, id: &str, p: &Value) -> Option<String> {
    use photocraft_color::{ColorMode, SampleType};

    if !matches!(id, "filter.filterGallery" | "filter.lastFilter") {
        return None;
    }
    let doc = &s.active()?.doc;
    let reason = match doc.mode {
        ColorMode::Cmyk | ColorMode::Lab | ColorMode::Multichannel => format!("not available in {} mode", doc.mode.short_name()),
        ColorMode::Rgb | ColorMode::Grayscale if doc.depth != SampleType::U8 => format!("not available in {}-bit documents", doc.depth.bits()),
        _ => return None,
    };
    if crate::channel_cmds::gray_target(p).is_some() || crate::color_channels::target(s, p).ok().flatten().is_some() {
        return None;
    }
    if id == "filter.lastFilter" && crate::filters::last_filter(s)?.0 != "filter.filterGallery" {
        return None;
    }
    Some(reason)
}

fn run_gallery(s: &mut Session, p: &Value) -> Result<Value> {
    if p.get("list").and_then(Value::as_bool) == Some(true) {
        return Ok(catalogue());
    }
    let effects = effects_from_json(p).map_err(EngineError::Other)?;
    if effects.is_empty() {
        return Err(EngineError::Other(
            "filter.filterGallery needs `effects`: [{\"filter\": \"<key>\", \"params\": {...}}] (pass {\"list\": true} for the catalogue)".into(),
        ));
    }
    // Normalize the recorded params (journal / smart filter) to the canonical form.
    let mut q: Map<String, Value> = p.as_object().cloned().unwrap_or_default();
    q.remove("list");
    crate::filters::run_filter(s, "filter.filterGallery", &Value::Object(q))
}

macro_rules! gallery_specs {
    ($($v:ident),* $(,)?) => {
        vec![$(
            CommandSpec {
                id: GalleryFilter::$v.command_id(),
                label: GalleryFilter::$v.name(),
                menu: &[],
                shortcut: None,
                params: GalleryFilter::$v.params_doc(),
                enabled: crate::filters::has_filterable_layer,
                run: |s, p| crate::filters::run_filter(s, GalleryFilter::$v.command_id(), p),
                journal: true,
            }
        ),*]
    };
}

/// The command specs.
pub fn specs() -> Vec<CommandSpec> {
    let mut v = vec![CommandSpec {
        id: "filter.filterGallery",
        label: "Filter Gallery…",
        menu: &["Filter"],
        shortcut: None,
        params: r##"{"effects":json,"foreground":json,"background":json,"list":bool}"##,
        enabled: crate::filters::has_filterable_layer,
        run: run_gallery,
        journal: true,
    }];
    v.extend(gallery_specs![
        ColoredPencil,
        Cutout,
        DryBrush,
        FilmGrain,
        Fresco,
        NeonGlow,
        PaintDaubs,
        PaletteKnife,
        PlasticWrap,
        PosterEdges,
        RoughPastels,
        SmudgeStick,
        Sponge,
        Underpainting,
        Watercolor,
        AccentedEdges,
        AngledStrokes,
        Crosshatch,
        DarkStrokes,
        InkOutlines,
        Spatter,
        SprayedStrokes,
        SumiE,
        DiffuseGlow,
        Glass,
        OceanRipple,
        BasRelief,
        ChalkCharcoal,
        Charcoal,
        Chrome,
        ConteCrayon,
        GraphicPen,
        HalftonePattern,
        NotePaper,
        Photocopy,
        Plaster,
        Reticulation,
        Stamp,
        TornEdges,
        WaterPaper,
        GlowingEdges,
        Craquelure,
        Grain,
        MosaicTiles,
        Patchwork,
        StainedGlass,
        Texturizer,
    ]);
    v
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod random_pattern_tests;
