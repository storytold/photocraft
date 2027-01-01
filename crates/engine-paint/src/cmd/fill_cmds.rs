//! Edit › Fill… (`edit.fill`): Photoshop's Fill dialog as one command.
//!
//! Contents: Foreground / Background / Color / Content-Aware / Pattern / History / Black /
//! 50% Gray / White, blended with `mode` (a blend mode, or the painting modes Behind and Clear) at `opacity`,
//! optionally preserving the target's transparency. The selection (or the whole canvas) is filled, as one history step ("Fill").
//! In an Indexed Color document the layer pixels stay inside the colour table: the fill colour
//! snaps to its nearest entry and opacity is a threshold at 50 % (Dissolve keeps its odds).
//! Every parameter is validated: a bad one is an error, never a panic.

use photocraft_algo::content_aware::FillOptions;
use photocraft_color::{BlendMode, ColorMode, SampleType};
use photocraft_engine_core::RoleModel;
use photocraft_geom::Rect;
#[cfg(test)]
use photocraft_geom::TILE_SIZE;
#[cfg(test)]
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::color_cmds::swatch_in_doc;
use crate::commands::{cmyk_param, color_param, layer_param, parse_blend};
use crate::content_sampling::{content_aware, content_aware_options};
pub use crate::pixel_fill::greyed_modes;
use crate::pixel_fill::{
    AlphaPaint, Blend, Source, alpha_paint_into, blend_into, blend_into_float_quick_mask, check_mode_available, keep_in_color_table, lab8_source,
    snap_black_white, table_color,
};
use crate::{EngineError, Result, Session};

const CMD: &str = "edit.fill";

/// Most bytes of the one buffer a pattern fill renders its area into (16 per pixel): 4 GiB, so the
/// 20,000 x 20,000 px (6.4 GB) area of #22563 is refused rather than asked of the allocator; less
/// where the target allows less ([`pattern_render_limit`]).
const MAX_PATTERN_RENDER_BYTES: u64 = pattern_render_limit(crate::allocation::MAX_DENSE_BYTES, photocraft_io::memory::MAX_SINGLE_ALLOCATION);

/// The pattern render budget on a target whose commands hold `dense` bytes of dense buffers and
/// whose one allocation holds `single_allocation`: never above either, so on wasm32 (2 GiB and
/// 2 GiB - 1) the render is refused before `Vec::with_capacity` or `vec!` would abort.
const fn pattern_render_limit(dense: u64, single_allocation: u64) -> u64 {
    let limit = if dense < 4 << 30 { dense } else { 4 << 30 };
    if single_allocation < limit { single_allocation } else { limit }
}

/// The `Preferences::dialogs` entry holding the colour of the last successful `color` fill, from any caller (the
/// dialog, the control channel, the CLI, action playback): `{"color": "#rrggbb"}`, plus `"colorCmyk"` when the fill
/// painted given inks. The Fill dialog's Color starts on it, as in the reference application (#17471).
pub const REMEMBERED_COLOR: &str = "edit.fill.color";

/// Every `contents` value, in the dialog's order.
pub const CONTENTS: [&str; 9] = ["foreground", "background", "color", "contentAware", "pattern", "history", "black", "gray", "white"];

/// What Fill does when the selected pattern cannot fill an Indexed Color document: it was not made from one (#17476).
pub const PATTERN_MODE_REFUSAL: &str = "Fill can't use this pattern: it was made in another color mode than this image.";

/// The Contents entries the reference application greys for a document of `mode` (#17476): fill from surroundings and
/// History in Indexed Color and Bitmap, 50% Gray too in Bitmap. Other modes grey none.
pub fn greyed_contents(mode: ColorMode) -> &'static [&'static str] {
    match mode {
        ColorMode::Indexed => &["contentAware", "history"],
        ColorMode::Bitmap => &["contentAware", "history", "gray"],
        _ => &[],
    }
}

/// Whether a document of `mode` lists Normal as Threshold: its pixels are snapped to its colours, not blended (#17476).
pub fn normal_is_threshold(mode: ColorMode) -> bool {
    matches!(mode, ColorMode::Indexed | ColorMode::Bitmap)
}

fn bad(msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: CMD.into(), msg: msg.into() }
}

/// The `contents` param; without one, `color` (the old `{"color": …}` form, foreground by default).
fn contents(p: &Value) -> Result<&str> {
    match p.get("contents") {
        None | Some(Value::Null) => Ok("color"),
        Some(Value::String(c)) => {
            CONTENTS.iter().find(|k| k.eq_ignore_ascii_case(c)).copied().ok_or_else(|| bad(format!("unknown contents `{c}` ({})", CONTENTS.join("|"))))
        }
        Some(v) => Err(bad(format!("`contents` must be a string, not {v}"))),
    }
}

/// The `mode` param: a blend mode, or one of the two painting modes that are not layer modes (as on the Brush,
/// #3439). `threshold` names Normal in a document whose list shows it so ([`normal_is_threshold`]).
fn mode(p: &Value, doc: Option<ColorMode>) -> Result<(BlendMode, Option<AlphaPaint>)> {
    match p.get("mode") {
        None | Some(Value::Null) => Ok((BlendMode::Normal, None)),
        Some(Value::String(m)) if m.eq_ignore_ascii_case("behind") => Ok((BlendMode::Normal, Some(AlphaPaint::Behind))),
        Some(Value::String(m)) if m.eq_ignore_ascii_case("clear") => Ok((BlendMode::Normal, Some(AlphaPaint::Clear))),
        Some(Value::String(m)) if m.eq_ignore_ascii_case("threshold") && doc.is_some_and(normal_is_threshold) => Ok((BlendMode::Normal, None)),
        Some(Value::String(m)) => {
            parse_blend(m).filter(|m| *m != BlendMode::PassThrough).map(|m| (m, None)).ok_or_else(|| bad(format!("unknown blend mode `{m}`")))
        }
        Some(v) => Err(bad(format!("`mode` must be a blend mode name, not {v}"))),
    }
}

/// Opacity in percent (0–100) → 0..1. Dissolve takes it as a whole percent, as the reference application does: a
/// scripted 50.4 % paints exactly the 50 % pattern and 50.6 % the 51 % one (#17480). Other modes keep the fraction.
fn opacity(p: &Value, mode: BlendMode) -> Result<f32> {
    match p.get("opacity") {
        None | Some(Value::Null) => Ok(1.0),
        Some(v) => {
            let o = v.as_f64().filter(|o| o.is_finite()).ok_or_else(|| bad(format!("`opacity` must be a number 0..100, not {v}")))?;
            let o = if mode == BlendMode::Dissolve { o.round() } else { o };
            Ok((o.clamp(0.0, 100.0) / 100.0) as f32)
        }
    }
}

fn flag(p: &Value, k: &str, d: bool) -> Result<bool> {
    match p.get(k) {
        None | Some(Value::Null) => Ok(d),
        Some(Value::Bool(b)) => Ok(*b),
        Some(v) => Err(bad(format!("`{k}` must be true or false, not {v}"))),
    }
}

/// A Multichannel image whose pixels live in the ink channels, including its empty Background row.
fn inks_only(doc: &photocraft_doc::Document) -> bool {
    doc.is_multichannel_inks_only()
}

/// Fill writes into every ink channel at 8 and 16 bits; 32-bit documents still need one channel targeted.
fn inks_depth_supported(depth: SampleType) -> bool {
    matches!(depth, SampleType::U8 | SampleType::U16)
}

/// Edit › Fill's precondition: a pixel layer or a targeted channel, or an 8- or 16-bit Multichannel document, whose
/// ink channels it fills (#17479, #25358).
pub fn enabled(s: &Session) -> std::result::Result<(), String> {
    if s.active().is_some_and(|st| inks_only(&st.doc) && inks_depth_supported(st.doc.depth)) {
        return Ok(());
    }
    crate::commands::has_pixel_or_channel(s)
}

/// Edit › Fill.
pub fn fill(s: &mut Session, p: &Value) -> Result<Value> {
    let contents = contents(p)?;
    let (mode, alpha_paint) = mode(p, s.active().map(|st| st.doc.mode))?;
    let opacity = opacity(p, mode)?;
    let preserve = flag(p, "preserveTransparency", false)?;
    let channel = crate::channel_cmds::is_channel_target(p);
    check_gray_target(crate::channel_cmds::target_of(p), contents, mode, preserve)?;
    // The empty Background is structural: image fills still go into every ink channel (#17479).
    let inks = !channel && crate::channel_cmds::gray_target(p).is_none() && s.active().is_some_and(|st| inks_only(&st.doc));
    if inks && s.active().is_some_and(|st| !inks_depth_supported(st.doc.depth)) {
        return Err(EngineError::Other("Fill into every channel of a 32-bit Multichannel document is not supported yet; target one channel".into()));
    }
    if inks && matches!(contents, "history" | "contentAware") {
        return Err(EngineError::Other(
            "Fill from History and Content-Aware Fill need a layer, and a Multichannel document has none; target one channel".into(),
        ));
    }
    let id = if channel || inks { None } else { Some(layer_param(s, p)?) };
    let st = s.active().ok_or(EngineError::NoDocument)?;
    check_mode_available(CMD, &st.doc, mode)?;
    // Behind and Clear need transparency to work on: not the Background layer, a mask, a channel, an Indexed Color
    // or Bitmap document or the ink channels of a Multichannel one.
    if alpha_paint.is_some()
        && (inks
            || normal_is_threshold(st.doc.mode)
            || id.is_some_and(|l| st.doc.is_background(l))
            || !crate::channel_cmds::read_target_surface(&st.doc, id, p)?.format().alpha)
    {
        return Err(bad(
            "Behind and Clear need a target with transparency; the Background layer, a layer mask, a channel and Indexed Color and Bitmap documents have none",
        ));
    }
    if alpha_paint.is_some() && (preserve || id.is_some_and(|id| st.doc.effective_locks(id).transparency)) {
        return Err(bad("Behind and Clear cannot change locked or preserved transparency"));
    }
    if greyed_contents(st.doc.mode).contains(&contents) {
        let label = match contents {
            "contentAware" => "Content-Aware",
            "history" => "History",
            _ => "50% Gray",
        };
        let model = if st.doc.mode == ColorMode::Indexed { "Indexed Color" } else { "Bitmap" };
        return Err(bad(format!("{label} is not available in {model} documents")));
    }
    // A Bitmap document holds black or white only: opacity is an on/off threshold at 50 % (Dissolve keeps its odds),
    // and the filled pixels snap to black or white below (#17475). Alpha channels kept through the conversion and
    // the Quick Mask stay greyscale.
    let bitmap = st.doc.mode == ColorMode::Bitmap && !channel && !crate::commands::is_mask_target(p);
    // Indexed: every pixel is filled or left as it was, never a blend towards a colour outside the table (#17472).
    let table = indexed_table(&st.doc, p);
    let threshold = table.is_some() && mode != BlendMode::Dissolve;
    let opacity = if (bitmap || table.is_some()) && mode != BlendMode::Dissolve { if opacity >= 0.5 { 1.0 } else { 0.0 } } else { opacity };
    let doc_bounds = st.doc.bounds();
    let sel = st.doc.selection.clone();
    // With no selection a layer's pixels outside the canvas are filled too, as in the reference
    // application (#17466); masks and channels keep the canvas.
    let whole = id
        .filter(|_| !crate::commands::is_mask_target(p))
        .and_then(|id| st.doc.layer(id))
        .and_then(|l| l.surface())
        .map_or(doc_bounds, |surf| surf.content_bounds().union(&doc_bounds));
    // With no selection a layer inside an artboard is filled over the board only, as in the
    // reference application (#17467); masks and channels keep the whole canvas. So does a layer
    // whose pixels reach past its board, a case not measured there (an empty layer is inside).
    let board = id
        .filter(|_| !crate::commands::is_mask_target(p))
        .and_then(|id| {
            let pixels = st.doc.layer(id)?.surface().map_or(Rect::EMPTY, |sf| sf.content_bounds());
            let board = st.doc.artboard_of(id)?;
            let rect = st.doc.layer(board)?.artboard()?.rect;
            // Overlapping top-level boards, and a board inside the layer's board (a PSD can hold
            // one), are not measured either: they keep the whole canvas.
            let overlaps = st.doc.layers.iter().any(|l| l.id != board && l.artboard().is_some_and(|a| !a.rect.intersect(&rect).is_empty()));
            let path = st.doc.path_of(id)?;
            let nested = (2..path.len()).any(|n| path.get(..n).and_then(|p| st.doc.layer_at(p)).is_some_and(|l| l.artboard().is_some()));
            (rect.contains_rect(&pixels) && !overlaps && !nested).then_some(rect)
        })
        .map_or(whole, |r| r.intersect(&whole));
    let area = sel.as_ref().map_or(board, |m| m.content_bounds().intersect(&doc_bounds));
    let mut out = json!({ "contents": contents });
    let restore = contents == "history";
    let how = How { mode, alpha_paint, opacity, preserve, restore, threshold, inks, bitmap, table: table.clone() };
    // The History source document, kept for the fill: its surface is read a tile at a time.
    let history_doc;
    let source = match contents {
        // As the document takes the swatch: its gray profile's value in a Grayscale document (#11940, #17469).
        "foreground" => color_source(s, swatch_in_doc(s, s.tools.foreground), 0, st.doc.mode),
        "background" => color_source(s, swatch_in_doc(s, s.tools.background), 1, st.doc.mode),
        "color" => {
            let picked = color_param(CMD, p, "color", s.tools.foreground)?;
            // The picked inks are matched on the colour as picked; only the written value is converted.
            let rgba = swatch_in_doc(s, picked);
            match cmyk_param(CMD, p, "colorCmyk")? {
                Some(cmyk) if rgba[3] >= 1.0 => Source::Cmyk { rgba, cmyk },
                Some(_) => return Err(bad("`colorCmyk` requires an opaque color")),
                None if p.get("color").is_none_or(Value::is_null) => color_source(s, rgba, 0, st.doc.mode),
                None => match s.tools.matching_cmyk([picked[0], picked[1], picked[2]]) {
                    Some(cmyk) if rgba[3] >= 1.0 => Source::Cmyk { rgba, cmyk },
                    _ => Source::Color(rgba),
                },
            }
        }
        "black" => Source::Color([0.0, 0.0, 0.0, 1.0]),
        "gray" => {
            let g = half_gray(&st.doc, p);
            Source::Color([g, g, g, 1.0])
        }
        "white" => Source::Color([1.0; 4]),
        "pattern" => {
            let pat = crate::pattern_cmds::resolve_param(s, CMD, p)?;
            // A pattern from an Indexed document keeps filling one (not measured, today's behaviour).
            if st.doc.mode == ColorMode::Indexed && pat.source_mode != Some(ColorMode::Indexed) {
                return Err(EngineError::Other(PATTERN_MODE_REFUSAL.into()));
            }
            // Fill has no pattern phase: one a script or a recorded step carries is ignored,
            // malformed or not, and the tiles start at the canvas origin (#17468).
            let mut no_phase = p.clone();
            if let Some(o) = no_phase.as_object_mut() {
                o.remove("phase");
            }
            let (scale, angle, _, _) = crate::pattern_cmds::placement(CMD, &no_phase)?;
            // Where a pattern fill layer and a Pattern Overlay paint the pattern through the grey
            // profile (an 8- or 16-bit Grayscale document in the default grey space), so does
            // Edit › Fill (#14975).
            let space = photocraft_compose::pattern::PatternSpace::of_pixels(&st.doc);
            // A CMYK pattern from a file holds the file's inks, which are read with the document's profile as `apply`
            // writes them. Define Pattern (it records the source mode) stores inks of the built-in conversion.
            let cmyk = if pat.source_mode.is_none() { crate::brush_cmds::doc_cmyk_space(s) } else { None };
            let tile = photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || photocraft_compose::pattern::Tile::new_in(&pat, space))
                .ok_or_else(|| bad("the pattern is empty or too large to paint"))?;
            out["pattern"] = json!(pat.id);
            // The pattern is rendered over the whole area at once (straight RGBA f32, one allocation
            // that aborts the app when it fails): with no selection that includes the layer's pixels
            // off the canvas, which can be far away. Refused over a budget below the dense one.
            crate::allocation::check_dense_within(area, 16, MAX_PATTERN_RENDER_BYTES, "filling with a pattern")?;
            // With a script the pattern is laid out tile by tile instead of repeated.
            if let Some(script) = script(p)? {
                out["script"] = json!(script);
                use photocraft_compose::scripted_pattern::{needs_path, path_lines, uses_path};
                let path = if needs_path(script) {
                    Some(path_lines(&selected_path(s, p)?))
                } else if uses_path(script) {
                    script_path(s, p)?
                } else {
                    None
                };
                // A symmetry turns about the selection's own centre (also where it reaches past the canvas), the canvas
                // centre without one.
                let centre = sel.as_ref().map_or(doc_bounds, |m| m.content_bounds());
                let centre = ((f64::from(centre.x0) + f64::from(centre.x1)) / 2.0, (f64::from(centre.y0) + f64::from(centre.y1)) / 2.0);
                let place = photocraft_compose::scripted_pattern::Area { rect: area, canvas: doc_bounds, centre, path: path.as_deref() };
                Source::Pixels(area, scripted(p, script, &tile, &pat, place)?)
            } else {
                // Photoshop's Fill uses the canvas origin.
                let place = photocraft_compose::pattern::Placement::new(Rect::EMPTY, false, (0.0, 0.0), scale, angle);
                Source::Pixels(area, photocraft_compose::pattern::render(&tile, &place, area))
            }
        }
        "history" => {
            // A History panel row `state` or a `snapshot`, else the History Brush's source.
            history_doc = crate::history_source::paint_source(st, p, CMD)?;
            if !crate::history_source::same_mode_and_depth(st, &history_doc) {
                return Err(EngineError::Other(
                    "Fill with History needs a source of the document's colour mode and bit depth: set a matching source in the History panel".into(),
                ));
            }
            match crate::history_source::read_source_target(&st.doc, history_doc.as_ref(), id, p) {
                // A spot channel stores ink and any other channel the grey it shows, so Channel Options turns the samples
                // over when it switches one into the other: a source of the other kind would fill the opposite level.
                Ok(_)
                    if crate::channel_cmds::is_spot_target(&st.doc, p)
                        != crate::channel_cmds::is_spot_target(
                            history_doc.as_ref(),
                            &crate::history_source::source_params(&st.doc, history_doc.as_ref(), p),
                        ) =>
                {
                    return Err(EngineError::Other(
                        "Fill with History needs a source in which the channel was the same kind (spot or not): a spot channel stores its ink the other way round; set a matching source in the History panel"
                            .into(),
                    ));
                }
                Ok(src) => Source::Surface(src),
                // A pixel layer the source state lacks (a new, duplicated or flattened layer) counts as transparent
                // there, as in the reference application; the Background (after Flatten Image) takes white, not the
                // background colour (#17465). Masks and channels the source lacks stay an error.
                Err(_)
                    if let Some(lid) =
                        id.filter(|&l| crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels && history_doc.layer(l).is_none()) =>
                {
                    Source::Color(if st.doc.is_background(lid) { [1.0; 4] } else { [0.0; 4] })
                }
                Err(_) => return Err(EngineError::Other("the target did not exist (as pixels, a mask or a channel) in that history state".into())),
            }
        }
        "contentAware" => {
            let sel = sel.as_ref().ok_or_else(|| EngineError::Other("Content-Aware fill needs a selection".into()))?;
            if channel || crate::commands::is_mask_target(p) {
                return Err(EngineError::Other("Content-Aware fill works on layer pixels only".into()));
            }
            let adapt = flag(p, "colorAdaptation", true)?;
            let scale = flag(p, "scaleAdaptation", false)?;
            let mirror = flag(p, "mirror", false)?;
            let rotate = flag(p, "rotationAdaptation", false)?;
            let lid = id.ok_or_else(|| EngineError::Other("no active layer".into()))?;
            let surf = st.doc.layer(lid).and_then(|l| l.surface()).ok_or_else(|| EngineError::Other("Content-Aware fill needs a pixel layer".into()))?.clone();
            let seed = p.get("seed").and_then(Value::as_u64).unwrap_or(1);
            // The native Boolean enables quarter-turn candidates, within the existing mosaic cap.
            let rotations = if rotate { photocraft_algo::content_aware::rotation_level("full") } else { Vec::new() };
            let options = FillOptions { rotations, scale, mirror, ..content_aware_options(adapt, seed) };
            let opaque_samples = st.doc.mode == ColorMode::Rgb
                && st.doc.depth == SampleType::U8
                && adapt
                && !scale
                && !mirror
                && !rotate
                && mode == BlendMode::Normal
                && alpha_paint.is_none()
                && opacity == 1.0
                && !preserve;
            let (sel, p) = (sel.clone(), p.clone());
            // `apply` writes the result with the document's CMYK profile, so its inks are read with it too; the job may
            // run on its own thread, so the profile is entered there.
            let cmyk = crate::brush_cmds::doc_cmyk_space(s);
            // A background job when started with `Session::start`, as Content-Aware Fill's own
            // workspace is: filling a large selection takes seconds (18 s on an 84 MP photo), and
            // the dialog stayed on screen with the window frozen meanwhile.
            return crate::jobs::run(
                s,
                "Fill",
                true,
                move |ctx| {
                    ctx.progress(0.0, "Fill");
                    photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || content_aware(&surf, &sel, doc_bounds, &options, opaque_samples))
                },
                move |s, source| {
                    if !area.is_empty() {
                        apply(s, id, &p, area, &source, &how)?;
                    }
                    Ok(out)
                },
            );
        }
        _ => return Err(bad(format!("unknown contents `{contents}`"))),
    };
    // The reference writes a colour's one grey into every ink channel; it is not split into inks. One ink
    // or spot channel takes one grey too (#28466), of the colour as picked, not of a Grayscale document's swatch
    // grey (#28467).
    let picked = match contents {
        "foreground" => Some(s.tools.foreground),
        "background" => Some(s.tools.background),
        "color" => Some(color_param(CMD, p, "color", s.tools.foreground)?),
        _ => None,
    };
    let ink_grey = picked.and_then(|c| if inks { Some(crate::channel_cmds::multichannel_grey(s, c)) } else { crate::channel_cmds::ink_grey(s, p, c) });
    let remembered = if contents == "color" { remembered_color(s, p, &source) } else { None };
    // A colour filled into the Quick Mask of a Grayscale, CMYK or Lab document becomes its grey through the grey
    // profile, as the reference writes it: (200,30,30) gives 104, not the RGB weights' 81 (#17487); RGB takes 0.30/0.59/0.11
    // (#17485), on the 0..=255 grid at 8 bit and the 0..=32768 grid at 16 bit (#28220).
    let source = match source {
        Source::Color(c) | Source::Cmyk { rgba: c, .. } | Source::Lab { rgba: c, .. } if matches!(contents, "foreground" | "background" | "color") => {
            ink_grey.or_else(|| quick_mask_gray(s, p, c)).map_or(source, Source::Color)
        }
        source => source,
    };
    // One colour fills as its nearest table entry, uniform over the area, with no dither.
    let source = match (&table, source) {
        (Some(t), Source::Color(c) | Source::Cmyk { rgba: c, .. } | Source::Lab { rgba: c, .. }) => Source::Color(table_color(t, c)),
        (_, source) => source,
    };
    if !area.is_empty() {
        apply(s, id, p, area, &source, &how)?;
    }
    if let Some(entry) = remembered
        && s.prefs().dialogs.get(REMEMBERED_COLOR) != Some(&entry)
    {
        s.prefs.edit(|prefs| prefs.dialogs.insert(REMEMBERED_COLOR.into(), entry));
    }
    Ok(out)
}

/// How Fill blends its contents: the dialog's mode, opacity and Preserve Transparency, whether a
/// History fill restores transparency too, and how the document takes it (ink channels, Bitmap,
/// an Indexed colour table).
#[derive(Clone)]
struct How {
    mode: BlendMode,
    /// Behind or Clear (#14646): the target's transparency is painted instead of blended.
    alpha_paint: Option<AlphaPaint>,
    opacity: f32,
    preserve: bool,
    restore: bool,
    threshold: bool,
    inks: bool,
    bitmap: bool,
    table: Option<photocraft_doc::ColorTable>,
}

/// `source` blended into the target over `area` (weighted by the selection), as one history step.
fn apply(s: &mut Session, id: Option<photocraft_doc::LayerId>, p: &Value, area: Rect, source: &Source, how: &How) -> Result<()> {
    // The document's own CMYK profile converts the fill colour, like the compositor and brush.
    let cmyk = crate::brush_cmds::doc_cmyk_space(s);
    photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || {
        s.edit("Fill", |doc, _| {
            let sel = doc.selection.clone();
            if how.inks {
                let blend = Blend {
                    mode: how.mode,
                    opacity: how.opacity,
                    keep_alpha: false,
                    restore: how.restore,
                    threshold: false,
                    mask_target: false,
                    opacity_steps: false,
                };
                // A pattern reaches the first ink only; the others come out white, as the reference fills them.
                let white = Source::Color([1.0; 4]);
                for (k, surf) in photocraft_engine_core::multichannel_cmds::inks_mut(doc).enumerate() {
                    let src = if k > 0 && matches!(source, Source::Pixels(..)) { &white } else { source };
                    ink_fill(surf, area, src, sel.as_ref(), blend)?;
                }
                return Ok(());
            }
            let target = crate::channel_cmds::target_of(p);
            let mask_target = target != crate::channel_cmds::Target::Pixels;
            // The Quick Mask of a 16- or 32-bit RGB document takes a Normal fill's opacity in steps of 1/255, as
            // measured: Black at 50 % leaves 127/255 (#28218). Other modes and targets keep the fraction.
            let opacity_steps =
                target == crate::channel_cmds::Target::QuickMask && doc.mode == ColorMode::Rgb && doc.depth != SampleType::U8 && how.mode == BlendMode::Normal;
            let spot = crate::channel_cmds::is_spot_target(doc, p);
            let float_quick_mask = target == crate::channel_cmds::Target::QuickMask && doc.mode == ColorMode::Rgb && doc.depth == SampleType::F32;
            let (surf, lock) = crate::channel_cmds::target_surface(doc, id, p)?;
            if spot {
                // The channel stores density, not tone, so the mask's half-down rule does not apply (as on every ink).
                let blend = Blend {
                    mode: how.mode,
                    opacity: how.opacity,
                    keep_alpha: false,
                    restore: how.restore,
                    threshold: false,
                    mask_target: false,
                    opacity_steps,
                };
                return ink_fill(surf, area, source, sel.as_ref(), blend);
            }
            let pre = how.table.as_ref().map(|_| surf.clone());
            if let Some(paint) = how.alpha_paint {
                return alpha_paint_into(surf, area, source, sel.as_ref(), paint, how.opacity);
            }
            let lab8 = lab8_source(surf, source, how.mode, how.opacity);
            let blend = if float_quick_mask { blend_into_float_quick_mask } else { blend_into };
            blend(
                surf,
                area,
                lab8.as_ref().unwrap_or(source),
                sel.as_ref(),
                Blend {
                    mode: how.mode,
                    opacity: how.opacity,
                    keep_alpha: how.preserve || lock,
                    restore: how.restore,
                    threshold: how.threshold,
                    mask_target,
                    opacity_steps,
                },
            )?;
            if how.bitmap {
                snap_black_white(surf, area, sel.as_ref())?;
            }
            // Patterns, history, Content-Aware and the other blend modes snap per pixel.
            if let (Some(t), Some(pre)) = (&how.table, &pre) {
                keep_in_color_table(t, pre, surf, area, how.preserve || lock);
            }
            Ok(())
        })
    })?;
    Ok(())
}

/// The colour table a fill on `p`'s target must stay inside: an Indexed Color document's, when the
/// target is layer pixels (masks and channels are gray, not indexed).
fn indexed_table(doc: &photocraft_doc::Document, p: &Value) -> Option<photocraft_doc::ColorTable> {
    let pixels = crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels;
    doc.color_table.clone().filter(|t| pixels && doc.mode == ColorMode::Indexed && !t.colors.is_empty())
}

/// Blends `src` into an ink channel, which stores density, as if over its tone. Normal blends linearly, so the
/// source is turned into density instead and the channel is filled as it is, solid tiles shared. Other modes turn
/// the channel into tone and back one tile at a time.
fn ink_fill(surf: &mut photocraft_raster::Surface, area: Rect, src: &Source, sel: Option<&photocraft_raster::Surface>, blend: Blend) -> Result<()> {
    let density = |c: [f32; 4]| [1.0 - c[0], 1.0 - c[1], 1.0 - c[2], c[3]];
    match src {
        Source::Color(c) if blend.mode == BlendMode::Normal => blend_into(surf, area, &Source::Color(density(*c)), sel, blend),
        Source::Pixels(r, px) if blend.mode == BlendMode::Normal => {
            blend_into(surf, area, &Source::Pixels(*r, px.iter().map(|c| density(*c)).collect()), sel, blend)
        }
        // A history state's channel holds density already.
        Source::Surface(_) if blend.mode == BlendMode::Normal => blend_into(surf, area, src, sel, blend),
        Source::Surface(ink) => {
            let tone = crate::channel_cmds::turned_over_within(ink, area)?;
            fill_tone(surf, area, &Source::Surface(&tone), sel, blend)
        }
        _ => fill_tone(surf, area, src, sel, blend),
    }
}

/// Blends `src` over the tone of an ink channel, one tile at a time. A sample the blend left alone (outside the
/// selection, zero coverage or opacity) goes back as it was stored: turning a 32-bit value over twice can move it by a
/// rounding step.
fn fill_tone(surf: &mut photocraft_raster::Surface, area: Rect, src: &Source, sel: Option<&photocraft_raster::Surface>, blend: Blend) -> Result<()> {
    const WHY: &str = "filling a Multichannel channel";
    for tc in area.tiles() {
        let r = tc.rect().intersect(&area);
        let ink = crate::allocation::read_region(surf, r, WHY)?;
        invert(surf, r)?;
        let tone = crate::allocation::read_region(surf, r, WHY)?;
        blend_into(surf, r, src, sel, blend)?;
        let mut now = crate::allocation::read_region(surf, r, WHY)?;
        for ((now, tone), ink) in now.iter_mut().zip(&tone).zip(&ink) {
            *now = if *now == *tone { *ink } else { 1.0 - *now };
        }
        surf.try_write_region(r, &now)?;
    }
    Ok(())
}

/// Inverts `area` of a channel (density to tone and back).
fn invert(surf: &mut photocraft_raster::Surface, area: Rect) -> Result<()> {
    let mut v = crate::allocation::read_region(surf, area, "filling a Multichannel channel")?;
    v.iter_mut().for_each(|x| *x = 1.0 - *x);
    surf.try_write_region(area, &v)?;
    Ok(())
}

/// The [`REMEMBERED_COLOR`] entry of a `color` fill: the colour as the caller picked it (not the grey a Grayscale
/// document or a Quick Mask writes), with the inks the caller gave; stored only once the fill succeeded. A fill without
/// a `color` param is the old foreground form and leaves it alone, as the other contents do.
fn remembered_color(s: &Session, p: &Value, source: &Source) -> Option<Value> {
    if p.get("color").is_none_or(Value::is_null) {
        return None;
    }
    let picked = color_param(CMD, p, "color", s.tools.foreground).ok()?;
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let mut entry = json!({ "color": format!("#{:02x}{:02x}{:02x}", byte(picked[0]), byte(picked[1]), byte(picked[2])) });
    if s.active().is_some_and(|st| st.doc.depth == SampleType::F32) {
        entry["exactRgb"] = json!(&picked[..3]);
    }
    if let Source::Cmyk { cmyk, .. } = source
        && p.get("colorCmyk").is_some_and(|v| !v.is_null())
    {
        entry["colorCmyk"] = json!(cmyk);
    }
    Some(entry)
}

/// The `script` param of a pattern fill: a [`SCRIPTS`](photocraft_compose::scripted_pattern::SCRIPTS) key, or none.
fn script(p: &Value) -> Result<Option<&'static str>> {
    use photocraft_compose::scripted_pattern::{SCRIPTS, script_key};
    match p.get("script") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(name)) => {
            let names = SCRIPTS.iter().map(|(k, _)| *k).collect::<Vec<_>>().join("|");
            script_key(name).map(Some).ok_or_else(|| bad(format!("unknown script `{name}` ({names})")))
        }
        Some(v) => Err(bad(format!("`script` must be a script name, not {v}"))),
    }
}

/// The scripted pattern `script` laid out over `area`, with its values from `p` (each clamped to its range, the factory
/// value when missing; a check box takes true or false) and an optional whole-number `seed` for the per-tile randomness.
fn scripted(
    p: &Value,
    script: &str,
    tile: &photocraft_compose::pattern::Tile,
    pat: &photocraft_doc::pattern::Pattern,
    area: photocraft_compose::scripted_pattern::Area,
) -> Result<Vec<[f32; 4]>> {
    use photocraft_compose::scripted_pattern::{MAX_PATH_TILES, SUPPORTED, ScriptError, controls, render};
    let unsupported = || bad(format!("the `{script}` script is not supported yet; only {} paint today", SUPPORTED.join(", ")));
    let controls = controls(script, pat.width, pat.height).ok_or_else(unsupported)?;
    let mut values = std::collections::HashMap::new();
    for c in &controls {
        let v = match p.get(c.key) {
            None | Some(Value::Null) => c.default,
            Some(Value::Bool(on)) if c.toggle => f64::from(u8::from(*on)),
            Some(v) if c.toggle => return Err(bad(format!("`{}` must be true or false, not {v}", c.key))),
            Some(v) => v.as_f64().filter(|v| v.is_finite()).ok_or_else(|| bad(format!("`{}` must be a number {}..{}, not {v}", c.key, c.min, c.max)))?,
        };
        values.insert(c.key, c.clamp(v));
    }
    let seed = match p.get("seed") {
        None | Some(Value::Null) => 1,
        Some(v) => v.as_u64().ok_or_else(|| bad(format!("`seed` must be a whole number, not {v}")))?,
    };
    let get = |k: &str| values.get(k).copied().unwrap_or_default();
    render(script, &get, seed, tile, (pat.width, pat.height), area).map_err(|e| match e {
        ScriptError::Unsupported => unsupported(),
        // Nothing painted rather than a path tiled only part of the way.
        ScriptError::TooManyTiles => EngineError::Other(format!(
            "the path takes more than {MAX_PATH_TILES} tiles over the area at this Pattern Scale and Spacing; nothing was filled. Use a larger pattern, scale or spacing, or a shorter path"
        )),
    })
}

/// The `path` param of a script that keeps to the selected path: the Paths panel's selection by name (`work`, `layer`
/// or a saved path's name), flattened; none without one.
fn script_path(s: &Session, p: &Value) -> Result<Option<Vec<photocraft_compose::scripted_pattern::Polyline>>> {
    match p.get("path") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(name)) => {
            let path = photocraft_engine_core::actions_edit_cmds::selected_recording_path(s, name).map_err(|_| bad(format!("no path named `{name}`")))?;
            Ok(Some(photocraft_compose::scripted_pattern::path_lines(path)))
        }
        Some(v) => Err(bad(format!("`path` must be a path name, not {v}"))),
    }
}

/// The path Place Along Path follows: the one `path` names, as the Paths panel selected it ("work", "layer" for the
/// active layer's shape path or vector mask, or a saved path's name). Without one nothing is filled.
fn selected_path(s: &Session, p: &Value) -> Result<photocraft_doc::Path> {
    const NONE: &str = "No path selected. Please select at least one path";
    let name = match p.get("path") {
        // A plain message, as it is the user's to act on: the reference application's alert names no parameter.
        None | Some(Value::Null) => return Err(EngineError::Other(NONE.into())),
        Some(Value::String(name)) => name.as_str(),
        Some(v) => return Err(bad(format!("`path` must be a path name, not {v}"))),
    };
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let path = match name {
        "work" => st.doc.work_path.as_ref(),
        "layer" => st.active_layer.and_then(|id| st.doc.layer(id)).and_then(|l| match &l.content {
            photocraft_doc::LayerContent::Shape(shape) => Some(&shape.path),
            _ => l.vector_mask.as_ref().map(|v| &v.path),
        }),
        name => st.doc.paths.iter().find(|q| q.name == name).map(|q| &q.path),
    };
    path.cloned().ok_or_else(|| EngineError::Other(NONE.into()))
}

/// The reference application refuses Fill on a mask, an alpha channel or the Quick Mask with a colour-only blend mode or
/// Preserve Transparency, and on the Quick Mask with History contents too; the target stays as it was (#17489, #27910).
fn check_gray_target(target: crate::channel_cmds::Target, contents: &str, mode: BlendMode, preserve: bool) -> Result<()> {
    use crate::channel_cmds::Target;
    use BlendMode::*;
    let place = match target {
        Target::Pixels => return Ok(()),
        Target::Mask => "a layer mask",
        Target::FilterMask => "a filter mask",
        Target::Alpha(_) => "a channel",
        Target::QuickMask => "the Quick Mask",
    };
    if matches!(mode, Hue | Saturation | Color | Luminosity | DarkerColor | LighterColor) {
        return Err(bad(format!("{} is not available on {place}", mode.label())));
    }
    if preserve {
        return Err(bad(format!("Preserve Transparency is not available on {place}")));
    }
    if target == Target::QuickMask && contents == "history" {
        return Err(bad("History is not available on the Quick Mask"));
    }
    Ok(())
}

/// The level 50% Gray writes: 128/255, but exactly half in the Quick Mask of a 32-bit RGB document and the nearest
/// 16-bit level to half in a 16-bit one (#28267). Other targets and modes were not measured and keep 128/255.
fn half_gray(doc: &photocraft_doc::Document, p: &Value) -> f32 {
    let quick_mask = crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::QuickMask;
    match doc.depth {
        SampleType::F32 if quick_mask && doc.mode == ColorMode::Rgb => 0.5,
        SampleType::U16 if quick_mask && doc.mode == ColorMode::Rgb => 32768.0 / 65535.0,
        _ => 128.0 / 255.0,
    }
}

/// The grey a colour takes in the Quick Mask of an 8- or 16-bit Grayscale, CMYK or Lab document (the Grayscale
/// document's own swatch grey), or of an RGB document at any depth (0.30 R + 0.59 G + 0.11 B on the depth's own grid,
/// #17485, #28216, #28220; see `rgb_quick_mask_gray`). None
/// elsewhere: other 32-bit documents and the remaining modes, which were not measured, keep the channel's own conversion.
fn quick_mask_gray(s: &Session, p: &Value, c: [f32; 4]) -> Option<[f32; 4]> {
    let doc = &s.active()?.doc;
    if crate::channel_cmds::target_of(p) != crate::channel_cmds::Target::QuickMask || (doc.depth == SampleType::F32 && doc.mode != ColorMode::Rgb) {
        return None;
    }
    match doc.mode {
        ColorMode::Grayscale => Some(crate::color_cmds::swatch_in_doc(s, c)),
        ColorMode::Cmyk | ColorMode::Lab => crate::color_cmds::swatch_sgray(s, c),
        ColorMode::Rgb => rgb_quick_mask_gray(doc.depth, c),
        _ => None,
    }
}

/// An RGB colour's grey in the Quick Mask as the reference application writes it: 0.30 R + 0.59 G + 0.11 B. 8 and 16 bit
/// round in whole levels, so the .5 cases round up. 8 bit weighs on the 0..=255 grid, so pure red gives 77 where the
/// channel's own Rec.601 conversion gives 76 (#17485). 16 bit weighs on the 0..=32768 grid and scales the result to
/// the 16-bit level, so pure red gives 9830/32768 = 19660/65535, a selection of 76 (#28220). 32 bit keeps the sum of the
/// sRGB numbers unrounded (#28216); greys and colours outside 0..1 keep the channel's own conversion.
fn rgb_quick_mask_gray(depth: SampleType, c: [f32; 4]) -> Option<[f32; 4]> {
    let g = match depth {
        SampleType::U8 => {
            let lv = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
            ((30 * lv(c[0]) + 59 * lv(c[1]) + 11 * lv(c[2]) + 50) / 100) as f32 / 255.0
        }
        SampleType::U16 => {
            // Weighed on the 0..=32768 grid, as measured: red is 9830/32768, just under 76.5/255, and selects 76 (#28220).
            // Scaled to the 16-bit level in integers: grey 128 lies so near a half that float error rounds it up.
            let lv = |v: f32| (v.clamp(0.0, 1.0) * 32768.0).round() as u32;
            let w = (30 * lv(c[0]) + 59 * lv(c[1]) + 11 * lv(c[2]) + 50) / 100;
            ((w * 65535 + 16384) / 32768) as f32 / 65535.0
        }
        SampleType::F32 => {
            let [r, gr, b, _] = c;
            if (r == gr && gr == b) || [r, gr, b].iter().any(|v| !(0.0..=1.0).contains(v)) {
                return None;
            }
            0.30 * r + 0.59 * gr + 0.11 * b
        }
    };
    Some([g, g, g, c[3]])
}

/// A fill colour: the inks it was picked as when it was picked as CMYK (#4196), else plain sRGB.
fn color_source(s: &Session, c: [f32; 4], role: usize, mode: ColorMode) -> Source<'static> {
    // A colour picked as Lab in a Lab document is written as picked, not as its sRGB clip (#25356).
    if mode == ColorMode::Lab
        && c[3] >= 1.0
        && let Some((RoleModel::Lab, lab)) = s.tools.picked_role_model(role)
    {
        return Source::Lab { rgba: c, lab };
    }
    match s.tools.picked_role_cmyk(role) {
        Some(cmyk) if c[3] >= 1.0 => Source::Cmyk { rgba: c, cmyk },
        _ => Source::Color(c),
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod behind_clear_tests;

#[cfg(test)]
mod partial_opacity_tests;

#[cfg(test)]
mod special_modes_opacity_tests;

#[cfg(test)]
mod mode_by_document_tests;

#[cfg(test)]
mod threshold_mode_tests;

#[cfg(test)]
mod lab_partial_opacity_tests;

#[cfg(test)]
mod pattern_phase_tests;

#[cfg(test)]
mod off_canvas_tests;

#[cfg(test)]
mod bitmap_threshold_tests;

#[cfg(test)]
mod duotone_multichannel_modes_tests;

#[cfg(test)]
mod grayscale_color_tests;

#[cfg(test)]
mod duotone_grey_value_tests;

#[cfg(test)]
#[path = "../fill_quick_mask_mode_gray_tests.rs"]
mod fill_quick_mask_mode_gray_tests;

#[cfg(test)]
#[path = "../fill_quick_mask_red_16_bit_tests.rs"]
mod fill_quick_mask_red_16_bit_tests;

#[cfg(test)]
mod target_kind_rounding_tests;

#[cfg(test)]
mod artboard_area_tests;

#[cfg(test)]
#[path = "fill_dissolve_opacity_rounding_tests.rs"]
mod fill_dissolve_opacity_rounding_tests;

#[cfg(test)]
#[path = "../fill_quick_mask_half_gray_tests.rs"]
mod fill_quick_mask_half_gray_tests;

#[cfg(test)]
mod indexed_palette_tests;

#[cfg(test)]
mod levels_cmyk_composite_tests;

#[cfg(test)]
mod multichannel_fill_tests;

#[cfg(test)]
mod multichannel_fill_grey_level_tests;

#[cfg(test)]
#[path = "fill_multichannel_16_bit_tests.rs"]
mod fill_multichannel_16_bit_tests;

#[cfg(test)]
#[path = "../fill_quick_mask_gray_weights_tests.rs"]
mod fill_quick_mask_gray_weights_tests;

#[cfg(test)]
#[path = "../fill_quick_mask_subtract_32_bit_command_tests.rs"]
mod fill_quick_mask_subtract_32_bit_command_tests;

#[cfg(test)]
#[path = "../fill_quick_mask_opacity_steps_command_tests.rs"]
mod fill_quick_mask_opacity_steps_command_tests;

#[cfg(test)]
#[path = "../fill_history_missing_layer_tests.rs"]
mod fill_history_missing_layer_tests;

#[cfg(test)]
#[path = "fill_lab_out_of_srgb_tests.rs"]
mod fill_lab_out_of_srgb_tests;

#[cfg(test)]
#[path = "../fill_quick_mask_gray_weights_32_bit_tests.rs"]
mod fill_quick_mask_gray_weights_32_bit_tests;

#[cfg(test)]
#[path = "fill_cmyk_profile_large_area_tests.rs"]
mod fill_cmyk_profile_large_area_tests;
