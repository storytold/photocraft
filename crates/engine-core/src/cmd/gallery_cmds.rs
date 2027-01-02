//! Filter › Filter Gallery… (`filter.filterGallery`) and one command per gallery filter
//! (`filter.gallery.<key>`, not in menus).
//!
//! `filter.filterGallery {effects:[{filter, params, visible}]}` applies a stack of effect layers
//! in order (the gallery dialog's effect list, bottom to top). Like every filter it goes through
//! [`crate::filters::run_filter`]: selection, smart objects (recorded as a smart filter),
//! history, channels and `filter.lastFilter` all work. The foreground/background colours the
//! Sketch filters read are recorded as explicit params, so smart filters re-render identically.

use std::sync::Arc;

use photocraft_algo::{FilterParams, GalleryEffect, GalleryFilter, GalleryParamKind, TextureHeights};
use serde_json::{Map, Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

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
    if has_texture_file(filter) {
        e.texture_file = p.get(TEXTURE_FILE).and_then(Value::as_str).filter(|path| !path.is_empty()).map(str::to_owned);
    }
    e
}

/// The Filter Gallery command.
pub const GALLERY: &str = "filter.filterGallery";

/// The param naming a PSD file a filter with a Texture list uses in place of its built-in texture (#30066).
pub const TEXTURE_FILE: &str = "textureFile";
/// The longest `textureFile` path taken, in bytes.
const MAX_TEXTURE_PATH: usize = 4096;

/// Whether `filter` takes a texture file (Conté Crayon, Glass, Rough Pastels, Texturizer and Underpainting).
pub fn has_texture_file(filter: GalleryFilter) -> bool {
    filter.params_doc().contains("\"textureFile\":")
}

/// The file a stored `textureFile` names in the document saved at `document`, as a smart filter re-render of that
/// document finds it ([`crate::doc_path`]); `Err` says why it is not followed.
pub fn texture_in(path: &str, document: Option<&std::path::Path>) -> std::result::Result<String, String> {
    crate::doc_path::resolve_in(path, document)
        .map(|file| file.to_string_lossy().into_owned())
        .map_err(|why| crate::doc_path::refusal("the texture", path, why).to_string())
}

/// The heights of the texture `path` names in the document saved at `document` (its link path), as a gallery filter
/// with a Texture list uses them; `Err` says why the file cannot be used, naming it. Reads and decodes the whole file.
pub fn load_texture(path: &str, document: Option<&std::path::Path>) -> std::result::Result<Arc<TextureHeights>, String> {
    crate::filters_ext::texture_from_path(&texture_in(path, document)?).map_err(|e| e.to_string())
}

/// `Ok` when the texture `path` names in the document saved at `document` is there and its header is one a gallery
/// filter takes (PSD or PSB, RGB or Grayscale, at most 4096 x 4096); `Err` says why not. Reads only the header, so
/// the window can judge a file at once and leave the decoding to the preview.
pub fn check_texture(path: &str, document: Option<&std::path::Path>) -> std::result::Result<(), String> {
    crate::filters_ext::texture_header(&texture_in(path, document)?).map_err(|e| e.to_string())
}

/// Reads the texture files of `effects` for a preview of the document saved at `document`, with the path rules of its
/// re-render. An effect whose file cannot be read shows the built-in texture its list names, as a smart filter whose
/// file went missing renders.
pub fn with_textures(effects: &mut [GalleryEffect], document: Option<&std::path::Path>) {
    for e in effects {
        if let (Some(path), None) = (e.texture_file.as_deref(), &e.loaded_texture) {
            e.loaded_texture = load_texture(path, document).ok();
        }
    }
}

/// The texture files of the Filter Gallery smart filters of `doc` (its layers, not the contents of its smart objects)
/// that the document saved at `document` (the path it keeps) cannot use, as warnings for the open: those filters render
/// with the built-in texture their list names. With `probe` false (an automation gate is installed, which refuses
/// every texture file) no file is looked at and nothing is reported, so an open says nothing about files outside the
/// automation folders.
pub(crate) fn missing_textures(doc: &photocraft_doc::Document, document: Option<&std::path::Path>, probe: bool) -> Vec<String> {
    let mut out = Vec::new();
    if !probe {
        return out;
    }
    for (_, _, layer) in doc.walk() {
        let photocraft_doc::LayerContent::Smart(sm) = &layer.content else { continue };
        for f in &sm.smart_filters {
            for e in effects_of(&f.command, &f.params) {
                let Some(path) = e.texture_file else { continue };
                let usable = check_texture(&path, document).is_ok();
                let name = std::path::Path::new(&path).file_name().map_or_else(|| path.clone(), |n| n.to_string_lossy().into_owned());
                let warning = format!("Filter Gallery on layer \"{}\": the texture `{name}` was not found or cannot be used; the built-in texture is used", layer.name);
                if !usable && !out.contains(&warning) {
                    out.push(warning);
                }
            }
        }
    }
    out
}

/// [`missing_textures`] for a document a tool loaded from `document` without a session (the CLI's `convert`), where no
/// automation gate applies.
pub fn texture_warnings(doc: &photocraft_doc::Document, document: &std::path::Path) -> Vec<String> {
    missing_textures(doc, Some(document), true)
}

/// The length and modification time of each texture file `command` with `params` names, as a smart filter re-render
/// in the current document scope finds them ("-" for one it can't find), for the stage cache: an edited or removed file
/// renders again.
pub(crate) fn texture_stamps(command: &str, params: &Value) -> String {
    let mut out = String::new();
    for path in effects_of(command, params).into_iter().filter_map(|e| e.texture_file) {
        let meta = crate::doc_path::resolve(&path).ok().and_then(|file| std::fs::metadata(file).ok());
        match meta {
            Some(m) => out.push_str(&format!("{}|{:?};", m.len(), m.modified().ok())),
            None => out.push_str("-;"),
        }
    }
    out
}

/// The gallery effects a `filter.filterGallery` or `filter.gallery.<key>` call with `params` runs; none for another
/// command.
fn effects_of(command: &str, params: &Value) -> Vec<GalleryEffect> {
    match params_for(command, params) {
        Some(FilterParams::FilterGallery { effects }) => effects,
        _ => Vec::new(),
    }
}

/// Adds [`missing_textures`] of the document an open just opened (`result["document"]`) to the open's `warnings`,
/// resolved against the path the document keeps, as its re-renders are.
pub(crate) fn warn_missing_textures(s: &Session, result: &mut Value) {
    let Some(doc) = result.get("document").and_then(Value::as_u64).and_then(|i| s.documents().get(usize::try_from(i).ok()?)) else { return };
    let probe = s.authorize.is_none() && !crate::jobs::authorization_installed();
    let missing = missing_textures(&doc.doc, doc.link_path().map(std::path::Path::new), probe);
    if missing.is_empty() {
        return;
    }
    let Some(r) = result.as_object_mut() else { return };
    match r.get_mut("warnings").and_then(Value::as_array_mut) {
        Some(warnings) => warnings.extend(missing.into_iter().map(Value::String)),
        None => {
            r.insert("warnings".into(), json!(missing));
        }
    }
}

/// For a `filter.gallery.<key>` smart filter edit `new` (merged into `previous`): another `texture` without a
/// `textureFile` also clears the stored file, so the texture picked is the one that renders.
pub(crate) fn drop_replaced_texture(command: &str, previous: &Value, new: &mut Value) {
    let Some(f) = command.strip_prefix("filter.gallery.").and_then(GalleryFilter::from_key) else { return };
    if new.get(TEXTURE_FILE).is_some() || previous.get(TEXTURE_FILE).is_none() {
        return;
    }
    // The texture as the filter reads it, so a name sent for a stored index (or the default sent where none is stored)
    // is the same texture.
    let chosen = |p: &Value| effect_from_json(f, p, &Value::Null).choice("texture").to_owned();
    if let Some(texture) = new.get("texture").cloned()
        && chosen(&json!({"texture": texture})) != chosen(previous)
        && let Some(map) = new.as_object_mut()
    {
        map.insert(TEXTURE_FILE.into(), json!(""));
    }
}

/// Forgets the textures the gallery read (the window closed): the cache holds up to four decoded files.
pub fn forget_textures() {
    crate::filters_ext::forget_textures();
}

/// Refuses a Filter Gallery smart filter edit that names a texture file the filter did not use before and that cannot be
/// read. Files the filter already names are not read again here: an edit of another setting must not fail on them.
pub(crate) fn check_new_textures(command: &str, previous: &Value, new: &Value) -> Result<()> {
    let paths = |p: &Value| -> Vec<String> { effects_of(command, p).into_iter().filter_map(|e| e.texture_file).collect() };
    let before = paths(previous);
    for path in paths(new).iter().filter(|path| !before.contains(path)) {
        crate::filters_ext::texture_in_document(path)?;
    }
    Ok(())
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
    if has_texture_file(f)
        && let Some(v) = p.get(TEXTURE_FILE)
        && !v.as_str().is_some_and(|path| path.len() <= MAX_TEXTURE_PATH && !path.contains('\0'))
    {
        return Err(format!("`{TEXTURE_FILE}` must be the path of a PSD file (at most {MAX_TEXTURE_PATH} bytes)"));
    }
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
