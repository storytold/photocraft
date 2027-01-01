//! Image › Adjustments beyond the per-pixel adjustment-layer kinds:
//!
//! * parameter parsing for Selective Color and Color Lookup (both also adjustment layers; their
//!   commands are generated with the other kinds in `commands.rs`),
//! * the destructive-only adjustments: Shadows/Highlights, Replace Color, Match Color and HDR
//!   Toning (maths in `photocraft_algo::tone`).
//!
//! Destructive adjustments convert the target (layer pixels, or a targeted alpha channel /
//! Quick Mask) to straight RGBA, so every colour model and bit depth is handled, and blend the
//! result through the selection like the other Image › Adjustments commands.

use photocraft_algo::hdr::ToneMethod;
use photocraft_algo::tone::{self, HdrCurvePoint, HdrToning, MatchColor, ShadowsHighlights};
use photocraft_doc::adjust::{LutFormat, LutSource};
use photocraft_doc::{Adjustment, Document, Layer, LayerContent, Rect};
use photocraft_raster::{Surface, to_rgba};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

mod replace_color_range;
pub mod shadows_highlights_shh;

/// Built-in Color Lookup looks `(id, label)`.
pub use craft_cms::lutfile::BUILTIN as LOOKS;

/// Selective Color range keys in storage order.
pub const RANGES: [&str; 9] = ["reds", "yellows", "greens", "cyans", "blues", "magentas", "whites", "neutrals", "blacks"];

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

fn num(p: &Value, key: &str, default: f32) -> f32 {
    p.get(key).and_then(Value::as_f64).map_or(default, |v| v as f32)
}

/// `key`'s value; a null counts as missing (as in `adjust_params`).
fn given<'a>(p: &'a Value, key: &str) -> Option<&'a Value> {
    p.get(key).filter(|v| !v.is_null())
}

fn opt_str<'a>(cmd: &str, p: &'a Value, key: &str) -> Result<Option<&'a str>> {
    match given(p, key) {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(bad(cmd, format!("`{key}` must be a string"))),
    }
}

fn opt_bool(cmd: &str, p: &Value, key: &str) -> Result<Option<bool>> {
    match given(p, key) {
        None => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(bad(cmd, format!("`{key}` must be true or false"))),
    }
}

/// A whole percentage in -100..100: clamped, then rounded half away from zero, as the reference
/// holds only whole numbers (#26549); anything but a finite number is an error.
fn percent(cmd: &str, key: &str, v: &Value) -> Result<f32> {
    let x = v.as_f64().filter(|x| x.is_finite()).ok_or_else(|| bad(cmd, format!("`{key}` must be a number")))?;
    Ok(x.clamp(-100.0, 100.0).round() as f32)
}

/// Selective Color from params. Accepts per-range arrays (`"reds":[c,m,y,k]` in percent) and the
/// dialog's single-range form (`"colors":"reds","cyan":…,"magenta":…,"yellow":…,"black":…`);
/// `"method":"relative|absolute"`. Unspecified ranges keep `base`'s values; a key of the wrong
/// type is an error.
pub fn selective_from_params(p: &Value, base: Option<&Adjustment>) -> Result<Adjustment> {
    const CMD: &str = "selectiveColor";
    let (mut relative, mut adj) = match base {
        Some(Adjustment::SelectiveColor { relative, adjustments }) => (*relative, *adjustments),
        _ => (true, [[0.0; 4]; 9]),
    };
    match opt_str(CMD, p, "method")? {
        None => {}
        Some("relative") => relative = true,
        Some("absolute") => relative = false,
        Some(m) => return Err(bad(CMD, format!("`method` must be \"relative\" or \"absolute\", not `{m}`"))),
    }
    if let Some(b) = opt_bool(CMD, p, "relative")? {
        relative = b;
    }
    for (row, key) in adj.iter_mut().zip(RANGES) {
        let Some(v) = given(p, key) else { continue };
        let a = v.as_array().filter(|a| a.len() == 4).ok_or_else(|| bad(CMD, format!("`{key}` must be an array of 4 numbers [c, m, y, k]")))?;
        for (slot, x) in row.iter_mut().zip(a) {
            *slot = percent(CMD, key, x)?;
        }
    }
    if let Some(c) = opt_str(CMD, p, "colors")? {
        let Some((row, _)) = adj.iter_mut().zip(RANGES).find(|(_, r)| *r == c) else {
            return Err(bad(CMD, format!("unknown range `{c}` (ranges: {})", RANGES.join(", "))));
        };
        for (slot, key) in row.iter_mut().zip(["cyan", "magenta", "yellow", "black"]) {
            if let Some(v) = given(p, key) {
                *slot = percent(CMD, key, v)?;
            }
        }
    }
    Ok(Adjustment::SelectiveColor { relative, adjustments: adj })
}

/// Color Lookup from params: `"lut"` (a built-in look id or `"none"`), `"file"` (a .cube / .3dl /
/// .look path, native only) or `"data"` (file text, or base64 with `"dataEncoding":"base64"`).
/// `"lutFormat":"cube|3dl|look"` (`"auto"`: detect) can supply the format when the file name doesn't identify it.
/// `"interpolation":"trilinear|tetrahedral"`, `"dither":bool`. `"dataOrder":"rgb|bgr"` (default
/// `rgb`) and `"tableOrder":"rgb|bgr"` (default `bgr`, the standard layout) say how a 3D `.cube`
/// loaded in the same call is read (#14423); [`cube_in_order`] bakes them into the table. The
/// table is embedded in the layer, as Photoshop does. Unspecified fields keep `base`'s values; a
/// key of the wrong type is an error.
pub fn lookup_from_params(p: &Value, base: Option<&Adjustment>) -> Result<Adjustment> {
    const CMD: &str = "colorLookup";
    let (mut name, mut lut, mut size, mut tetrahedral, mut dither, mut source) = match base {
        Some(Adjustment::ColorLookup { name, lut, size, tetrahedral, dither, source }) => {
            (name.clone(), lut.clone(), *size, *tetrahedral, *dither, source.clone())
        }
        _ => (String::new(), None, 0, false, false, None),
    };
    let encoding = opt_str(CMD, p, "dataEncoding")?.unwrap_or("text");
    if !matches!(encoding, "text" | "base64") {
        return Err(bad(CMD, "`dataEncoding` must be \"text\" or \"base64\""));
    }
    let order = |key: &str| match opt_str(CMD, p, key)? {
        None => Ok(None),
        Some("rgb") => Ok(Some(false)),
        Some("bgr") => Ok(Some(true)),
        Some(o) => Err(bad(CMD, format!("`{key}` must be \"rgb\" or \"bgr\", not `{o}`"))),
    };
    // Data Order BGR reverses each table line; Table Order RGB (not the standard BGR) makes red the slowest index.
    let (data_order, table_order) = (order("dataOrder")?, order("tableOrder")?);
    let swap_out = data_order.unwrap_or(false);
    let swap_in = !table_order.unwrap_or(true);
    let format = match opt_str(CMD, p, "lutFormat")? {
        None | Some("auto") => None,
        Some("cube") => Some(craft_cms::lutfile::Format::Cube),
        Some("3dl") => Some(craft_cms::lutfile::Format::ThreeDl),
        Some("look") => Some(craft_cms::lutfile::Format::Look),
        Some(_) => return Err(bad(CMD, "`lutFormat` must be \"auto\", \"cube\", \"3dl\" or \"look\"")),
    };
    // The parsed table, its label and (for a file) the file as loaded, which a PSD save embeds.
    let mut loaded: Option<(craft_cms::lutfile::LutFile, String, Option<LutSource>)> = None;
    if let Some(id) = opt_str(CMD, p, "lut")? {
        if id == "none" || id.is_empty() {
            name.clear();
            lut = None;
            size = 0;
            source = None;
        } else {
            let f = craft_cms::lutfile::builtin(id).ok_or_else(|| bad(CMD, format!("unknown look `{id}` (built-ins: {})", builtin_ids())))?;
            let label = f.title.clone();
            loaded = Some((f, label, None));
        }
    }
    let file_name = opt_str(CMD, p, "fileName")?.filter(|s| !s.is_empty());
    if let Some(text) = opt_str(CMD, p, "data")?.filter(|s| !s.is_empty()) {
        let file_name = file_name.unwrap_or("lut.cube");
        let bytes = if encoding == "base64" {
            photocraft_paint::tile::b64_decode(text).ok_or_else(|| bad(CMD, "`data` is not valid base64"))?
        } else {
            text.as_bytes().to_vec()
        };
        let format = format.unwrap_or_else(|| craft_cms::lutfile::Format::detect(file_name, &bytes));
        let f = craft_cms::lutfile::parse_as(format, &bytes).map_err(|e| bad(CMD, e.0))?;
        loaded = Some((f, base_name(file_name), Some(lut_source(format, bytes))));
    }
    if let Some(path) = opt_str(CMD, p, "file")?.filter(|s| !s.is_empty()) {
        let bytes = read_file(path).ok_or_else(|| bad(CMD, format!("can't read {path}")))?;
        let format = format.unwrap_or_else(|| craft_cms::lutfile::Format::detect(path, &bytes));
        let f = craft_cms::lutfile::parse_as(format, &bytes).map_err(|e| bad(CMD, format!("{path}: {}", e.0)))?;
        loaded = Some((f, base_name(path), Some(lut_source(format, bytes))));
    }
    let fresh = loaded.is_some();
    if let Some((f, label, mut src)) = loaded {
        if !f.domain_is_default() {
            return Err(bad(
                CMD,
                format!(
                    "`{}` declares DOMAIN_MIN {:?} / DOMAIN_MAX {:?}: Color Lookup applies the plain 0..1 domain, so the look would shift; honouring a custom domain is not supported yet",
                    label, f.domain_min, f.domain_max
                ),
            ));
        }
        name = label;
        size = f.size as u32;
        let ordered = src.as_ref().is_some_and(|s| s.format == LutFormat::Cube && is_3d_cube(&s.bytes));
        lut = Some(std::sync::Arc::new(if ordered && (swap_in || swap_out) { cube_in_order(&f.data, f.size, swap_in, swap_out) } else { f.data }));
        if let Some(src) = src.as_mut().filter(|_| ordered) {
            (src.data_order_bgr, src.table_order_rgb) = (swap_out, swap_in);
        }
        source = src;
    }
    // An order given on its own re-reads the 3D `.cube` the layer keeps in the new orders (the Properties panel's Data
    // Order and Table Order); the one not given keeps the file's current order.
    if !fresh
        && (data_order.is_some() || table_order.is_some())
        && let Some(src) = source.as_mut().filter(|s| s.format == LutFormat::Cube && is_3d_cube(&s.bytes))
    {
        let f = craft_cms::lutfile::parse_as(craft_cms::lutfile::Format::Cube, &src.bytes).map_err(|e| bad(CMD, e.0))?;
        let swap_out = data_order.unwrap_or(src.data_order_bgr);
        let swap_in = table_order.map_or(src.table_order_rgb, |bgr| !bgr);
        lut = Some(std::sync::Arc::new(if swap_in || swap_out { cube_in_order(&f.data, f.size, swap_in, swap_out) } else { f.data }));
        (src.data_order_bgr, src.table_order_rgb) = (swap_out, swap_in);
    }
    match opt_str(CMD, p, "interpolation")? {
        None => {}
        Some("trilinear") => tetrahedral = false,
        Some("tetrahedral") => tetrahedral = true,
        Some(i) => return Err(bad(CMD, format!("`interpolation` must be \"trilinear\" or \"tetrahedral\", not `{i}`"))),
    }
    if let Some(b) = opt_bool(CMD, p, "tetrahedral")? {
        tetrahedral = b;
    }
    if let Some(b) = opt_bool(CMD, p, "dither")? {
        dither = b;
    }
    Ok(Adjustment::ColorLookup { name, lut, size, tetrahedral, dither, source })
}

/// Reads one UTF-16 code unit from its two bytes, little- or big-endian.
type Utf16Unit = fn([u8; 2]) -> u16;

/// Whether a `.cube` file's text declares a 3D table (`LUT_3D_SIZE`, which wins over `LUT_1D_SIZE` as in the
/// parser). Data Order and Table Order were measured on 3D tables only; a 1D `.cube` keeps its result.
///
/// The text is decoded as it is read and nothing of it is copied: the Properties panel asks on every draw. The scan
/// stops at the `LUT_3D_SIZE` line, which a file normally names before its rows; like the parser, it still finds one
/// that comes after them.
pub fn is_3d_cube(bytes: &[u8]) -> bool {
    let (body, wide): (&[u8], Option<Utf16Unit>) = match bytes {
        [0xFF, 0xFE, rest @ ..] => (rest, Some(u16::from_le_bytes)),
        [0xFE, 0xFF, rest @ ..] => (rest, Some(u16::from_be_bytes)),
        [0xEF, 0xBB, 0xBF, rest @ ..] => (rest, None),
        _ => (bytes, None),
    };
    let chars: Box<dyn Iterator<Item = char>> = match wide {
        Some(from) => Box::new(char::decode_utf16(body.as_chunks::<2>().0.iter().map(move |&c| from(c))).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))),
        None => Box::new(body.iter().map(|&b| if b.is_ascii() { char::from(b) } else { char::REPLACEMENT_CHARACTER })),
    };
    let mut line = String::new();
    for c in chars.chain(std::iter::once('\n')) {
        if c != '\n' && c != '\r' {
            line.push(c);
            continue;
        }
        let first = line.split('#').next().unwrap_or("").split_whitespace().next().unwrap_or("");
        if first == "LUT_3D_SIZE" {
            return true;
        }
        line.clear();
    }
    false
}

/// A standard `n`³ table (red index fastest, lines R G B) re-read in the reference application's other orders:
/// `swap_in` (Table Order RGB) reads the file with the red index slowest, `swap_out` (Data Order BGR) reads each
/// line as B G R. Both are red/blue swaps, of the input axes and of the outputs. The same rule PR #9218 applies to a
/// PSD's stored `tableOrder` / `dataOrder`. A short table reads its missing nodes as black (the parser has
/// already checked the length).
fn cube_in_order(data: &[f32], n: usize, swap_in: bool, swap_out: bool) -> Vec<f32> {
    let mut out = Vec::with_capacity(data.len());
    for b in 0..n {
        for g in 0..n {
            for r in 0..n {
                let node = if swap_in { (r * n + g) * n + b } else { (b * n + g) * n + r };
                let mut c: [f32; 3] = node.checked_mul(3).and_then(|at| data.get(at..at + 3)).and_then(|s| s.try_into().ok()).unwrap_or_default();
                if swap_out {
                    c.reverse();
                }
                out.extend(c);
            }
        }
    }
    out
}

/// A Color Lookup smart filter's `recorded` params with the interpolation and dither it renders with written out:
/// a key it never recorded runs as trilinear without dither (`lookup_from_params` with no base), and the legacy
/// `tetrahedral` flag, which wins over `interpolation`, becomes `interpolation`. Its editor opens on these rather than
/// on Image › Adjustments' tetrahedral-and-dither defaults, so OK without an edit keeps the filter's look (#14419).
/// Params `lookup_from_params` would refuse come back unchanged.
pub fn lookup_filter_params(recorded: &serde_json::Map<String, Value>) -> serde_json::Map<String, Value> {
    const CMD: &str = "colorLookup";
    let p = Value::Object(recorded.clone());
    let (Ok(flag), Ok(named), Ok(dither)) = (opt_bool(CMD, &p, "tetrahedral"), opt_str(CMD, &p, "interpolation"), opt_bool(CMD, &p, "dither")) else {
        return recorded.clone();
    };
    // `lookup_from_params` refuses an unknown name even when the flag overrides it, so check the name first.
    let tetrahedral = match named {
        None | Some("trilinear" | "tetrahedral") => flag.unwrap_or(named == Some("tetrahedral")),
        Some(_) => return recorded.clone(),
    };
    let mut out = recorded.clone();
    out.remove("tetrahedral");
    out.insert("interpolation".into(), json!(if tetrahedral { "tetrahedral" } else { "trilinear" }));
    out.insert("dither".into(), json!(dither.unwrap_or(false)));
    out
}

/// A loaded LUT file, tagged with the format [`craft_cms::lutfile::parse`] read it as.
fn lut_source(format: craft_cms::lutfile::Format, bytes: Vec<u8>) -> LutSource {
    let format = match format {
        craft_cms::lutfile::Format::Cube => LutFormat::Cube,
        craft_cms::lutfile::Format::ThreeDl => LutFormat::ThreeDl,
        craft_cms::lutfile::Format::Look => LutFormat::Look,
    };
    // Read in the default orders; a `.cube` read in others says so where it is loaded.
    LutSource { format, bytes: std::sync::Arc::new(bytes), data_order_bgr: false, table_order_rgb: false }
}

fn builtin_ids() -> String {
    craft_cms::lutfile::BUILTIN.iter().map(|b| b.0).collect::<Vec<_>>().join(", ")
}

fn base_name(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_string()
}

/// Most LUT files [`folder_luts`] lists.
const MAX_FOLDER_LUTS: usize = 500;
/// Largest LUT file [`folder_luts`] lists: a 129³ `.cube` (the parser's largest) is about 60 MB.
const MAX_FOLDER_LUT_BYTES: u64 = 64 << 20;

/// The `.cube`, `.3dl` and `.look` files directly in `dir`, as (file name, path) sorted by name,
/// for Color Lookup's dropdown (Preferences › File Handling › LUT Folder, #6558). An empty,
/// missing or unreadable folder lists nothing; hidden files, subfolders and files too large to be
/// a LUT are skipped. A symlink to a LUT file is listed, as a studio's shared library often is.
/// Contents are only parsed when one is picked, which reports a malformed file.
#[cfg(not(target_arch = "wasm32"))]
pub fn folder_luts(dir: &str) -> Vec<(String, String)> {
    let dir = dir.trim();
    let Some(entries) = (!dir.is_empty()).then(|| std::fs::read_dir(dir).ok()).flatten() else { return Vec::new() };
    let mut out: Vec<(String, String)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
            if name.starts_with('.') || !matches!(ext.as_str(), "cube" | "3dl" | "look") {
                return None;
            }
            let path = e.path();
            let meta = std::fs::metadata(&path).ok()?;
            (meta.is_file() && meta.len() <= MAX_FOLDER_LUT_BYTES).then_some((name, path.to_str()?.to_string()))
        })
        .collect();
    out.sort_by_key(|(name, _)| name.to_lowercase());
    out.truncate(MAX_FOLDER_LUTS);
    out
}

/// No file system on the web: a LUT folder lists nothing there.
#[cfg(target_arch = "wasm32")]
pub fn folder_luts(_: &str) -> Vec<(String, String)> {
    Vec::new()
}

#[cfg(not(target_arch = "wasm32"))]
fn read_file(path: &str) -> Option<Vec<u8>> {
    crate::allocation::read_file_within(path, MAX_FOLDER_LUT_BYTES).ok()
}
#[cfg(target_arch = "wasm32")]
fn read_file(_: &str) -> Option<Vec<u8>> {
    None
}

/// `layer.setAdjustment` for the kinds edited one range / option at a time: params merge into the
/// current values; a call with no parameters resets to defaults.
pub fn update_adjustment(existing: &Adjustment, p: &Value) -> Option<Result<Adjustment>> {
    let empty = p.as_object().is_none_or(|o| o.keys().all(|k| matches!(k.as_str(), "layer" | "coalesce" | "__kind")));
    match existing {
        Adjustment::SelectiveColor { .. } => Some(selective_from_params(p, (!empty).then_some(existing))),
        Adjustment::ColorLookup { .. } => Some(lookup_from_params(p, (!empty).then_some(existing))),
        _ => None,
    }
}

// ---------- destructive helpers ----------

/// Runs `f` on the target surface's content as straight RGBA (`w × h` = content bounds), blending
/// the result through the selection. Refused before reading when the dense buffers over the
/// content bounds (which span the gaps between distant tiles) would pass the working budget.
fn process_surface(surf: &mut Surface, selection: Option<&Surface>, f: &mut dyn FnMut(&mut Vec<[f32; 4]>, Rect)) -> Result<()> {
    process_surface_in(surf, surf.content_bounds(), selection, f)
}

/// Runs `f` on `r` of `surf` as straight RGBA, blending the result through `selection`.
fn process_surface_in(surf: &mut Surface, r: Rect, selection: Option<&Surface>, f: &mut dyn FnMut(&mut Vec<[f32; 4]>, Rect)) -> Result<()> {
    if r.is_empty() {
        return Ok(());
    }
    let fmt = surf.format();
    let n = fmt.channels();
    // The native read and the blended output (`n` f32 each), and the edited and original RGBA.
    crate::allocation::check_dense(r, (n as u64).saturating_mul(8).saturating_add(32), "this adjustment")?;
    let raw = surf.read_region(r);
    let mut px: Vec<[f32; 4]> = raw.chunks_exact(n).map(|q| to_rgba(&fmt, q)).collect();
    let orig = px.clone();
    f(&mut px, r);
    surf.write_region(r, &crate::pixels::mix_through_selection(&fmt, r, &orig, &px, selection));
    Ok(())
}

/// One history step running `f` on the active pixel layer (or targeted channel or layer mask).
fn rgba_edit(s: &mut Session, label: &str, p: &Value, f: impl FnMut(&mut Vec<[f32; 4]>, Rect) + Send + 'static) -> Result<Value> {
    rgba_edit_in(s, label, p, true, f)
}

/// [`rgba_edit`], with `in_selection` false changing the whole pixel layer whatever the selection
/// (Match Color's Ignore Selection when Applying Adjustment, #25767). A targeted colour channel,
/// saved channel or layer mask still goes through the selection.
fn rgba_edit_in(s: &mut Session, label: &str, p: &Value, in_selection: bool, mut f: impl FnMut(&mut Vec<[f32; 4]>, Rect) + Send + 'static) -> Result<Value> {
    let id = if p.get("layer").is_some() { Some(crate::commands::layer_param(s, p)?) } else { crate::commands::layer_param(s, p).ok() };
    if crate::channel_cmds::target_of(p) != crate::channel_cmds::Target::Pixels {
        let p = p.clone();
        let edit = move |doc: &mut Document, _: &mut Option<photocraft_doc::LayerId>, _: &crate::jobs::JobCtx| {
            let sel = doc.selection.clone();
            if let Some(surf) = crate::channel_cmds::channel_surface_for_filter(doc, id, &p)? {
                process_surface(surf, sel.as_ref(), &mut f)?;
                surf.prune();
            }
            Ok(())
        };
        return crate::jobs::edit_job(s, label, edit, |()| Value::Null);
    }
    let id = id.ok_or_else(|| EngineError::Other("no active layer".into()))?;
    // A colour channel resolves to the pixel target but only that channel may change: its unselected values stay.
    let keep_selection = in_selection || crate::color_channels::target(s, p)?.is_some();
    let edit = move |doc: &mut Document, _: &mut Option<photocraft_doc::LayerId>, _: &crate::jobs::JobCtx| {
        let sel = doc.selection.clone().filter(|_| keep_selection);
        let surf = crate::commands::paint_surface(doc, id, &Value::Null)?;
        process_surface(surf, sel.as_ref(), &mut f)
    };
    crate::jobs::edit_job(s, label, edit, |()| Value::Null)
}

/// Replace Color's destructive edit step: extends composite opaque-default raster layers over the
/// canvas so an untouched tile-free Background or alpha-less surface matches [`has_visible_pixels`]
/// instead of recording a no-op, while delegating non-pixel and single-colour-channel targets to
/// [`rgba_edit`] unchanged.
fn replace_color_rgba_edit(s: &mut Session, p: &Value, mut f: impl FnMut(&mut Vec<[f32; 4]>, Rect) + Send + 'static) -> Result<Value> {
    if crate::channel_cmds::target_of(p) != crate::channel_cmds::Target::Pixels || is_single_color_channel_target(s, p) {
        return rgba_edit(s, "Replace Color", p, f);
    }
    let id = if p.get("layer").is_some() { Some(crate::commands::layer_param(s, p)?) } else { crate::commands::layer_param(s, p).ok() };
    let id = id.ok_or_else(|| EngineError::Other("no active layer".into()))?;
    let edit = move |doc: &mut Document, _: &mut Option<photocraft_doc::LayerId>, _: &crate::jobs::JobCtx| {
        let canvas = doc.bounds();
        let sel = doc.selection.clone();
        let surf = crate::commands::paint_surface(doc, id, &Value::Null)?;
        let fmt = surf.format();
        let r = if !fmt.alpha || surf.default_pixel().last().is_some_and(|a| *a > 0.0) { surf.content_bounds().union(&canvas) } else { surf.content_bounds() };
        process_surface_in(surf, r, sel.as_ref(), &mut f)
    };
    crate::jobs::edit_job(s, "Replace Color", edit, |()| Value::Null)
}

fn has_pixels(s: &Session) -> std::result::Result<(), String> {
    if crate::channel_cmds::edits_channel(s) {
        return Ok(());
    }
    if let Some(why) = crate::ink_background_refusal(s) {
        return Err(why.into());
    }
    let d = s.active().ok_or("no document open")?;
    let l = d.active_layer.and_then(|id| d.doc.layer(id)).ok_or("no active layer")?;
    if matches!(l.content, LayerContent::Raster(_)) {
        Ok(())
    } else {
        Err(format!("active layer is {} {} layer, not a pixel layer", l.content.article(), l.content.kind_name()))
    }
}

/// Image › Adjustments targets: a pixel layer, a smart object (the adjustment is recorded as a
/// smart filter, as in Photoshop), or a targeted alpha channel / Quick Mask.
pub(crate) fn has_adjustable(s: &Session) -> std::result::Result<(), String> {
    adjustable_layer_ok(s, None)
}

/// Image > Adjustments > Black & White's id.
pub(crate) const BLACK_WHITE_ID: &str = "image.adjustments.blackWhite";
/// Why Black & White cannot adjust this target.
pub(crate) const BLACK_WHITE_UNAVAILABLE: &str = "Black & White is unavailable for this target.";
/// Why an empty RGB pixel layer cannot be adjusted.
pub(crate) const BLACK_WHITE_EMPTY: &str = "Black & White requires nonempty layer pixels.";

/// Black & White's precondition with no params: the Channels panel's target, as
/// [`black_white_enabled_with`] checks it, else [`has_adjustable`].
pub(crate) fn black_white_enabled(s: &Session) -> std::result::Result<(), String> {
    let p = crate::channel_cmds::inject_target(s, BLACK_WHITE_ID, Value::Null);
    black_white_enabled_with(s, &p).unwrap_or_else(|| has_adjustable(s))
}

/// Black & White's precondition for a call with `p`, its target filled in from the Channels panel
/// (#14401): measured unsupported image modes and hidden RGB pixel layers (the active one or
/// the one `"layer"` names) are refused; other layer checks remain [`has_adjustable`]'s. An alpha
/// channel or Quick Mask target and the modes not measured (Bitmap, Duotone, Multichannel) keep
/// [`has_adjustable`]; `None` for a layer mask or a filter mask, which keep their own checks.
pub(crate) fn black_white_enabled_with(s: &Session, p: &Value) -> Option<std::result::Result<(), String>> {
    use crate::channel_cmds::Target;
    use photocraft_color::ColorMode;
    match crate::channel_cmds::target_of(p) {
        Target::Mask | Target::FilterMask => None,
        Target::Alpha(_) | Target::QuickMask => Some(has_adjustable(s)),
        Target::Pixels => {
            let d = s.active()?;
            Some(match d.doc.mode {
                ColorMode::Grayscale | ColorMode::Cmyk | ColorMode::Lab | ColorMode::Indexed => Err(BLACK_WHITE_UNAVAILABLE.into()),
                // Not measured, so a hidden layer there is not refused either.
                ColorMode::Bitmap | ColorMode::Duotone | ColorMode::Multichannel => has_adjustable(s),
                ColorMode::Rgb => {
                    let layer = crate::commands::layer_param(s, p).ok();
                    let hidden = layer.and_then(|id| d.doc.layer(id)).is_some_and(|l| !l.visible && matches!(l.content, LayerContent::Raster(_)));
                    if hidden { Err(BLACK_WHITE_UNAVAILABLE.into()) } else { adjustable_layer_ok(s, layer) }
                }
            })
        }
    }
}

/// Refuse Black & White before any edit for an unavailable target or an empty RGB pixel layer.
/// Unmeasured modes and non-pixel targets retain their current application path.
pub(crate) fn black_white_refusal(s: &Session, p: &Value) -> Result<()> {
    if let Some(Err(why)) = black_white_enabled_with(s, p) {
        return Err(EngineError::Disabled(BLACK_WHITE_ID.into(), why));
    }
    let d = s.active().ok_or(EngineError::NoDocument)?;
    if d.doc.mode != photocraft_color::ColorMode::Rgb || crate::channel_cmds::target_of(p) != crate::channel_cmds::Target::Pixels {
        return Ok(());
    }
    let id = crate::commands::layer_param(s, p)?;
    let layer = d.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    if let LayerContent::Raster(surface) = &layer.content
        // Without alpha, even a zero-valued tileless default is opaque image content.
        && surface.format().alpha
        && !has_visible_pixels(surface, d.doc.bounds())?
    {
        return Err(EngineError::Other(BLACK_WHITE_EMPTY.into()));
    }
    Ok(())
}

/// The layer-content half of [`has_adjustable`] for one layer: `None` is the active layer (what
/// the menu and every other Image > Adjustments command checks), an id is the layer a step's
/// params resolve to. A command that edits a layer it names must be checked on that layer: the
/// active layer can be a group or an adjustment layer, which is never adjustable (#14429).
fn adjustable_layer_ok(s: &Session, layer: Option<photocraft_doc::LayerId>) -> std::result::Result<(), String> {
    if crate::channel_cmds::edits_channel(s) {
        return Ok(());
    }
    if let Some(why) = crate::ink_background_refusal(s) {
        return Err(why.into());
    }
    let d = s.active().ok_or("no document open")?;
    let l = layer.or(d.active_layer).and_then(|id| d.doc.layer(id)).ok_or("no active layer")?;
    match &l.content {
        LayerContent::Raster(_) => Ok(()),
        LayerContent::Smart(sm) if sm.cache.is_some() => Ok(()),
        // "active layer" in the text, as every Image > Adjustments check says it.
        other => Err(format!("active layer is {} {} layer, not a pixel layer", other.article(), other.kind_name())),
    }
}

/// Image › Adjustments › Exposure: [`has_adjustable`], refused in the CMYK, Lab, Indexed Color and
/// Multichannel documents measured in #14630 (`Session::precondition` refuses Bitmap for every
/// adjustment but Invert). The mode check also covers alpha and Quick Mask targets. Duotone keeps
/// its existing behavior. Through `Session::precondition`, a targeted layer mask or filter mask
/// never reaches this function: [`mask_target_enabled`](crate::channel_cmds::mask_target_enabled)
/// answers for it first, with the mask's own precondition, so the CMYK, Lab, Indexed Color and
/// Multichannel refusal above does not apply to masks (the Bitmap refusal, which runs earlier in
/// `Session::precondition`, still does). Callers that call this function directly skip that
/// mask routing.
pub(crate) fn exposure_enabled(s: &Session) -> std::result::Result<(), String> {
    exposure_mode_refusal(s)?;
    if crate::channel_cmds::edits_channel(s) {
        return Ok(());
    }
    has_adjustable(s)
}

/// The engine's refusal of Exposure in a document mode it does not take, `{mode}` being the mode's English name. Scripts
/// and automation keep this text; the app shows it in the interface language ([`exposure_mode_refusal_parts`]).
pub const EXPOSURE_MODE_REFUSAL: &str = "Exposure needs an RGB or Grayscale document (this one is {mode})";

/// Splits `error` into what comes before the refusal and the mode it names, when it is [`EXPOSURE_MODE_REFUSAL`]
/// alone or the end of a longer message after a `: ` (a refused command, a failed action step, a batch's first
/// failure). `None` for any other text.
pub fn exposure_mode_refusal_parts(error: &str) -> Option<(&str, &str)> {
    let (head, tail) = EXPOSURE_MODE_REFUSAL.split_once("{mode}")?;
    let (before, after) = error.rsplit_once(head)?;
    (before.is_empty() || before.ends_with(": ")).then_some(())?;
    Some((before, after.strip_suffix(tail)?))
}

/// The document-mode refusal of Exposure, independent of what the Channels panel targets.
pub(crate) fn exposure_mode_refusal(s: &Session) -> std::result::Result<(), String> {
    use photocraft_color::ColorMode;
    let d = s.active().ok_or("no document open")?;
    let mode = match d.doc.mode {
        ColorMode::Cmyk => Some("CMYK Color"),
        ColorMode::Lab => Some("Lab Color"),
        ColorMode::Indexed => Some("Indexed Color"),
        ColorMode::Multichannel => Some("Multichannel"),
        _ => None,
    };
    if let Some(m) = mode {
        return Err(EXPOSURE_MODE_REFUSAL.replace("{mode}", m));
    }
    Ok(())
}

pub(crate) const PHOTO_FILTER_ID: &str = "image.adjustments.photoFilter";

pub(crate) fn photo_filter_enabled(s: &Session) -> std::result::Result<(), String> {
    let p = crate::channel_cmds::inject_target(s, PHOTO_FILTER_ID, Value::Null);
    photo_filter_enabled_with(s, &p).unwrap_or_else(|| has_adjustable(s))
}

/// Photo Filter checks the layer named by the call even when another layer is active (#25861).
/// The Grayscale refusal applies at 8 and 16 bits per channel.
/// The shared filter-mask check still decides whether a smart object's filter mask is editable.
pub(crate) fn photo_filter_enabled_with(s: &Session, p: &Value) -> Option<std::result::Result<(), String>> {
    use crate::channel_cmds::Target;
    use photocraft_color::{ColorMode, SampleType};
    const UNAVAILABLE: &str = "The command \"Photo Filter\" is not currently available.";
    let d = s.active()?;
    if matches!(
        (d.doc.mode, d.doc.depth),
        (ColorMode::Grayscale, SampleType::U8 | SampleType::U16) | (ColorMode::Indexed | ColorMode::Multichannel | ColorMode::Bitmap, _)
    ) {
        return Some(Err(UNAVAILABLE.into()));
    }
    match crate::channel_cmds::target_of(p) {
        Target::Mask => Some(Err(UNAVAILABLE.into())),
        Target::FilterMask => None,
        Target::Alpha(_) | Target::QuickMask => Some(has_adjustable(s)),
        Target::Pixels => {
            let layer = crate::commands::layer_param(s, p).ok();
            if d.selected_layers().len() > 1
                || layer.and_then(|id| d.doc.layer(id)).is_some_and(|l| {
                    let locks = d.doc.effective_locks(l.id);
                    locks.pixels || locks.all || (!l.visible && matches!(l.content, LayerContent::Raster(_)))
                })
            {
                return Some(Err(UNAVAILABLE.into()));
            }
            Some(adjustable_layer_ok(s, layer))
        }
    }
}

/// Check for visible pixels only when applying, so opening a menu never scans a layer.
pub(crate) fn photo_filter_empty_refusal(s: &Session, p: &Value) -> Result<()> {
    if crate::channel_cmds::target_of(p) != crate::channel_cmds::Target::Pixels {
        return Ok(());
    }
    let id = crate::commands::layer_param(s, p)?;
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let layer = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    if let LayerContent::Raster(surface) = &layer.content
        && !has_visible_pixels_in(surface, doc.bounds(), true)?
    {
        return Err(EngineError::Other("Could not complete the Photo Filter command because the active layer is empty.".into()));
    }
    Ok(())
}

/// Image › Adjustments › Hue/Saturation's id.
pub(crate) const HUE_SATURATION_ID: &str = "image.adjustments.hueSaturation";
/// The reference application's alert for Hue/Saturation on a document or target it refuses.
pub(crate) const HUE_SATURATION_UNAVAILABLE: &str = "The command \"Hue/Saturation\" is not currently available.";
/// The reference application's alert for Hue/Saturation on an empty pixel layer.
pub(crate) const HUE_SATURATION_EMPTY: &str = "Could not complete the Hue/Saturation command because the active layer is empty.";

/// Image › Adjustments › Replace Color's id.
pub(crate) const REPLACE_COLOR_ID: &str = "image.adjustments.replaceColor";
/// The reference application's alert for Replace Color on a document or target it refuses.
pub(crate) const REPLACE_COLOR_UNAVAILABLE: &str = "The command \"Replace Color\" is not currently available.";
/// The reference application's alert for Replace Color on an empty pixel layer.
pub(crate) const REPLACE_COLOR_EMPTY: &str = "Could not complete the Replace Color command because the active layer is empty.";

/// Replace Color's precondition with no params: the Channels panel's target, as
/// [`replace_color_enabled_with`] checks it, else [`has_adjustable`].
pub(crate) fn replace_color_enabled(s: &Session) -> std::result::Result<(), String> {
    let p = crate::channel_cmds::inject_target(s, REPLACE_COLOR_ID, Value::Null);
    replace_color_enabled_with(s, &p).unwrap_or_else(|| has_adjustable(s))
}

/// Whether `p` (or the Channels panel when `p` omits `"target"`) targets a single colour channel.
fn is_single_color_channel_target(s: &Session, p: &Value) -> bool {
    matches!(crate::color_channels::target(s, p), Ok(Some(c)) if c.len() == 1)
}

/// Replace Color's precondition for a call with `p`, its target filled in from the Channels panel,
/// as the reference application has it (#26054): greyed in an RGB 32-bit document, on a hidden
/// pixel layer (the active one or the one `"layer"` names) and with several layers selected;
/// otherwise [`has_adjustable`]'s (which already refuses type layers, groups and locked pixels,
/// and the session refuses Bitmap). An alpha channel, Quick Mask or single colour channel target
/// keeps [`has_adjustable`] alone; `None` for a layer mask or a smart object's filter mask, which
/// keep today's check. A layer inside a hidden group, a hidden smart object, 32-bit Grayscale/Lab,
/// an adjustment layer and a single colour channel keep today's behaviour (not measured).
pub(crate) fn replace_color_enabled_with(s: &Session, p: &Value) -> Option<std::result::Result<(), String>> {
    use crate::channel_cmds::Target;
    use photocraft_color::{ColorMode, SampleType};
    let d = s.active()?;
    match crate::channel_cmds::target_of(p) {
        Target::Mask | Target::FilterMask => None,
        Target::Alpha(_) | Target::QuickMask => Some(has_adjustable(s)),
        Target::Pixels => {
            if is_single_color_channel_target(s, p) {
                return Some(has_adjustable(s));
            }
            if d.doc.mode == ColorMode::Rgb && d.doc.depth == SampleType::F32 {
                return Some(Err(REPLACE_COLOR_UNAVAILABLE.into()));
            }
            if d.selected_layers().len() > 1 {
                return Some(Err(REPLACE_COLOR_UNAVAILABLE.into()));
            }
            let layer = crate::commands::layer_param(s, p).ok();
            let hidden = layer.and_then(|id| d.doc.layer(id)).is_some_and(|l| !l.visible && matches!(l.content, LayerContent::Raster(_)));
            Some(if hidden { Err(REPLACE_COLOR_UNAVAILABLE.into()) } else { adjustable_layer_ok(s, layer) })
        }
    }
}

/// Why Replace Color with `p` (its target filled in) must stop before it edits anything (#26054):
/// [`replace_color_enabled_with`]'s refusals, or an empty pixel layer. `Ok` for every target
/// Replace Color works on.
pub(crate) fn replace_color_refusal(s: &Session, p: &Value) -> Result<()> {
    if let Some(Err(why)) = replace_color_enabled_with(s, p) {
        return Err(EngineError::Disabled(REPLACE_COLOR_ID.into(), why));
    }
    if crate::channel_cmds::target_of(p) != crate::channel_cmds::Target::Pixels || is_single_color_channel_target(s, p) {
        return Ok(());
    }
    let id = crate::commands::layer_param(s, p)?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let layer = d.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    if let LayerContent::Raster(surface) = &layer.content
        && !has_visible_pixels_in(surface, d.doc.bounds(), true)?
    {
        return Err(EngineError::Other(REPLACE_COLOR_EMPTY.into()));
    }
    Ok(())
}

/// Hue/Saturation's precondition with no params: the Channels panel's target, as
/// [`hue_saturation_enabled_with`] checks it, else [`has_adjustable`].
pub(crate) fn hue_saturation_target_enabled(s: &Session) -> std::result::Result<(), String> {
    let p = crate::channel_cmds::inject_target(s, HUE_SATURATION_ID, Value::Null);
    hue_saturation_enabled_with(s, &p).unwrap_or_else(|| has_adjustable(s))
}

/// Hue/Saturation's precondition for a call with `p`, its target filled in from the Channels
/// panel, as the reference application has it (#14749): greyed on a layer mask, in 8- and 16-bit
/// Grayscale and in Multichannel documents and on a hidden pixel layer; otherwise [`has_adjustable`]'s (which
/// already refuses type layers, groups and locked pixels, and the session refuses Bitmap). An
/// alpha channel or Quick Mask target keeps [`has_adjustable`] alone, as before; `None` for a smart
/// object's filter mask, which keeps its own check. A layer inside a hidden group, a hidden smart
/// object and a 32-bit Grayscale document keep today's behaviour (not measured).
pub(crate) fn hue_saturation_enabled_with(s: &Session, p: &Value) -> Option<std::result::Result<(), String>> {
    use crate::channel_cmds::Target;
    use photocraft_color::{ColorMode, SampleType};
    let d = s.active()?;
    match crate::channel_cmds::target_of(p) {
        Target::Mask => Some(Err(HUE_SATURATION_UNAVAILABLE.into())),
        Target::FilterMask => None,
        Target::Alpha(_) | Target::QuickMask => Some(has_adjustable(s)),
        Target::Pixels => {
            let gray = d.doc.mode == ColorMode::Grayscale && d.doc.depth != SampleType::F32;
            if gray || d.doc.mode == ColorMode::Multichannel {
                return Some(Err(HUE_SATURATION_UNAVAILABLE.into()));
            }
            let layer = crate::commands::layer_param(s, p).ok().and_then(|id| d.doc.layer(id));
            let hidden = layer.is_some_and(|l| !l.visible && matches!(l.content, LayerContent::Raster(_)));
            Some(if hidden { Err(HUE_SATURATION_UNAVAILABLE.into()) } else { has_adjustable(s) })
        }
    }
}

/// Why Hue/Saturation with `p` (its target filled in) must stop before it edits anything
/// (#14749): [`hue_saturation_enabled_with`]'s refusals, or an empty pixel layer. `Ok` for every
/// target Hue/Saturation works on.
pub(crate) fn hue_saturation_refusal(s: &Session, p: &Value) -> Result<()> {
    if let Some(Err(why)) = hue_saturation_enabled_with(s, p) {
        return Err(EngineError::Disabled(HUE_SATURATION_ID.into(), why));
    }
    if crate::channel_cmds::target_of(p) != crate::channel_cmds::Target::Pixels {
        return Ok(());
    }
    let id = crate::commands::layer_param(s, p)?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let layer = d.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    if let LayerContent::Raster(surface) = &layer.content
        && !has_visible_pixels(surface, d.doc.bounds())?
    {
        return Err(EngineError::Other(HUE_SATURATION_EMPTY.into()));
    }
    Ok(())
}

/// Image › Adjustments › Brightness/Contrast's id.
pub(crate) const BRIGHTNESS_CONTRAST_ID: &str = "image.adjustments.brightnessContrast";
/// The reference application's alert for Brightness/Contrast on a hidden pixel layer.
pub const BRIGHTNESS_CONTRAST_UNAVAILABLE: &str = "The command \"Brightness/Contrast\" is not currently available.";
/// The reference application's alert for Brightness/Contrast on an empty pixel layer.
pub const BRIGHTNESS_CONTRAST_EMPTY: &str = "Could not complete the Brightness/Contrast command because the active layer is empty.";

/// Brightness/Contrast's precondition with no params: the Channels panel's target, as
/// [`brightness_contrast_enabled_with`] checks it, else [`has_adjustable`].
pub(crate) fn brightness_contrast_enabled(s: &Session) -> std::result::Result<(), String> {
    let p = crate::channel_cmds::inject_target(s, BRIGHTNESS_CONTRAST_ID, Value::Null);
    brightness_contrast_enabled_with(s, &p).unwrap_or_else(|| has_adjustable(s))
}

/// Brightness/Contrast's precondition for a call with `p`, its target filled in from the Channels
/// panel (#14359): [`has_adjustable`]'s, and a hidden pixel layer (the active one or the one
/// `"layer"` names) greys the item, as in the reference application. An alpha channel or Quick
/// Mask target keeps [`has_adjustable`] alone; `None` for a layer mask or a filter mask, which keep
/// their own checks. A layer inside a hidden group and a hidden smart object keep today's
/// behaviour (not measured).
pub(crate) fn brightness_contrast_enabled_with(s: &Session, p: &Value) -> Option<std::result::Result<(), String>> {
    use crate::channel_cmds::Target;
    match crate::channel_cmds::target_of(p) {
        Target::Mask | Target::FilterMask => None,
        Target::Alpha(_) | Target::QuickMask => Some(has_adjustable(s)),
        Target::Pixels => {
            let d = s.active()?;
            let layer = crate::commands::layer_param(s, p).ok().and_then(|id| d.doc.layer(id));
            let hidden = layer.is_some_and(|l| !l.visible && matches!(l.content, LayerContent::Raster(_)));
            Some(if hidden { Err(BRIGHTNESS_CONTRAST_UNAVAILABLE.into()) } else { has_adjustable(s) })
        }
    }
}

/// Image › Adjustments › Posterize's id.
pub(crate) const POSTERIZE_ID: &str = "image.adjustments.posterize";
/// The alert for Posterize in a 32-bit document or on a hidden pixel layer.
pub const POSTERIZE_UNAVAILABLE: &str = "The command \"Posterize\" is not currently available.";
/// The alert for Posterize on an empty pixel layer.
pub const POSTERIZE_EMPTY: &str = "Could not complete the Posterize command because the active layer is empty.";

/// Posterize's precondition with no params: the Channels panel's target, as
/// [`posterize_enabled_with`] checks it, else [`has_adjustable`].
pub(crate) fn posterize_enabled(s: &Session) -> std::result::Result<(), String> {
    let p = crate::channel_cmds::inject_target(s, POSTERIZE_ID, Value::Null);
    posterize_enabled_with(s, &p).unwrap_or_else(|| has_adjustable(s))
}

/// Posterize's precondition for a call with `p` (#25893): [`has_adjustable`]'s, and a 32-bit
/// document or a hidden pixel layer (the active one or the one `"layer"` names) greys the item (a
/// Bitmap document is refused earlier, by `Session::precondition`).
/// `None` for a layer mask or a filter mask, which keep their own checks. A layer inside a hidden
/// group and a hidden smart object keep today's behaviour.
pub(crate) fn posterize_enabled_with(s: &Session, p: &Value) -> Option<std::result::Result<(), String>> {
    use crate::channel_cmds::Target;
    use photocraft_color::SampleType;
    let target = crate::channel_cmds::target_of(p);
    if matches!(target, Target::Mask | Target::FilterMask) {
        return None;
    }
    let d = s.active()?;
    if d.doc.depth == SampleType::F32 {
        return Some(Err(POSTERIZE_UNAVAILABLE.into()));
    }
    if target == Target::Pixels {
        let layer = crate::commands::layer_param(s, p).ok().and_then(|id| d.doc.layer(id));
        if layer.is_some_and(|l| !l.visible && matches!(l.content, LayerContent::Raster(_))) {
            return Some(Err(POSTERIZE_UNAVAILABLE.into()));
        }
    }
    Some(has_adjustable(s))
}

/// Posterize with `p` (its target filled in) stops on an empty pixel layer before it edits
/// anything (#25893). Its other refusals are the precondition's, which `execute` checks first. Also
/// run before a floating selection is dropped (`Session::admit`), so a refusal leaves it floating.
pub(crate) fn posterize_empty_refusal(s: &Session, p: &Value) -> Result<()> {
    if crate::channel_cmds::target_of(p) != crate::channel_cmds::Target::Pixels {
        return Ok(());
    }
    let id = crate::commands::layer_param(s, p)?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let layer = d.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    if let LayerContent::Raster(surface) = &layer.content
        // Without alpha, even a zero-valued tileless default is opaque image content.
        && surface.format().alpha
        && !has_visible_pixels(surface, d.doc.bounds())?
    {
        // A locked layer keeps its lock message.
        crate::commands::check_pixels_unlocked(&d.doc, id)?;
        return Err(EngineError::Other(POSTERIZE_EMPTY.into()));
    }
    Ok(())
}

/// Image › Adjustments › Channel Mixer's id.
pub(crate) const CHANNEL_MIXER_ID: &str = "image.adjustments.channelMixer";
/// The reference application's alert for Channel Mixer on a document or target it refuses.
pub(crate) const CHANNEL_MIXER_UNAVAILABLE: &str = "The command \"Channel Mixer\" is not currently available.";
/// The reference application's alert for Channel Mixer on an empty pixel layer.
pub(crate) const CHANNEL_MIXER_EMPTY: &str = "Could not complete the Channel Mixer command because the active layer is empty.";

/// Channel Mixer's precondition with no params: the Channels panel's target, as
/// [`channel_mixer_enabled_with`] checks it, else [`has_adjustable`].
pub(crate) fn channel_mixer_target_enabled(s: &Session) -> std::result::Result<(), String> {
    let p = crate::channel_cmds::inject_target(s, CHANNEL_MIXER_ID, Value::Null);
    channel_mixer_enabled_with(s, &p).unwrap_or_else(|| has_adjustable(s))
}

/// Channel Mixer's precondition for a call with `p`, its target filled in from the Channels panel,
/// as the reference application has it (#14406): greyed in Grayscale, Lab, Indexed and
/// Multichannel documents, on a layer mask (a pixel layer's or a fill layer's), on a hidden pixel
/// layer and on a fill layer; otherwise [`has_adjustable`]'s. An alpha channel or Quick Mask target
/// in an RGB or CMYK document keeps [`has_adjustable`] alone, as before. `None` for a smart
/// object's filter mask, which keeps its own check. A layer inside a hidden group and a hidden
/// smart object keep today's behaviour (not measured).
pub(crate) fn channel_mixer_enabled_with(s: &Session, p: &Value) -> Option<std::result::Result<(), String>> {
    use crate::channel_cmds::Target;
    use photocraft_color::ColorMode;
    let d = s.active()?;
    if matches!(d.doc.mode, ColorMode::Grayscale | ColorMode::Lab | ColorMode::Indexed | ColorMode::Multichannel) {
        return Some(Err(CHANNEL_MIXER_UNAVAILABLE.into()));
    }
    match crate::channel_cmds::target_of(p) {
        Target::Mask => Some(Err(CHANNEL_MIXER_UNAVAILABLE.into())),
        Target::FilterMask => None,
        Target::Alpha(_) | Target::QuickMask => Some(has_adjustable(s)),
        Target::Pixels => {
            let layer = crate::commands::layer_param(s, p).ok().and_then(|id| d.doc.layer(id));
            let refused = layer.is_some_and(|l| matches!(l.content, LayerContent::Fill(_)) || (!l.visible && matches!(l.content, LayerContent::Raster(_))));
            Some(if refused { Err(CHANNEL_MIXER_UNAVAILABLE.into()) } else { has_adjustable(s) })
        }
    }
}

/// Brightness/Contrast with `p` (its target filled in) stops on an empty pixel layer before it
/// edits anything (#14359). Its other refusals are the precondition's, which `execute` checks
/// first.
pub(crate) fn brightness_contrast_empty_refusal(s: &Session, p: &Value) -> Result<()> {
    if crate::channel_cmds::target_of(p) != crate::channel_cmds::Target::Pixels {
        return Ok(());
    }
    let id = crate::commands::layer_param(s, p)?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let layer = d.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    if matches!(layer.content, LayerContent::Raster(_)) && crate::layer_multi_cmds::layer_bounds(layer).is_none() {
        return Err(EngineError::Other(BRIGHTNESS_CONTRAST_EMPTY.into()));
    }
    Ok(())
}

/// Why Channel Mixer with `p` (its target filled in) must stop before it edits anything (#14406):
/// [`channel_mixer_enabled_with`]'s refusals, or an empty pixel layer. `Ok` for every target
/// Channel Mixer works on.
pub(crate) fn channel_mixer_refusal(s: &Session, p: &Value) -> Result<()> {
    if let Some(Err(why)) = channel_mixer_enabled_with(s, p) {
        return Err(EngineError::Disabled(CHANNEL_MIXER_ID.into(), why));
    }
    if crate::channel_cmds::target_of(p) != crate::channel_cmds::Target::Pixels {
        return Ok(());
    }
    let id = crate::commands::layer_param(s, p)?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let layer = d.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    if let LayerContent::Raster(surface) = &layer.content
        && !has_visible_pixels(surface, d.doc.bounds())?
    {
        return Err(EngineError::Other(CHANNEL_MIXER_EMPTY.into()));
    }
    Ok(())
}

/// Image › Adjustments › Color Lookup's id.
pub(crate) const COLOR_LOOKUP_ID: &str = "image.adjustments.colorLookup";
/// The reference application's alert for Color Lookup on a document or target it refuses.
pub(crate) const COLOR_LOOKUP_UNAVAILABLE: &str = "The command \"Color Lookup\" is not currently available.";
/// The reference application's alert for Color Lookup on an empty pixel layer.
pub(crate) const COLOR_LOOKUP_EMPTY: &str = "Could not complete the Color Lookup command because the active layer is empty.";

/// Color Lookup's precondition with no params: the Channels panel's target, as
/// [`color_lookup_enabled_with`] checks it, else [`has_adjustable`].
pub(crate) fn color_lookup_enabled(s: &Session) -> std::result::Result<(), String> {
    let p = crate::channel_cmds::inject_target(s, COLOR_LOOKUP_ID, Value::Null);
    color_lookup_enabled_with(s, &p).unwrap_or_else(|| has_adjustable(s))
}

/// Color Lookup's precondition for a call with `p`, its target filled in from the Channels panel,
/// as the reference application has it (#14429): greyed in Grayscale, Indexed, Multichannel and
/// Bitmap documents, on a layer mask and on a hidden pixel layer (the active one or the one
/// `"layer"` names); otherwise the adjustability check on the layer the call edits, so a group or
/// adjustment layer being active does not refuse a step naming a pixel layer. CMYK and Lab stay
/// enabled (the dialog opens) and fail at apply, in [`color_lookup_refusal`]. An alpha channel or
/// Quick Mask target keeps [`has_adjustable`] alone, as before. `None` for a smart object's filter
/// mask, which keeps its own check. A layer inside a hidden group and a hidden smart object keep
/// today's behaviour (not measured).
pub(crate) fn color_lookup_enabled_with(s: &Session, p: &Value) -> Option<std::result::Result<(), String>> {
    use crate::channel_cmds::Target;
    use photocraft_color::ColorMode;
    let d = s.active()?;
    if matches!(d.doc.mode, ColorMode::Grayscale | ColorMode::Indexed | ColorMode::Multichannel | ColorMode::Bitmap) {
        return Some(Err(COLOR_LOOKUP_UNAVAILABLE.into()));
    }
    match crate::channel_cmds::target_of(p) {
        Target::Mask => Some(Err(COLOR_LOOKUP_UNAVAILABLE.into())),
        Target::FilterMask => None,
        Target::Alpha(_) | Target::QuickMask => Some(has_adjustable(s)),
        Target::Pixels => {
            let layer = crate::commands::layer_param(s, p).ok();
            let hidden = layer.and_then(|id| d.doc.layer(id)).is_some_and(|l| !l.visible && matches!(l.content, LayerContent::Raster(_)));
            Some(if hidden { Err(COLOR_LOOKUP_UNAVAILABLE.into()) } else { adjustable_layer_ok(s, layer) })
        }
    }
}

/// Why Color Lookup with `p` (its target filled in) must stop before it edits anything (#14429):
/// [`color_lookup_enabled_with`]'s refusals, a CMYK or Lab document, or an empty pixel layer. `Ok`
/// for every target Color Lookup works on.
pub(crate) fn color_lookup_refusal(s: &Session, p: &Value) -> Result<()> {
    if let Some(Err(why)) = color_lookup_enabled_with(s, p) {
        return Err(EngineError::Disabled(COLOR_LOOKUP_ID.into(), why));
    }
    let d = s.active().ok_or(EngineError::NoDocument)?;
    if matches!(d.doc.mode, photocraft_color::ColorMode::Cmyk | photocraft_color::ColorMode::Lab) {
        return Err(EngineError::Other(COLOR_LOOKUP_UNAVAILABLE.into()));
    }
    if crate::channel_cmds::target_of(p) != crate::channel_cmds::Target::Pixels {
        return Ok(());
    }
    let id = crate::commands::layer_param(s, p)?;
    let layer = d.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    if let LayerContent::Raster(surface) = &layer.content
        && !has_visible_pixels(surface, d.doc.bounds())?
    {
        return Err(EngineError::Other(COLOR_LOOKUP_EMPTY.into()));
    }
    Ok(())
}

/// Image › Adjustments › Selective Color's id.
pub(crate) const SELECTIVE_COLOR_ID: &str = "image.adjustments.selectiveColor";
/// The reference application's alert for Selective Color on a document or target it refuses.
pub(crate) const SELECTIVE_COLOR_UNAVAILABLE: &str = "The command \"Selective Color\" is not currently available.";
/// The reference application's alert for Selective Color on an empty pixel layer.
pub(crate) const SELECTIVE_COLOR_EMPTY: &str = "Could not complete the Selective Color command because the active layer is empty.";

/// Selective Color's precondition with no params: the Channels panel's target, as
/// [`selective_color_enabled_with`] checks it, else [`has_adjustable`].
pub(crate) fn selective_color_enabled(s: &Session) -> std::result::Result<(), String> {
    let p = crate::channel_cmds::inject_target(s, SELECTIVE_COLOR_ID, Value::Null);
    selective_color_enabled_with(s, &p).unwrap_or_else(|| has_adjustable(s))
}

/// Selective Color's precondition for a call with `p`, its target filled in from the Channels
/// panel, as the reference application has it (#26545): it works only in RGB and CMYK documents,
/// so it is greyed in Lab, Grayscale, Indexed, Bitmap and Multichannel ones, and on a targeted
/// layer mask, a single targeted colour channel and a hidden pixel layer (the active one or the one
/// `"layer"` names); otherwise the adjustability check on the layer the call edits. An alpha
/// channel or Quick Mask target keeps [`has_adjustable`] alone, as before; `None` for a smart
/// object's filter mask, which keeps its own check. Duotone, several targeted colour channels, a
/// layer inside a hidden group and a hidden smart object keep today's behaviour (not measured).
pub(crate) fn selective_color_enabled_with(s: &Session, p: &Value) -> Option<std::result::Result<(), String>> {
    use crate::channel_cmds::Target;
    use photocraft_color::ColorMode;
    match crate::channel_cmds::target_of(p) {
        Target::Mask => Some(Err(SELECTIVE_COLOR_UNAVAILABLE.into())),
        Target::FilterMask => None,
        Target::Alpha(_) | Target::QuickMask => Some(has_adjustable(s)),
        Target::Pixels => {
            let d = s.active()?;
            if matches!(d.doc.mode, ColorMode::Lab | ColorMode::Grayscale | ColorMode::Indexed | ColorMode::Bitmap | ColorMode::Multichannel) {
                return Some(Err(SELECTIVE_COLOR_UNAVAILABLE.into()));
            }
            if crate::color_channels::target(s, p).ok().flatten().is_some_and(|colors| colors.len() == 1) {
                return Some(Err(SELECTIVE_COLOR_UNAVAILABLE.into()));
            }
            // A `"layer"` the document does not have is not judged on the active layer: the run
            // reports the missing layer.
            let layer = match crate::commands::explicit_layer(s, p) {
                Ok(Some(id)) if d.doc.layer(id).is_some() => Some(id),
                Ok(Some(_)) | Err(_) => return Some(Ok(())),
                Ok(None) => d.active_layer,
            };
            let hidden = layer.and_then(|id| d.doc.layer(id)).is_some_and(|l| !l.visible && matches!(l.content, LayerContent::Raster(_)));
            Some(if hidden { Err(SELECTIVE_COLOR_UNAVAILABLE.into()) } else { adjustable_layer_ok(s, layer) })
        }
    }
}

/// Why Selective Color with `p` (its target filled in) must stop before it edits anything
/// (#26545): [`selective_color_enabled_with`]'s refusals, or an empty pixel layer. `Ok` for every
/// target Selective Color works on.
pub(crate) fn selective_color_refusal(s: &Session, p: &Value) -> Result<()> {
    if let Some(Err(why)) = selective_color_enabled_with(s, p) {
        return Err(EngineError::Disabled(SELECTIVE_COLOR_ID.into(), why));
    }
    if crate::channel_cmds::target_of(p) != crate::channel_cmds::Target::Pixels {
        return Ok(());
    }
    let id = crate::commands::layer_param(s, p)?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let layer = d.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    if let LayerContent::Raster(surface) = &layer.content
        // Without alpha, even a zero-valued tileless default is opaque image content.
        && surface.format().alpha
        && !has_visible_pixels(surface, d.doc.bounds())?
    {
        return Err(EngineError::Other(SELECTIVE_COLOR_EMPTY.into()));
    }
    Ok(())
}

pub(crate) const VIBRANCE_ID: &str = "image.adjustments.vibrance";

pub(crate) fn vibrance_enabled(s: &Session) -> std::result::Result<(), String> {
    let p = crate::channel_cmds::inject_target(s, VIBRANCE_ID, Value::Null);
    vibrance_enabled_with(s, &p).unwrap_or_else(|| has_adjustable(s))
}

/// Judge the addressed pixels, including an explicit layer. Channels keep their usual checks (#26732, #26733).
/// A `"layer"` the document does not have passes, so the run reports the missing layer.
pub(crate) fn vibrance_enabled_with(s: &Session, p: &Value) -> Option<std::result::Result<(), String>> {
    use crate::channel_cmds::Target;
    use photocraft_color::{ColorMode, SampleType};
    const UNAVAILABLE: &str = "The command \"Vibrance\" is not currently available.";
    let st = s.active()?;
    match crate::channel_cmds::target_of(p) {
        Target::FilterMask => return None,
        Target::Alpha(_) | Target::QuickMask => return Some(has_adjustable(s)),
        Target::Mask => return Some(Err(UNAVAILABLE.into())),
        Target::Pixels => {}
    }
    if st.doc.depth == SampleType::F32
        || matches!(st.doc.mode, ColorMode::Grayscale | ColorMode::Cmyk | ColorMode::Lab | ColorMode::Indexed | ColorMode::Multichannel | ColorMode::Bitmap)
    {
        return Some(Err(UNAVAILABLE.into()));
    }
    // A `"layer"` the document does not have is not judged on the active layer: the run
    // reports the missing layer, as Selective Color does.
    let layer = match crate::commands::explicit_layer(s, p) {
        Ok(Some(id)) if st.doc.layer(id).is_some() => Some(id),
        Ok(Some(_)) | Err(_) => return Some(Ok(())),
        Ok(None) => st.active_layer,
    };
    if layer.and_then(|id| st.doc.layer(id)).is_some_and(|l| !l.visible && matches!(l.content, LayerContent::Raster(_))) {
        return Some(Err(UNAVAILABLE.into()));
    }
    Some(adjustable_layer_ok(s, layer))
}

/// Only executing the adjustment needs the pixel scan. An empty layer can also appear when a floating piece drops.
pub(crate) fn vibrance_empty_refusal(s: &Session, p: &Value) -> Result<()> {
    if crate::channel_cmds::target_of(p) != crate::channel_cmds::Target::Pixels {
        return Ok(());
    }
    let id = crate::commands::layer_param(s, p)?;
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let layer = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    if let LayerContent::Raster(surface) = &layer.content
        && !has_visible_pixels_in(surface, doc.bounds(), true)?
    {
        crate::commands::check_pixels_unlocked(doc, id)?;
        return Err(EngineError::Other("Could not complete the Vibrance command because the active layer is empty.".into()));
    }
    Ok(())
}

/// Image › Adjustments › Threshold's id.
pub(crate) const THRESHOLD_ID: &str = "image.adjustments.threshold";
/// The reference application's alert for Threshold on a document or target it refuses.
pub(crate) const THRESHOLD_UNAVAILABLE: &str = "The command \"Threshold\" is not currently available.";
/// The reference application's alert for Threshold on an empty pixel layer.
pub(crate) const THRESHOLD_EMPTY: &str = "Could not complete the Threshold command because the active layer is empty.";

/// Threshold's precondition with no params: the Channels panel's target, as
/// [`threshold_enabled_with`] checks it, else [`has_adjustable`].
pub(crate) fn threshold_enabled(s: &Session) -> std::result::Result<(), String> {
    let p = crate::channel_cmds::inject_target(s, THRESHOLD_ID, Value::Null);
    threshold_enabled_with(s, &p).unwrap_or_else(|| has_adjustable(s))
}

/// Threshold's precondition for a call with `p`, its target filled in from the Channels panel, as
/// the reference application has it (#26665): greyed in a 32-bit document and on a hidden pixel
/// layer (the active one or the one `"layer"` names); otherwise [`has_adjustable`]'s. An alpha
/// channel, the Quick Mask and single colour channels were not measured and keep
/// [`has_adjustable`], as do a layer inside a hidden group and a hidden smart object; `None` for a
/// layer mask or a filter mask, which keep their own checks.
pub(crate) fn threshold_enabled_with(s: &Session, p: &Value) -> Option<std::result::Result<(), String>> {
    use crate::channel_cmds::Target;
    if matches!(crate::channel_cmds::target_of(p), Target::Mask | Target::FilterMask) {
        return None;
    }
    if !threshold_edits_whole_pixels(s, p) {
        return Some(has_adjustable(s));
    }
    let d = s.active()?;
    let layer = crate::commands::layer_param(s, p).ok().and_then(|id| d.doc.layer(id));
    let hidden = layer.is_some_and(|l| !l.visible && matches!(l.content, LayerContent::Raster(_)));
    let refused = hidden || d.doc.depth == photocraft_color::SampleType::F32;
    Some(if refused { Err(THRESHOLD_UNAVAILABLE.into()) } else { has_adjustable(s) })
}

/// Whether the command targets a layer's own pixels in every colour channel.
fn targets_whole_pixels(s: &Session, p: &Value) -> bool {
    crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels && matches!(crate::color_channels::target(s, p), Ok(None))
}

pub(crate) fn desaturate(s: &mut Session, p: &Value) -> Result<Value> {
    use photocraft_color::{ColorMode, SampleType};
    let rgb8 = s.active().is_some_and(|d| d.doc.mode == ColorMode::Rgb && d.doc.depth == SampleType::U8 && d.doc.selection.is_none());
    if !rgb8 || !targets_whole_pixels(s, p) {
        return crate::cmd::destructive_adjust(s, "Desaturate", super::table::image::image_menu::desaturate_adjustment(), p, Vec::new(), None);
    }
    let id = crate::commands::layer_param(s, p)?;
    let p = p.clone();
    crate::jobs::edit_job(
        s,
        "Desaturate",
        move |doc, _, _| {
            let surface = crate::commands::paint_surface(doc, id, &p)?;
            desaturate_surface(surface, ColorMode::Rgb).map_err(DesaturateError::into_engine)
        },
        |()| Value::Null,
    )
}

/// Why [`desaturate_surface`] stopped.
enum DesaturateError {
    /// The sparse-allocation budget refused the edit; nothing was written.
    Refused(String),
    /// A tile could not be allocated or read.
    Failed(EngineError),
}

impl DesaturateError {
    fn into_engine(self) -> EngineError {
        match self {
            Self::Refused(why) => EngineError::Other(why),
            Self::Failed(e) => e,
        }
    }
}

/// Whole-layer Desaturate and its smart-filter rendering must agree at the byte midpoint.
fn desaturate_surface(surface: &mut Surface, mode: photocraft_color::ColorMode) -> std::result::Result<(), DesaturateError> {
    use photocraft_color::{ColorMode, SampleType};
    let format = surface.format();
    if format.mode != ColorMode::Rgb || format.sample != SampleType::U8 {
        return crate::pixels::adjust_surface(surface, &super::table::image::image_menu::desaturate_adjustment(), None, mode).map_err(DesaturateError::Refused);
    }
    let default = surface.default_bytes();
    let neutral = default[0] == default[1] && default[1] == default[2];
    let bounds = surface.content_bounds();
    let mut tiles: Vec<_> = surface.tiles().map(|(coord, _)| *coord).filter(|coord| !coord.rect().intersect(&bounds).is_empty()).collect();
    // A coloured default needs the gaps filled, but only inside the original bounds. Over the
    // budget, a clear default leaves the gaps invisible: only the stored tiles change.
    if !neutral {
        match crate::pixels::check_adjustment_tile_budget(bounds, tiles.len(), &format) {
            Ok(()) => tiles = bounds.tiles().collect(),
            Err(why) if !surface.default_is_clear() => return Err(DesaturateError::Refused(why)),
            Err(_) => {}
        }
    }
    for coord in tiles {
        let tile = surface.try_tile_mut(coord).map_err(|e| DesaturateError::Failed(EngineError::Other(e.to_string())))?;
        let rect = coord.rect();
        let area = rect.intersect(&bounds);
        let stride = photocraft_geom::TILE_SIZE as usize * format.bytes_per_pixel();
        let offset = (area.x0 - rect.x0) as usize * format.bytes_per_pixel();
        let length = area.width() as usize * format.bytes_per_pixel();
        for row in tile.bytes_mut().chunks_exact_mut(stride).skip((area.y0 - rect.y0) as usize).take(area.height() as usize) {
            for pixel in row[offset..offset + length].chunks_exact_mut(format.bytes_per_pixel()) {
                let gray = desaturated_byte(pixel[0], pixel[1], pixel[2]);
                pixel[..3].fill(gray);
            }
        }
    }
    Ok(())
}

// Integer division rounds an odd sum down, independently of Hue/Saturation.
fn desaturated_byte(red: u8, green: u8, blue: u8) -> u8 {
    let low = red.min(green).min(blue);
    let high = red.max(green).max(blue);
    ((u16::from(low) + u16::from(high)) / 2) as u8
}

/// Whether Threshold with `p` works on a layer's own pixels in every colour channel, the target
/// its refusals were measured on.
fn threshold_edits_whole_pixels(s: &Session, p: &Value) -> bool {
    targets_whole_pixels(s, p)
}

/// Why Threshold with `p` (its target filled in) must stop before it edits anything (#26665):
/// [`threshold_enabled_with`]'s refusals, or an empty pixel layer. `Ok` for every target Threshold
/// works on.
pub(crate) fn threshold_refusal(s: &Session, p: &Value) -> Result<()> {
    if let Some(Err(why)) = threshold_enabled_with(s, p) {
        return Err(EngineError::Disabled(THRESHOLD_ID.into(), why));
    }
    if !threshold_edits_whole_pixels(s, p) {
        return Ok(());
    }
    let id = crate::commands::layer_param(s, p)?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let layer = d.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    if let LayerContent::Raster(surface) = &layer.content
        // Without alpha, even a zero-valued tileless default is opaque image content.
        && surface.format().alpha
        && !has_visible_pixels(surface, d.doc.bounds())?
    {
        return Err(EngineError::Other(THRESHOLD_EMPTY.into()));
    }
    Ok(())
}

/// Whether `s` has a pixel the layer shows, as the reference application's "the active layer is
/// empty" counts it: alpha above 0, so pixels the Eraser cleared (it keeps their colour bytes) are
/// empty. A tile that can't be read from scratch storage is an error, not an empty layer.
pub(crate) fn has_visible_pixels(s: &Surface, canvas: Rect) -> Result<bool> {
    has_visible_pixels_in(s, canvas, false)
}

fn has_visible_pixels_in(s: &Surface, canvas: Rect, extends_to_canvas: bool) -> Result<bool> {
    let fmt = s.format();
    if !fmt.alpha {
        return Ok((extends_to_canvas && !canvas.is_empty()) || !s.content_bounds().is_empty());
    }
    let (alpha, bpp) = (fmt.channels() - 1, fmt.bytes_per_pixel());
    // An opaque default shows wherever the canvas holds no tile; a stored tile shows only its
    // pixels with alpha above 0, which an erased one has none of.
    if s.default_pixel().last().is_some_and(|a| *a > 0.0) {
        let side = photocraft_geom::TILE_SIZE;
        for tc in canvas.tiles() {
            let Some(tile) = s.tile(tc) else { return Ok(true) };
            let bytes = tile.try_bytes().map_err(photocraft_raster::AllocationError::ScratchRead)?;
            let (at, inside) = (tc.rect(), tc.rect().intersect(&canvas));
            for y in inside.y0..inside.y1 {
                for x in inside.x0..inside.x1 {
                    let i = ((y - at.y0) * side + (x - at.x0)) as usize * bpp;
                    if bytes.get(i..i + bpp).is_some_and(|px| photocraft_color::read_sample(px, fmt.sample, alpha) > 0.0) {
                        return Ok(true);
                    }
                }
            }
        }
        return Ok(false);
    }
    for (_, tile) in s.tiles() {
        let bytes = tile.try_bytes().map_err(photocraft_raster::AllocationError::ScratchRead)?;
        if bytes.chunks_exact(bpp).any(|px| photocraft_color::read_sample(px, fmt.sample, alpha) > 0.0) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The smart object an adjustment's pixels would go to: the layer the params resolve to (the
/// active one by default), when the command edits its pixels and that layer is a smart object.
/// `None` for a mask or channel target, or a layer that is not a smart object.
pub(crate) fn smart_pixel_target(s: &Session, p: &Value) -> Result<Option<photocraft_doc::LayerId>> {
    if crate::commands::is_mask_target(p) || crate::channel_cmds::is_channel_target(p) || crate::color_channels::target(s, p)?.is_some() {
        return Ok(None);
    }
    let Ok(id) = crate::commands::layer_param(s, p) else { return Ok(None) };
    let smart = s.active().is_some_and(|d| matches!(d.doc.layer(id).map(|l| &l.content), Some(LayerContent::Smart(_))));
    Ok(smart.then_some(id))
}

/// Image › Adjustments on a smart object record `image.adjustments.<kind>` as a smart filter
/// (Photoshop): the adjustment re-runs from the source whenever the object re-renders, through
/// [`adjust_as_filter`]. `Ok(true)` when it was recorded (one history step, the selection becomes
/// the filter mask); `Ok(false)` when the command should edit pixels instead (a mask or channel
/// target, or the active layer is not a smart object).
pub(crate) fn adjust_as_smart_filter(s: &mut Session, kind: &str, label: &str, p: &Value) -> Result<bool> {
    let Some(id) = smart_pixel_target(s, p)? else { return Ok(false) };
    // A pixel or full lock refuses the smart filter, as for `filter.*` on a smart object.
    crate::commands::check_pixels_unlocked(&s.active().ok_or(EngineError::NoDocument)?.doc, id)?;
    // The recorded params are the command's own, minus the engine's private `__kind` key.
    let mut params = p.clone();
    if let Value::Object(m) = &mut params {
        m.remove("__kind");
    }
    let sf = photocraft_doc::SmartFilter {
        command: format!("image.adjustments.{kind}"),
        params,
        blend: photocraft_color::BlendMode::Normal,
        opacity: 1.0,
        visible: true,
    };
    let sel = s.active().and_then(|d| d.doc.selection.clone());
    s.edit(label, |doc, _| crate::smart_cmds::add_smart_filter(doc, id, sf, sel.as_ref()))?;
    Ok(true)
}

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}

/// HDR Toning is greyed with an active selection and in CMYK, Lab and Indexed Color documents
/// (#14735). RGB and Grayscale keep it; Duotone and Multichannel were not measured and keep
/// today's behaviour (`Session::precondition` refuses Bitmap for every adjustment but Invert).
fn hdr_toning_enabled(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    // The mode comes first: deselecting can't fix it.
    if let Some(reason) = hdr_toning_mode_refusal(d.doc.mode) {
        return Err(reason);
    }
    if d.doc.selection.is_some() {
        return Err("HDR Toning works on the whole image: deselect first".into());
    }
    Ok(())
}

/// A document mode that excludes HDR Toning even when the composite channel is targeted.
pub(crate) fn hdr_toning_mode_refusal(mode: photocraft_color::ColorMode) -> Option<String> {
    use photocraft_color::ColorMode;
    let label = match mode {
        ColorMode::Cmyk => "CMYK Color",
        ColorMode::Lab => "Lab Color",
        ColorMode::Indexed => "Indexed Color",
        _ => return None,
    };
    Some(format!("HDR Toning needs an RGB or Grayscale document (this one is {label})"))
}

// ---------- commands ----------

/// Image › Adjustments run as a smart filter (`image.adjustments.<kind>` recorded on a smart
/// object): the adjustment applied to a copy of `surf`. `None` for kinds or params it can't run.
/// `masked` is whether a filter mask limits the filter: Desaturate then keeps the Hue/Saturation
/// path instead of the rounded-down midpoint.
pub(crate) fn adjust_as_filter(
    kind: &str,
    p: &Value,
    surf: &Surface,
    histogram_mask: Option<&photocraft_doc::LayerMask>,
    masked: bool,
    icc: Option<&std::sync::Arc<Vec<u8>>>,
) -> Result<Option<Surface>> {
    // A Color Lookup filter re-reads its LUT `file`, a path stored in the document: followed only
    // as `doc_path` allows, else the filter can't run (like a missing file).
    let resolved;
    let p = match p.get("file").and_then(Value::as_str).filter(|f| kind == "colorLookup" && !f.is_empty()) {
        Some(file) => {
            let mut q = p.clone();
            let Some(path) = crate::doc_path::resolve(file).ok().and_then(|p| p.to_str().map(str::to_owned)) else { return Ok(None) };
            q["file"] = json!(path);
            resolved = q;
            &resolved
        }
        None => p,
    };
    let mut out = surf.clone();
    if kind == "replaceColor" {
        let Ok((c, fuzz, h, sat, l)) = replace_color_params("image.adjustments.replaceColor", p, [0.0, 0.0, 0.0, 1.0]) else { return Ok(None) };
        process_surface(&mut out, None, &mut |px, _| {
            tone::replace_color(px, [c[0], c[1], c[2]], fuzz, h, sat, l);
        })?;
    } else if kind == "desaturate" {
        let mode = surf.format().mode;
        if masked {
            // Partly covered pixels keep the existing Hue/Saturation result, as a selection does for the command.
            if crate::pixels::adjust_surface(&mut out, &super::table::image::image_menu::desaturate_adjustment(), None, mode).is_err() {
                return Ok(None);
            }
        } else {
            // A budget refusal leaves the filter unsupported; allocation and read failures are errors.
            match desaturate_surface(&mut out, mode) {
                Ok(()) => {}
                Err(DesaturateError::Refused(_)) => return Ok(None),
                Err(DesaturateError::Failed(e)) => return Err(e),
            }
        }
    } else if kind == "equalize" {
        // A smart object's placed surface is in the document's pixel format, so its depth is the document's.
        let depth = surf.format().sample;
        process_surface(&mut out, None, &mut |px, area| {
            let width = area.width() as usize;
            let cover =
                (0..px.len()).map(|i| histogram_mask.map_or(1.0, |m| m.value(area.x0 + (i % width) as i32, area.y0 + (i / width) as i32))).collect::<Vec<_>>();
            crate::extra_cmds::equalize_pixels(px, &cover, depth);
        })?;
    } else if kind == "shadowsHighlights" {
        let sh = shadows_highlights_render_params(p);
        process_surface(&mut out, None, &mut |px, r| tone::shadows_highlights(px, r.width() as usize, r.height() as usize, &sh))?;
    } else {
        let mode = surf.format().mode;
        let Ok(adj) = crate::adjust_params::from_params(kind, p, None, mode).map(crate::adjust_params::image_adjustment) else { return Ok(None) };
        if crate::pixels::adjust_surface_with_profile(&mut out, &adj, None, mode, icc).is_err() {
            return Ok(None);
        }
    }
    out.prune();
    Ok(Some(out))
}

/// The document profile whose tone curve an adjustment on a surface follows, as the compositor takes it: a Duotone
/// document's surfaces are grayscale ones, but its adjustments keep the default curve.
pub(crate) fn tone_profile(doc: &Document) -> Option<&std::sync::Arc<Vec<u8>>> {
    doc.icc_profile.as_ref().filter(|_| doc.mode == photocraft_color::ColorMode::Grayscale)
}

/// Image › Adjustments › Shadows/Highlights's id.
pub(crate) const SHADOWS_HIGHLIGHTS_ID: &str = "image.adjustments.shadowsHighlights";
/// The reference application's alert for Shadows/Highlights on a document or target it refuses.
pub(crate) const SHADOWS_HIGHLIGHTS_UNAVAILABLE: &str = "The command \"Shadows/Highlights\" is not currently available.";
/// The reference application's alert for Shadows/Highlights on an empty pixel layer.
pub(crate) const SHADOWS_HIGHLIGHTS_EMPTY: &str = "Could not complete the Shadows/Highlights command because the active layer is empty.";

/// Shadows/Highlights's precondition with no params: the Channels panel's target, as
/// [`shadows_highlights_enabled_with`] checks it, else [`has_adjustable`].
pub(crate) fn shadows_highlights_enabled(s: &Session) -> std::result::Result<(), String> {
    let p = crate::channel_cmds::inject_target(s, SHADOWS_HIGHLIGHTS_ID, Value::Null);
    shadows_highlights_enabled_with(s, &p).unwrap_or_else(|| has_adjustable(s))
}

/// Shadows/Highlights's precondition for a call with `p`, its target filled in from the Channels
/// panel, as the reference application has it (#26564): greyed in 32-bit RGB, Indexed Color and
/// Multichannel documents, on a hidden pixel layer and with several layers selected; otherwise
/// [`has_adjustable`]'s (which already refuses type layers, groups and locked pixels). An alpha
/// channel or Quick Mask target keeps [`has_adjustable`] alone; `None` for a layer mask or a filter
/// mask, which keep their own checks. A layer inside a hidden group, a hidden smart object, 32-bit
/// Grayscale, Bitmap and Duotone keep today's behaviour (not measured).
pub(crate) fn shadows_highlights_enabled_with(s: &Session, p: &Value) -> Option<std::result::Result<(), String>> {
    use crate::channel_cmds::Target;
    use photocraft_color::{ColorMode, SampleType};
    let d = s.active()?;
    match crate::channel_cmds::target_of(p) {
        Target::Mask | Target::FilterMask => None,
        Target::Alpha(_) | Target::QuickMask => Some(has_adjustable(s)),
        Target::Pixels => {
            let rgb32 = d.doc.mode == ColorMode::Rgb && d.doc.depth == SampleType::F32;
            if rgb32 || matches!(d.doc.mode, ColorMode::Indexed | ColorMode::Multichannel) || d.selected_layers().len() > 1 {
                return Some(Err(SHADOWS_HIGHLIGHTS_UNAVAILABLE.into()));
            }
            let layer = crate::commands::layer_param(s, p).ok().and_then(|id| d.doc.layer(id));
            let hidden = layer.is_some_and(|l| !l.visible && matches!(l.content, LayerContent::Raster(_)));
            Some(if hidden { Err(SHADOWS_HIGHLIGHTS_UNAVAILABLE.into()) } else { has_adjustable(s) })
        }
    }
}

/// Why Shadows/Highlights with `p` (its target filled in) must stop before it edits anything
/// (#26564): [`shadows_highlights_enabled_with`]'s refusals, or an empty pixel layer. Also run before
/// a floating selection is dropped (`Session::admit`), so a refusal leaves the float in place.
pub(crate) fn shadows_highlights_refusal(s: &Session, p: &Value) -> Result<()> {
    if let Some(Err(why)) = shadows_highlights_enabled_with(s, p) {
        return Err(EngineError::Disabled(SHADOWS_HIGHLIGHTS_ID.into(), why));
    }
    if crate::channel_cmds::target_of(p) != crate::channel_cmds::Target::Pixels {
        return Ok(());
    }
    let id = crate::commands::layer_param(s, p)?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let layer = d.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    if let LayerContent::Raster(surface) = &layer.content
        // Without alpha, even a zero-valued tileless default is opaque image content.
        && surface.format().alpha
        && !has_visible_pixels(surface, d.doc.bounds())?
    {
        return Err(EngineError::Other(SHADOWS_HIGHLIGHTS_EMPTY.into()));
    }
    Ok(())
}

fn shadows_highlights(s: &mut Session, p: &Value) -> Result<Value> {
    shadows_highlights_refusal(s, p)?;
    if adjust_as_smart_filter(s, "shadowsHighlights", "Shadows/Highlights", p)? {
        return Ok(Value::Null);
    }
    let sh = shadows_highlights_render_params(p);
    rgba_edit(s, "Shadows/Highlights", p, move |px, r| tone::shadows_highlights(px, r.width() as usize, r.height() as usize, &sh))
}

/// Only rendering uses the wider script ranges. Other readers keep the dialog limits.
fn shadows_highlights_render_params(p: &Value) -> ShadowsHighlights {
    let dialog = shadows_highlights_params(p);
    ShadowsHighlights {
        color: num(p, "color", dialog.color).clamp(-300.0, 300.0),
        black_clip: num(p, "blackClip", dialog.black_clip).clamp(0.0, 100.0),
        white_clip: num(p, "whiteClip", dialog.white_clip).clamp(0.0, 100.0),
        ..dialog
    }
}

fn shadows_highlights_params(p: &Value) -> ShadowsHighlights {
    let d = ShadowsHighlights::default();
    ShadowsHighlights {
        shadow_amount: num(p, "shadowAmount", d.shadow_amount).clamp(0.0, 100.0),
        shadow_tone: num(p, "shadowTone", d.shadow_tone).clamp(0.0, 100.0),
        shadow_radius: num(p, "shadowRadius", d.shadow_radius).clamp(0.0, 2500.0),
        highlight_amount: num(p, "highlightAmount", d.highlight_amount).clamp(0.0, 100.0),
        highlight_tone: num(p, "highlightTone", d.highlight_tone).clamp(0.0, 100.0),
        highlight_radius: num(p, "highlightRadius", d.highlight_radius).clamp(0.0, 2500.0),
        color: num(p, "color", d.color).clamp(-100.0, 100.0),
        midtone: num(p, "midtone", d.midtone).clamp(-100.0, 100.0),
        black_clip: num(p, "blackClip", d.black_clip).clamp(0.0, 50.0),
        white_clip: num(p, "whiteClip", d.white_clip).clamp(0.0, 50.0),
    }
}

fn replace_color_params(cmd: &str, p: &Value, default_color: [f32; 4]) -> Result<([f32; 4], f32, f32, f32, f32)> {
    match given(p, "color") {
        None => {}
        Some(Value::String(s)) if crate::commands::parse_hex(s).is_some() => {}
        Some(Value::Array(a)) if (3..=4).contains(&a.len()) && a.iter().all(Value::is_number) => {}
        Some(_) => return Err(bad(cmd, "`color` must be a hex colour or an array of 3 or 4 finite numbers")),
    }
    let c = crate::commands::color_param(cmd, p, "color", default_color)?;
    let fuzz = num(p, "fuzziness", 40.0).clamp(0.0, 200.0);
    let (h, sat, l) = (num(p, "hue", 0.0).clamp(-180.0, 180.0), num(p, "saturation", 0.0).clamp(-100.0, 100.0), num(p, "lightness", 0.0).clamp(-100.0, 100.0));
    Ok((c, fuzz, h, sat, l))
}

fn replace_color(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = REPLACE_COLOR_ID;
    replace_color_refusal(s, p)?;
    let localized_requested = p.get("localized").and_then(Value::as_bool).unwrap_or(false);
    // Only the smart object's own pixels are restricted: a mask, alpha channel or Quick Mask over
    // it edits as for any layer.
    let on_smart = smart_pixel_target(s, p)?.is_some();
    // Recorded Lab bounds use native profile matching and edit pixels in place; ordinary RGB
    // samples keep their existing path. A smart object has no pixels to edit that way.
    if on_smart && (p.get("labMinimum").is_some() || p.get("labMaximum").is_some()) {
        return Err(bad(CMD, "Lab bounds require a pixel layer, not a smart object"));
    }
    if let Some(result) = replace_color_range::apply(s, p)? {
        return Ok(result);
    }
    if localized_requested && on_smart {
        return Err(bad(CMD, "Localized Color Clusters are not available as a smart filter yet"));
    }
    // Several samples (Add/Subtract from Sample) edit pixels through Color Range's matcher; the
    // smart filter replays one colour only, so recording it would silently drop the extra samples.
    if on_smart {
        let multi = p.get("points").and_then(Value::as_array).is_some_and(|a| a.len() > 1);
        let subtracted = p.get("subtractPoints").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
        if multi || subtracted {
            return Err(bad(CMD, "Add/Subtract from Sample are not available as a smart filter yet"));
        }
    }
    let (c, _, h, sat, l) = replace_color_params(CMD, p, s.tools.foreground)?;
    if !localized_requested {
        // Resolve and validate before recording, including the null foreground fallback.
        let mut q = Value::Object(p.as_object().cloned().unwrap_or_default());
        if let Value::Object(m) = &mut q {
            m.insert("color".into(), json!(c));
        }
        if adjust_as_smart_filter(s, "replaceColor", "Replace Color", &q)? {
            return Ok(Value::Null);
        }
    }
    let matcher = ReplaceColorMatch::new(s, p)?;
    replace_color_rgba_edit(s, p, move |px, r| {
        let mask = matcher.coverage(px, r.width() as usize, 1.0, [r.x0 as f32, r.y0 as f32]);
        tone::replace_color_masked(px, &mask, h, sat, l);
    })
}

/// Which pixels Replace Color changes, and how much (0..1), for its RGB-sample params: what the
/// command applies and what its dialog's Selection thumbnail shows (#6281). Recorded Lab bounds
/// (`labMinimum` / `labMaximum`, from `.atn` playback) take `replace_color_range` and are refused.
pub enum ReplaceColorMatch {
    /// One colour, matched everywhere.
    Single { color: [f32; 3], fuzziness: f32 },
    /// Localized Color Clusters: one colour by its own colour rule, the same everywhere in the
    /// image (#26049).
    Localized { color: [f32; 3], fuzziness: f32 },
    /// Several samples (Add to Sample / Subtract from Sample, #6280), through Select › Color
    /// Range's matcher.
    Samples(crate::selection_cmds::ColorRangeSamples),
}

impl ReplaceColorMatch {
    pub fn new(s: &Session, p: &Value) -> Result<Self> {
        const CMD: &str = "image.adjustments.replaceColor";
        if p.get("labMinimum").is_some() || p.get("labMaximum").is_some() {
            return Err(bad(CMD, "recorded Lab bounds have no sample-based match"));
        }
        let (c, fuzziness, ..) = replace_color_params(CMD, p, s.tools.foreground)?;
        let color = [c[0], c[1], c[2]];
        // Localized Color Clusters changes how the colour matches, not where (#26049): no distance fade from the
        // clicked points, and a `range` from an old recording is accepted and ignored.
        let points = sample_points(p).map_err(|m| bad(CMD, m))?;
        // Several samples (Add to Sample / Subtract from Sample, #6280): the colours match as
        // Select › Color Range's do for the same clicks, through its own matcher.
        // A malformed `subtractPoints` is refused here, as malformed `points` are, rather than read as
        // no subtraction by the single-colour path.
        let subtracted = match p.get("subtractPoints") {
            None => false,
            Some(v) => !v.as_array().ok_or_else(|| bad(CMD, "`subtractPoints` must be [[x, y], …]"))?.is_empty(),
        };
        if subtracted || points.len() > 1 {
            let mut q = json!({"points": p.get("points").cloned().unwrap_or(Value::Array(Vec::new())), "fuzziness": fuzziness});
            // With no Add samples, the subtraction starts from the dialog's From colour, not the
            // foreground; with them, the samples alone span the range, as in Color Range.
            // Forwarded as resolved (a `null` or missing colour is the foreground), as RGB 0..1.
            if points.is_empty() {
                q["color"] = json!(color);
            }
            // Localized Color Clusters has no spatial part here (#26049): several samples keep their colour match without
            // Color Range's distance fade, so `localized` and `range` stay behind.
            for key in ["subtractPoints", "order"] {
                if let Some(v) = p.get(key) {
                    q[key] = v.clone();
                }
            }
            let samples = crate::selection_cmds::ColorRangeSamples::new(s, &q).map_err(|e| bad(CMD, e.to_string()))?;
            return Ok(Self::Samples(samples));
        }
        // With or without a clicked point (#26047), Localized Color Clusters matches `color` (default: foreground) by its
        // own colour rule, the same everywhere in the image (#26049).
        if p.get("localized").and_then(Value::as_bool).unwrap_or(false) {
            return Ok(Self::Localized { color, fuzziness });
        }
        Ok(Self::Single { color, fuzziness })
    }

    /// Coverage of a rectangle of straight RGBA pixels, `width` wide. `scale` is the document
    /// pixels one input pixel stands for (1 for the document itself, more for a thumbnail);
    /// `origin` is the rectangle's top left in document pixels.
    pub fn coverage(&self, px: &[[f32; 4]], width: usize, scale: f32, origin: [f32; 2]) -> Vec<f32> {
        let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
        match self {
            Self::Single { color, fuzziness } => photocraft_algo::selection::color_range(px, *color, *fuzziness),
            Self::Localized { color, fuzziness } => tone::replace_color_localized_mask(px, *color, *fuzziness),
            Self::Samples(samples) => samples.coverage(px, width, scale, origin),
        }
    }
}

/// The `points` of a command (`[[x, y], …]` in document pixels), or a message saying what is wrong.
fn sample_points(p: &Value) -> std::result::Result<Vec<(f32, f32)>, String> {
    let Some(pts) = p.get("points") else { return Ok(Vec::new()) };
    let pts = pts.as_array().ok_or("`points` must be [[x, y], …]")?;
    pts.iter()
        .map(|pt| {
            pt.as_array()
                .and_then(|a| match a.as_slice() {
                    [x, y] => Some((x.as_f64()? as f32, y.as_f64()? as f32)),
                    _ => None,
                })
                .filter(|(x, y)| x.is_finite() && y.is_finite())
                .ok_or_else(|| format!("bad point {pt} in `points` (want [x, y])"))
        })
        .collect()
}

/// Straight RGBA pixels and an optional coverage mask for a document's layer (or its composite).
/// Pixels plus an optional coverage mask.
type Sample = (Vec<[f32; 4]>, Option<Vec<f32>>);

/// `layer` of `doc` drawn alone, for reading its colours. A 32-bit document's samples are linear,
/// and a Light layer in it draws only in 8 and 16-bit RGB: only a render that knows the document
/// can tell.
pub(crate) fn layer_alone(doc: &Document, layer: &photocraft_doc::Layer, area: photocraft_geom::Rect) -> photocraft_compose::Buffer {
    if doc.depth == photocraft_color::SampleType::F32 || crate::adjust_params::holds_light_layer(std::slice::from_ref(layer)) {
        photocraft_compose::render_layer_in(doc, layer, area)
    } else {
        photocraft_compose::render_layer(layer, area)
    }
}

fn stats_pixels(doc: &Document, layer: Option<u64>, use_selection: bool) -> Result<Sample> {
    let area = doc.bounds();
    // Straight RGBA (16 B a pixel), and with the selection a coverage mask (4 B), over the whole
    // canvas: refused past the working budget before anything is rendered.
    let mask_bytes = if use_selection && doc.selection.is_some() { 4 } else { 0 };
    crate::allocation::check_dense(area, 16 + mask_bytes, "reading the image's colours")?;
    let px: Vec<[f32; 4]> = match layer {
        Some(id) => {
            let l = doc.layer(photocraft_doc::LayerId(id)).ok_or(EngineError::NoLayer(photocraft_doc::LayerId(id)))?;
            if !l.visible
                && matches!(l.content, LayerContent::Raster(_))
                && l.mask.is_none()
                && l.vector_mask.is_none()
                && l.effects.items.is_empty()
                && doc.path_of(l.id).is_some_and(|path| path.split_last().is_some_and(|(_, parents)| doc.shown_at(parents)))
            {
                // Match Color explicitly samples a hidden pixel source with visible ancestors. Render a
                // clone so the source document's visibility/history/revision remain untouched.
                let mut source = l.clone();
                source.visible = true;
                layer_alone(doc, &source, area).into_px()
            } else {
                layer_alone(doc, l, area).into_px()
            }
        }
        None => photocraft_compose::flatten(doc).into_px(),
    };
    let mask = doc.selection.as_ref().filter(|_| use_selection).map(|sel| photocraft_algo::selection::mask_from_surface(Some(sel), area));
    Ok((px, mask))
}

pub(crate) const MATCH_COLOR_ID: &str = "image.adjustments.matchColor";

/// Largest image statistics file read: the statistics are 54 bytes and the extra block after the thumbnail 53, the rest a small thumbnail.
const MAX_STATISTICS_BYTES: u64 = 1 << 20;
/// The TIFF Software value of the thumbnail in a statistics file this application wrote.
const STATISTICS_SOFTWARE: &[u8] = b"PhotoCraft\0";

/// The thumbnail of a statistics file: a little-endian TIFF, 128 x 64, 8-bit RGB, Deflate-compressed, filled with
/// the mean colour, and marked with [`STATISTICS_SOFTWARE`].
fn statistics_thumbnail(mean: [f32; 3]) -> Result<Vec<u8>> {
    use std::io::Write as _;
    const SIZE: (u16, u16) = (128, 64);
    let rgb = photocraft_color::convert::lab_to_srgb(mean).map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    let mut deflate = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    let io = |e: std::io::Error| EngineError::Other(e.to_string());
    deflate.write_all(&rgb.repeat(usize::from(SIZE.0) * usize::from(SIZE.1))).map_err(io)?;
    let strip = deflate.finish().map_err(io)?;
    let strip_len = u32::try_from(strip.len()).map_err(|e| EngineError::Other(e.to_string()))?;
    // Header (8 bytes), then the directory of 11 entries (2 + 11 * 12 + 4 bytes), then the values that do not
    // fit an entry: the three bit depths, the Software text, and the strip.
    const BITS_AT: u32 = 8 + 2 + 11 * 12 + 4;
    const SOFTWARE_AT: u32 = BITS_AT + 6;
    const STRIP_AT: u32 = SOFTWARE_AT + 12;
    const SHORT: u16 = 3;
    const LONG: u16 = 4;
    const ASCII: u16 = 2;
    let entries: [(u16, u16, u32, u32); 11] = [
        (256, SHORT, 1, u32::from(SIZE.0)),
        (257, SHORT, 1, u32::from(SIZE.1)),
        (258, SHORT, 3, BITS_AT),
        (259, SHORT, 1, 8),
        (262, SHORT, 1, 2),
        (273, LONG, 1, STRIP_AT),
        (277, SHORT, 1, 3),
        (278, SHORT, 1, u32::from(SIZE.1)),
        (279, LONG, 1, strip_len),
        (284, SHORT, 1, 1),
        (305, ASCII, STATISTICS_SOFTWARE.len() as u32, SOFTWARE_AT),
    ];
    let mut out = Vec::with_capacity(STRIP_AT as usize + strip.len());
    out.extend_from_slice(b"II");
    out.extend_from_slice(&42u16.to_le_bytes());
    out.extend_from_slice(&8u32.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    for (tag, kind, count, value) in entries {
        out.extend_from_slice(&tag.to_le_bytes());
        out.extend_from_slice(&kind.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(&0u32.to_le_bytes());
    for _ in 0..3 {
        out.extend_from_slice(&8u16.to_le_bytes());
    }
    out.extend_from_slice(STATISTICS_SOFTWARE);
    out.resize(STRIP_AT as usize, 0);
    out.extend_from_slice(&strip);
    Ok(out)
}

/// Whether a statistics file's thumbnail carries [`STATISTICS_SOFTWARE`]: the file was written by this application,
/// so its 48 statistics bytes mean what [`tone::LabStatsFile`] reads them as.
fn statistics_are_ours(thumbnail: &[u8]) -> bool {
    let u16_at = |at: usize| thumbnail.get(at..at.checked_add(2)?).map(|b| usize::from(b[0]) | usize::from(b[1]) << 8);
    let u32_at = |at: usize| Some(u16_at(at)? | u16_at(at.checked_add(2)?)? << 16);
    let software = || {
        if thumbnail.get(..4)? != b"II\x2a\0" {
            return None;
        }
        let directory = u32_at(4)?;
        let first = directory.checked_add(2)?;
        (0..u16_at(directory)?).map(|i| first + i * 12).find(|at| u16_at(*at) == Some(305)).and_then(|at| {
            let start = u32_at(at.checked_add(8)?)?;
            thumbnail.get(start..start.checked_add(u32_at(at.checked_add(4)?)?)?)
        })
    };
    software() == Some(STATISTICS_SOFTWARE)
}

/// The statistics file a Match Color call names: `statisticsData` (the file's bytes as base64), else a `source`
/// that is a path. `None` when the call names neither.
pub(crate) fn statistics_file(cmd: &str, p: &Value) -> Result<Option<tone::LabStatsFile>> {
    let bytes = match (p.get("statisticsData"), p.get("source")) {
        (Some(Value::String(data)), _) => return decode_statistics_data(data).map(Some).map_err(|e| bad(cmd, e)),
        (Some(data), _) if !data.is_null() => return Err(bad(cmd, "`statisticsData` must be a statistics file's bytes as base64")),
        (_, Some(Value::String(path))) => {
            crate::allocation::read_file_within(path, MAX_STATISTICS_BYTES).map_err(|e| bad(cmd, format!("cannot read the statistics file {path}: {e}")))?
        }
        _ => return Ok(None),
    };
    read_statistics_file(&bytes).map(Some).map_err(|e| bad(cmd, e))
}

/// The image statistics file in the base64 text `data` (the command's `statisticsData`), or why Match Color cannot
/// use it. Text longer than the largest statistics file read from a path is refused before it is decoded.
pub fn decode_statistics_data(data: &str) -> std::result::Result<tone::LabStatsFile, String> {
    if data.len() as u64 > MAX_STATISTICS_BYTES.div_ceil(3) * 4 {
        return Err("`statisticsData` is larger than a statistics file can be".into());
    }
    let bytes = photocraft_paint::tile::b64_decode(data).ok_or("`statisticsData` is not base64")?;
    read_statistics_file(&bytes)
}

/// The image statistics file in `bytes`, or why Match Color cannot use them: for a host that checks a picked file
/// before it offers it as the source.
pub fn read_statistics_file(bytes: &[u8]) -> std::result::Result<tone::LabStatsFile, String> {
    let file = tone::LabStatsFile::from_bytes(bytes).map_err(|e| e.to_string())?;
    // The layout of files from other applications is not decoded (#25768): reading one as ours would match to
    // colours it does not describe.
    if !statistics_are_ours(&file.thumbnail) {
        return Err("statistics files written by other applications cannot be read yet".into());
    }
    Ok(file)
}

/// The `saveStatistics` of a Match Color call that saves statistics instead of matching.
fn statistics_destination(p: &Value) -> Option<&Value> {
    p.get("saveStatistics").filter(|to| !to.is_null() && **to != Value::Bool(false))
}

/// Whether the Match Color call `p` is a Save Statistics: it reads its source and changes no document, so it drops
/// no floating selection.
pub(crate) fn saves_statistics(p: &Value) -> bool {
    statistics_destination(p).is_some()
}

/// Whether the Match Color call `p` saves the statistics of another open document (`source` is a document index):
/// it reads only that document, so the target's active layer need not hold pixels.
pub(crate) fn saves_document_statistics(p: &Value) -> bool {
    saves_statistics(p) && p.get("source").and_then(Value::as_i64).is_some_and(|i| i >= 0)
}

/// Save Statistics: the statistics of the Match Color source `p` names (the target layer when the source is None)
/// as a statistics file, written to the path `to` or, for `true`, answered as base64 `data`. Changes no pixels.
///
/// The active document is read as a match would see it: with a floating selection dropped in place, though the
/// piece itself stays floating.
fn save_match_color_statistics(s: &Session, cmd: &str, p: &Value, to: &Value) -> Result<Value> {
    let path = match to {
        Value::Bool(true) => None,
        Value::String(path) if !path.trim().is_empty() => Some(path),
        _ => return Err(bad(cmd, "`saveStatistics` must be a file path, or true to get the file's bytes")),
    };
    // A file named either way is the source already: there is no document to measure.
    if p.get("statisticsData").is_some_and(|data| !data.is_null()) {
        return Err(bad(cmd, "the source is a statistics file already"));
    }
    let (state, layer) = match p.get("source") {
        Some(Value::String(_)) => return Err(bad(cmd, "the source is a statistics file already")),
        Some(source) if source.as_i64().is_some_and(|i| i >= 0) => {
            let i = source.as_u64().and_then(|i| usize::try_from(i).ok()).unwrap_or(usize::MAX);
            let state: &crate::DocState = s.documents().get(i).ok_or_else(|| bad(cmd, format!("no document {i}")))?;
            (state, p.get("sourceLayer").and_then(Value::as_u64))
        }
        _ => (s.active().ok_or(EngineError::NoDocument)?, Some(crate::commands::layer_param(s, p)?.0)),
    };
    let dropped = if s.active().is_some_and(|active| std::ptr::eq(active, state)) { crate::float_cmds::dropped_document(state)? } else { None };
    let doc = dropped.as_ref().unwrap_or(&state.doc);
    // One render serves both sets. A selection that covers no opaque pixel stores no second set, as a source
    // without a selection does: the whole-layer statistics are still the source's.
    let (px, mask) = stats_pixels(doc, layer, true)?;
    let whole = tone::lab_stats(&px, None).ok_or_else(|| bad(cmd, "the source has no opaque pixels"))?;
    let selection = mask.and_then(|mask| tone::lab_stats(&px, Some(&mask)));
    let file = tone::LabStatsFile {
        whole,
        selection,
        thumbnail: statistics_thumbnail(whole.mean)?,
        eight_bit: doc.depth == photocraft_color::SampleType::U8,
        eight_bit_rgb: is_eight_bit_rgb(doc),
    };
    let bytes = file.to_bytes().ok_or_else(|| bad(cmd, "the statistics thumbnail is too large"))?;
    match path {
        Some(path) => {
            super::file_cmds::write_file(path, &bytes)?;
            Ok(json!({"path": path, "selection": selection.is_some()}))
        }
        None => Ok(json!({"data": photocraft_paint::tile::b64_encode(&bytes), "selection": selection.is_some()})),
    }
}

/// The only document format Color Intensity and Neutralize were measured on (#25759, #25762).
fn is_eight_bit_rgb(doc: &Document) -> bool {
    doc.mode == photocraft_color::ColorMode::Rgb && doc.depth == photocraft_color::SampleType::U8
}

fn match_color(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = MATCH_COLOR_ID;
    if let Some(to) = statistics_destination(p) {
        return save_match_color_statistics(s, CMD, p, to);
    }
    // The reference application was measured on the composite pixels of an 8-bit RGB document only
    // (#25762, #25759). Other formats, and a colour-component target (explicit or from the Channels
    // panel), keep the Lab path.
    let eight_bit_rgb = crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels
        && matches!(crate::color_channels::target(s, p), Ok(None))
        && s.active().is_some_and(|d| is_eight_bit_rgb(&d.doc));
    let mut o = MatchColor {
        luminance: num(p, "luminance", 100.0).clamp(1.0, 200.0),
        intensity: num(p, "intensity", 100.0).clamp(1.0, 200.0),
        fade: num(p, "fade", 0.0).clamp(0.0, 100.0),
        neutralize: p.get("neutralize").and_then(Value::as_bool).unwrap_or(false),
        eight_bit_rgb,
    };
    let use_selection = p.get("useSelectionInSource").and_then(Value::as_bool).unwrap_or(false);
    let mut source_sel = false;
    let mut source_eight_bit_rgb = true;
    // A statistics file stands in for the source document: it is read and checked before anything changes.
    let source = match statistics_file(CMD, p)? {
        Some(file) => {
            source_sel = use_selection && file.selection.is_some();
            // A file without the extra block knows neither: it matches with the Lab transfer.
            source_eight_bit_rgb = file.eight_bit_rgb;
            Some((file.stats(use_selection), file.eight_bit))
        }
        None => match p.get("source").and_then(Value::as_i64) {
            Some(i) if i >= 0 => {
                let d = s.documents().get(i as usize).ok_or_else(|| bad(CMD, format!("no document {i}")))?;
                let layer = p.get("sourceLayer").and_then(Value::as_u64);
                let (px, mask) = stats_pixels(&d.doc, layer, use_selection)?;
                source_sel = mask.is_some();
                source_eight_bit_rgb = is_eight_bit_rgb(&d.doc);
                let stats = tone::lab_stats(&px, mask.as_deref()).ok_or_else(|| bad(CMD, "the source has no opaque pixels"))?;
                Some((stats, d.doc.depth == photocraft_color::SampleType::U8))
            }
            _ => None,
        },
    };
    // Nor was a source of another depth or colour mode measured with Color Intensity or Neutralize.
    o.eight_bit_rgb &= source_eight_bit_rgb;
    // The opponent-space transfer is measured on 8-bit documents only (#25763); 16- and 32-bit
    // sources or targets keep the Lab transfer.
    let target_8bit = s.active().is_some_and(|d| d.doc.depth == photocraft_color::SampleType::U8);
    // Source "None" with default options matches the image to its own statistics: a no-op, as in
    // Photoshop (Neutralize / Luminance / Color Intensity still act).
    // Target statistics: the layer itself, restricted to the selection when asked.
    let target_sel = p.get("useSelectionInTarget").and_then(Value::as_bool).unwrap_or(false);
    let sel = s.active().and_then(|d| d.doc.selection.clone());
    // Ignore Selection when Applying Adjustment (#25767): the whole layer changes, as with no
    // selection; the statistics above still follow Use Selection in Target.
    let in_selection = !p.get("ignoreSelection").and_then(Value::as_bool).unwrap_or(false);
    // Color Intensity was also measured without a selection only; everything else keeps the plain
    // Lab multiply. The target selection counts only where it is used: it limits which pixels
    // change (unless ignored) or it supplies the target statistics.
    let target_selected = sel.is_some() && (in_selection || target_sel);
    let transfer = if o.eight_bit_rgb && !target_selected && !source_sel { tone::match_color } else { tone::match_color_unmeasured };
    rgba_edit_in(s, "Match Color", p, in_selection, move |px, r| {
        let mask: Option<Vec<f32>> = sel.as_ref().filter(|_| target_sel).map(|sel| photocraft_algo::selection::mask_from_surface(Some(sel), r));
        let Some(target) = tone::lab_stats(px, mask.as_deref()) else {
            return;
        };
        match &source {
            Some((source, true)) if target_8bit && o.source_transfer_measured() => tone::match_color_to_source(px, &target, source, &o),
            _ => transfer(px, &target, source.as_ref().map(|(stats, _)| stats), &o),
        }
    })
}

fn hdr_toning_curve(p: &Value) -> Result<Vec<HdrCurvePoint>> {
    const CMD: &str = "image.adjustments.hdrToning";
    // One point per 8-bit input level is enough even for a fully sampled curve.
    // Fractional coordinates and the caller's point order are still accepted.
    const MAX_CURVE_POINTS: usize = 256;
    let Some(curve) = p.get("curve") else { return Ok(Vec::new()) };
    let points = curve.as_array().ok_or_else(|| bad(CMD, "curve must be an array of [input, output] pairs"))?;
    if points.len() > MAX_CURVE_POINTS {
        return Err(bad(CMD, format!("curve must have at most {MAX_CURVE_POINTS} points")));
    }
    points
        .iter()
        .enumerate()
        .map(|(index, point)| {
            let (input, output) = match point.as_array().map(Vec::as_slice) {
                Some([input, output]) => (input, output),
                _ => return Err(bad(CMD, format!("curve[{index}] must be an [input, output] pair"))),
            };
            let coordinate = |v: &Value, axis: &str| {
                v.as_f64()
                    .filter(|v| (0.0..=255.0).contains(v))
                    .map(|v| v as f32 / 255.0)
                    .ok_or_else(|| bad(CMD, format!("curve[{index}] {axis} must be a finite number in 0..=255")))
            };
            // This command's pairs retain their existing straight-line interpolation.
            Ok(HdrCurvePoint { input: coordinate(input, "input")?, output: coordinate(output, "output")?, corner: true })
        })
        .collect()
}

fn hdr_toning(s: &mut Session, p: &Value) -> Result<Value> {
    let d = HdrToning::default();
    let mut h = HdrToning {
        radius: num(p, "radius", d.radius).clamp(1.0, 500.0),
        strength: num(p, "strength", d.strength).clamp(0.1, 4.0),
        gamma: num(p, "gamma", d.gamma).clamp(0.01, 9.99),
        exposure: num(p, "exposure", d.exposure).clamp(-5.0, 5.0),
        detail: num(p, "detail", d.detail).clamp(-100.0, 300.0),
        shadow: num(p, "shadow", d.shadow).clamp(-100.0, 100.0),
        highlight: num(p, "highlight", d.highlight).clamp(-100.0, 100.0),
        vibrance: num(p, "vibrance", d.vibrance).clamp(-100.0, 100.0),
        saturation: num(p, "saturation", d.saturation).clamp(-100.0, 100.0),
        curve: Vec::new(),
    };
    // The Method menu (#14725): Local Adaptation uses every control above, Exposure and Gamma
    // only those two, the other two none.
    let method = match given(p, "method") {
        None => {
            h.curve = hdr_toning_curve(p)?;
            ToneMethod::LocalAdaptation(h)
        }
        Some(v) => match v.as_str() {
            Some("localAdaptation") => {
                h.curve = hdr_toning_curve(p)?;
                ToneMethod::LocalAdaptation(h)
            }
            Some("exposureGamma") => ToneMethod::ExposureGamma { exposure: h.exposure, gamma: h.gamma },
            Some("highlightCompression") => ToneMethod::HighlightCompression,
            Some("equalizeHistogram") => ToneMethod::EqualizeHistogram,
            _ => {
                return Err(bad(
                    "image.adjustments.hdrToning",
                    format!("method must be one of exposureGamma, highlightCompression, equalizeHistogram, localAdaptation (got {v})"),
                ));
            }
        },
    };
    // Like Photoshop, HDR Toning flattens the image first (one history step).
    let edit = move |doc: &mut Document, active: &mut Option<photocraft_doc::LayerId>, _: &crate::jobs::JobCtx| {
        let buf = photocraft_compose::flatten(doc).over_background([1.0, 1.0, 1.0]);
        let (w, hgt) = (buf.rect.width() as usize, buf.rect.height() as usize);
        let mut px = buf.into_px();
        photocraft_algo::hdr::tone_document(&mut px, w, hgt, &method);
        let fmt = doc.pixel_format();
        let data: Vec<f32> = px.iter().flat_map(|q| photocraft_raster::from_rgba(&fmt, *q)).collect();
        let mut bg = Layer::raster("Background", fmt);
        bg.locks.transparency = true;
        bg.locks.position = true;
        crate::pixels_mut(&mut bg)?.write_region(doc.bounds(), &data);
        *active = Some(bg.id);
        doc.layers = vec![bg].into();
        doc.selection = None;
        Ok(())
    };
    crate::jobs::edit_job(s, "HDR Toning", edit, |()| Value::Null)
}

/// The Color Lookup built-ins (id, label) for UIs and agents.
fn list_looks(_: &mut Session, _: &Value) -> Result<Value> {
    Ok(json!(craft_cms::lutfile::BUILTIN.iter().map(|(id, label)| json!({"id": id, "label": label})).collect::<Vec<_>>()))
}

macro_rules! spec {
    ($id:literal, $label:literal, [$($m:literal),*], $params:literal, $en:expr, $run:expr) => {
        CommandSpec { id: $id, label: $label, menu: &[$($m),*], shortcut: None, params: $params, enabled: $en, run: $run, journal: true }
    };
}

pub fn specs() -> Vec<CommandSpec> {
    let [save_shadows_highlights, load_shadows_highlights] = shadows_highlights_shh::specs();
    vec![
        spec!(
            "image.adjustments.shadowsHighlights",
            "Shadows/Highlights…",
            ["Image", "Adjustments"],
            r##"{"shadowAmount":0..100=35,"shadowTone":0..100=50,"shadowRadius":0..2500=30,"highlightAmount":0..100=0,"highlightTone":0..100=50,"highlightRadius":0..2500=30,"color":-100..100=20,"midtone":-100..100=0,"blackClip":0..50=0.01,"whiteClip":0..50=0.01}"##,
            shadows_highlights_enabled,
            shadows_highlights
        ),
        save_shadows_highlights,
        load_shadows_highlights,
        spec!(
            "image.adjustments.replaceColor",
            "Replace Color…",
            ["Image", "Adjustments"],
            r##"{"localized":bool=false,"color":color,"fuzziness":0..200=40,"range":0..100=100,"hue":-180..180=0,"saturation":-100..100=0,"lightness":-100..100=0,"points":[[x,y],…]?,"subtractPoints":[[x,y],…]?,"order":["+"|"-",…]?,"labMinimum":[L,a,b]?,"labMaximum":[L,a,b]?} (Lab bounds: a finite ordered D50 box, mutually exclusive with color/points/subtractPoints/order/localized/range; composite pixel-layer target only. Otherwise color ("#rrggbb") defaults to the foreground; localized matches by its own colour rule wherever the colour is, and range is accepted from old recordings and ignored; several "points" (Add to Sample) or any "subtractPoints" (Subtract from Sample) match as select.colorRange does for the same samples, "order" the click order.)"##,
            replace_color_enabled,
            replace_color
        ),
        spec!(
            "image.adjustments.matchColor",
            "Match Color…",
            ["Image", "Adjustments"],
            r##"{"source":doc,"sourceLayer":json,"luminance":1..200=100,"intensity":1..200=100,"fade":0..100=0,"neutralize":bool=false,"useSelectionInSource":bool=false,"useSelectionInTarget":bool=false,"ignoreSelection":bool=false,"statisticsData":json,"saveStatistics":json} (ignoreSelection: change the whole layer even with a selection; source: document index, or the path of an image statistics file (.sta) to match to instead of a document; sourceLayer: layer id, default the merged image. statisticsData: a statistics file's bytes as base64, used instead of `source`; a file holds the whole layer's statistics and the source selection's, chosen by useSelectionInSource. saveStatistics: a file path, or true, saves the statistics of the source document (of the target layer when there is none; a statistics file as the source is refused) as a statistics file and changes no pixels → {path | data (base64), selection: bool}; it drops no floating selection, and with true it is no step of an action being recorded. A missing or damaged file is an error. Only statistics files this application wrote can be read.)"##,
            has_pixels,
            match_color
        ),
        spec!(
            "image.adjustments.hdrToning",
            "HDR Toning…",
            ["Image", "Adjustments"],
            r##"{"method":"exposureGamma|highlightCompression|equalizeHistogram|localAdaptation"="localAdaptation","radius":1..500=7.68,"strength":0.1..4=0.5296,"gamma":0.01..9.99=1,"exposure":-5..5=0,"detail":-100..300=30,"shadow":-100..100=0,"highlight":-100..100=0,"vibrance":-100..100=0,"saturation":-100..100=20,"curve":[[in,out],…] 0..255} (flattens the image; exposureGamma uses only exposure and gamma, highlightCompression and equalizeHistogram no options; Local Adaptation accepts up to 256 curve pairs; `shadow` is accepted and has no effect yet, #14724)"##,
            hdr_toning_enabled,
            hdr_toning
        ),
        CommandSpec {
            id: "image.adjustments.blackWhite.auto",
            label: "Black & White Auto",
            menu: &[],
            shortcut: None,
            params: r##"{"layer":id?,"filter":index?} → {"reds","yellows","greens","cyans","blues","magentas"} (%: the Auto mix for the image a Black & White adjustment layer sees, a smart object's pixels below its smart filter `filter`, or a pixel layer's own pixels; nothing changes)"##,
            enabled: has_doc,
            run: black_white_auto,
            journal: false,
        },
        CommandSpec {
            id: "image.adjustments.colorLookup.list",
            label: "List Color Lookup Looks",
            menu: &[],
            shortcut: None,
            params: "{}",
            enabled: |_| Ok(()),
            run: list_looks,
            journal: false,
        },
    ]
}

/// At most this many pixels are sampled for [`auto_black_white`].
const AUTO_BW_SAMPLES: usize = 1 << 16;
/// Grey levels [`auto_black_white`] tells apart.
const AUTO_BW_BINS: usize = 32;

/// Black & White's Auto (#9269): the colour weights (%, in [`crate::adjust_params::HUE_RANGES`]
/// order) that spread the image's greys over the most grey levels. PhotoCraft's own search, not
/// Photoshop's: from the default mix, each weight in turn steps through 0..=150 % to the value
/// that most raises the entropy of the greys' histogram ([`AUTO_BW_BINS`] levels), less a pull
/// back towards the default, until a pass changes nothing. So colours the default mix turns into
/// the same grey are told apart, with the mildest change that does it; colours the image lacks
/// keep their default weight.
pub fn auto_black_white(px: &[[f32; 3]]) -> [f32; 6] {
    let defaults = crate::adjust_params::BW_DEFAULTS;
    let score = |w: &[f32; 6]| -> f32 {
        if px.is_empty() {
            return 0.0;
        }
        let mut bins = [0u32; AUTO_BW_BINS];
        for c in px {
            let g = photocraft_compose::adjust::black_white_gray(*c, w).clamp(0.0, 1.0);
            if let Some(b) = bins.get_mut(((g * AUTO_BW_BINS as f32) as usize).min(AUTO_BW_BINS - 1)) {
                *b += 1;
            }
        }
        let n = px.len() as f32;
        let entropy: f32 = bins.iter().filter(|&&k| k > 0).map(|&k| k as f32 / n).map(|q| -q * q.log2()).sum();
        let pull: f32 = w.iter().zip(defaults).map(|(v, d)| (v - d).abs()).sum::<f32>() / 100.0;
        entropy - 0.05 * pull
    };
    let mut w = defaults;
    let mut best = score(&w);
    for _ in 0..4 {
        let mut changed = false;
        for k in 0..6 {
            for step in 0..=15 {
                let mut t = w;
                t[k] = step as f32 * 10.0;
                let s = score(&t);
                if s > best + 1e-6 {
                    (best, w, changed) = (s, t, true);
                }
            }
        }
        if !changed {
            break;
        }
    }
    w
}

/// At most [`AUTO_BW_SAMPLES`] of the pixels with alpha: one from each run of `stride` of them, at
/// a position that varies from run to run (Fibonacci hashing of the run's index), so a pattern
/// whose period divides `stride` (alternating columns on an even-width canvas) isn't only ever
/// sampled in one phase.
fn auto_bw_sample(rgba: &[[f32; 4]]) -> Vec<[f32; 3]> {
    let covered = || rgba.iter().filter(|c| c[3] > 0.0);
    let stride = covered().count().div_ceil(AUTO_BW_SAMPLES).max(1);
    let pick = |run: usize| ((run as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32) as usize % stride;
    covered().enumerate().filter(|(i, _)| i % stride == pick(i / stride)).map(|(_, c)| [c[0], c[1], c[2]]).collect()
}

/// Hides `id` and everything composited above it. Returns whether `id` is in `layers`.
pub(crate) fn hide_from(layers: &mut [Layer], id: photocraft_doc::LayerId) -> bool {
    let mut found = false;
    for l in layers.iter_mut() {
        if found || l.id == id {
            found = true;
            l.visible = false;
        } else if l.children_mut().is_some_and(|c| hide_from(c, id)) {
            found = true;
        }
    }
    found
}

/// `image.adjustments.blackWhite.auto`: [`auto_black_white`] for `layer` (default the active one):
/// the composite of what lies below a Black & White adjustment layer (what it adjusts), a smart
/// object's pixels below smart filter `filter` (what that filter edits), or a pixel layer's own
/// pixels (what Image › Adjustments › Black & White changes). As in the reference application,
/// the whole canvas counts: a selection, the adjustment's mask and its clip base don't narrow it.
fn black_white_auto(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "image.adjustments.blackWhite.auto";
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let id = match p.get("layer") {
        None | Some(Value::Null) => st.active_layer.ok_or_else(|| EngineError::Other("no active layer".into()))?,
        Some(v) => photocraft_doc::LayerId(v.as_u64().ok_or_else(|| bad(cmd, "`layer` must be a layer id"))?),
    };
    let filter = match p.get("filter") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().and_then(|i| usize::try_from(i).ok()).ok_or_else(|| bad(cmd, "`filter` must be a smart filter index"))?),
    };
    let layer = st.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    let area = st.doc.bounds();
    // Rendering or reading a canvas past the render limit gives nothing to sample: say so rather
    // than answer with the default mix.
    if u64::from(area.width()) * u64::from(area.height()) > photocraft_compose::MAX_RENDER_PIXELS {
        return Err(bad(cmd, "the canvas is too large to analyse"));
    }
    let read = |surf: &Surface| -> Vec<[f32; 4]> {
        let fmt = surf.format();
        surf.read_region(area).chunks_exact(fmt.channels()).map(|c| to_rgba(&fmt, c)).collect()
    };
    let rgba: Vec<[f32; 4]> = match (&layer.content, filter) {
        (LayerContent::Smart(sm), Some(i)) => {
            if i >= sm.smart_filters.len() {
                return Err(bad(cmd, format!("layer \"{}\" has no smart filter {i}", layer.name)));
            }
            let below = crate::smart_cmds::render_below_filter(&st.doc, sm, i)?
                .ok_or_else(|| EngineError::Other("the smart object's contents are unavailable".into()))?;
            read(&below)
        }
        (_, Some(_)) => return Err(bad(cmd, "`filter` needs a smart object layer")),
        (LayerContent::Adjustment(_), None) => {
            let mut below = (*st.doc).clone();
            hide_from(&mut below.layers, id);
            photocraft_compose::render(&below, area).into_px()
        }
        (_, None) => read(layer.surface().ok_or_else(|| EngineError::Other(format!("layer \"{}\" has no pixels", layer.name)))?),
    };
    let w = auto_black_white(&auto_bw_sample(&rgba));
    Ok(Value::Object(crate::adjust_params::HUE_RANGES.iter().zip(w).map(|(k, v)| ((*k).to_string(), json!(v))).collect()))
}

#[cfg(test)]
mod hdr_toning_enabled_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "desaturate_rounding_tests.rs"]
mod desaturate_rounding_tests;

#[cfg(test)]
mod selective_color_rounding_tests;

#[cfg(test)]
mod shadows_highlights_availability_tests;

#[cfg(test)]
mod shadows_highlights_script_ranges_tests;

#[cfg(test)]
mod shadows_highlights_shh_tests;

#[cfg(test)]
#[path = "color_lookup_order_tests.rs"]
mod color_lookup_order_tests;

#[cfg(test)]
#[path = "color_lookup_defaults_tests.rs"]
mod color_lookup_defaults_tests;

#[cfg(test)]
mod hdr_toning_defaults_tests;

#[cfg(test)]
mod hdr_toning_methods_tests;

#[cfg(test)]
#[path = "color_lookup_layer_order_tests.rs"]
mod color_lookup_layer_order_tests;

#[cfg(test)]
mod hdr_toning_curve_validation_tests;

#[cfg(test)]
mod replace_color_availability_tests;

#[cfg(test)]
mod posterize_refusals_tests;

#[cfg(test)]
mod replace_color_localized_no_points_tests;

#[cfg(test)]
mod replace_color_localized_tests;

#[cfg(test)]
#[path = "adjust_match_color_hidden_source_tests.rs"]
mod adjust_match_color_hidden_source_tests;

#[cfg(test)]
#[path = "adjust_match_color_ignore_selection_tests.rs"]
mod adjust_match_color_ignore_selection_tests;

#[cfg(test)]
#[path = "threshold_refusals_tests.rs"]
mod threshold_refusals_tests;

#[cfg(test)]
#[path = "adjust_match_color_statistics_file_tests.rs"]
mod adjust_match_color_statistics_file_tests;

#[cfg(test)]
mod vibrance_modes_tests;

#[cfg(test)]
mod vibrance_targets_tests;
