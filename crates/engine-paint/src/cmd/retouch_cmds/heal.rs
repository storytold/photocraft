use photocraft_paint::StrokeRenderer;

use super::clone::{apply_clone_coverage, blend_param, clamp_samples, clone_mapping, clone_result, clone_sample};
use super::pattern_stamp::{heal_pattern_setup, paint_region};
use super::periodic;
use super::sampling::{SampleLayers, composite_region, sample_all_layers, sample_layers};
use super::{
    BlendMode, BrushSettings, CompleteParams, Document, EngineError, LayerId, MAX_STROKE_PIXELS, PixelFormat, Rect, Region, Result, Session, Stroke, Surface,
    Value, apply_coverage, bad, coverage, damage_json, flag, history_eraser_takes_time, inpaint, json, parse_brush, poisson, reject_huge_stroke,
    restore_coverage, run_stroke_job, run_stroke_then, string,
};
use photocraft_doc::ColorIndices;

/// Where a Healing Brush pattern source sits: the Pattern Stamp's placement, at its unit scale
/// and angle (#12104).
fn pattern_placement(phase: (f32, f32)) -> photocraft_compose::pattern::Placement {
    photocraft_compose::pattern::Placement::new(Rect::EMPTY, false, phase, 1.0, 0.0)
}

/// Grow a stroke's coverage map by `m` pixels of zero coverage (a Dirichlet boundary for the solve).
fn pad_coverage(bounds: Rect, cov: &[f32], m: i32) -> (Rect, Vec<f32>) {
    let g = bounds.inflate(m);
    let (w, gw) = (bounds.width() as usize, g.width() as usize);
    let mut out = vec![0.0f32; gw * g.height() as usize];
    for (i, c) in cov.iter().enumerate() {
        let (x, y) = (i % w + m as usize, i / w + m as usize);
        out[y * gw + x] = *c;
    }
    (g, out)
}

/// The part of the coverage map of `rect` that lies in `to`.
fn clip_coverage(rect: Rect, cov: &[f32], to: Rect) -> (Rect, Vec<f32>) {
    let r = rect.intersect(&to);
    if r.is_empty() {
        return (Rect::EMPTY, Vec::new());
    }
    let (left, width) = ((r.x0 - rect.x0) as usize, r.width() as usize);
    let rows = cov.chunks_exact(rect.width() as usize).skip((r.y0 - rect.y0) as usize).take(r.height() as usize);
    (r, rows.flat_map(|row| row.iter().skip(left).take(width).copied()).collect())
}

/// Seamless-clone `src` into `dst` over the mask (both regions cover the same rect). The solve runs
/// only on the mask's bounding box plus a one-pixel Dirichlet ring; the rest is `dst`.
pub(super) fn heal_region(fmt: &PixelFormat, src: &Region, dst: &Region, mask: &[bool]) -> Region {
    heal_region_with(fmt, src, dst, mask, poisson::seamless_clone)
}

/// A seamless-clone solver: width, height, channels, source, destination, mask.
type CloneSolver = fn(usize, usize, usize, &[f32], &[f32], &[bool]) -> Vec<f32>;

/// [`heal_region`] with the solver given: Proximity Match uses the one that distrusts boundary
/// pixels the translated patch does not match (#12585).
fn heal_region_with(fmt: &PixelFormat, src: &Region, dst: &Region, mask: &[bool], clone: CloneSolver) -> Region {
    let w = dst.width();
    let bbox = mask.iter().enumerate().filter(|(_, m)| **m).fold(Rect::EMPTY, |r, (i, _)| {
        let (x, y) = (dst.rect.x0 + (i % w) as i32, dst.rect.y0 + (i / w) as i32);
        r.union(&Rect::new(x, y, x + 1, y + 1))
    });
    let mut out = dst.clone();
    if bbox.is_empty() {
        return out;
    }
    let r = bbox.inflate(1).intersect(&dst.rect);
    let (s, d) = (src.crop(r), dst.crop(r));
    let m: Vec<bool> = (r.y0..r.y1).flat_map(|y| (r.x0..r.x1).map(move |x| (x, y))).map(|(x, y)| mask[dst.index(x, y)]).collect();
    let mut data = clone(d.width(), d.height(), d.ch, &s.data, &d.data, &m);
    clamp_samples(fmt, &mut data);
    let (n, rw) = (dst.ch, r.width() as usize);
    for y in r.y0..r.y1 {
        let o = out.index(r.x0, y) * n;
        let i = (y - r.y0) as usize * rw * n;
        out.data[o..o + rw * n].copy_from_slice(&data[i..i + rw * n]);
    }
    out
}

/// `src` blended onto `dst` in `mode`: the texture a Healing Brush stroke in a blend mode heals in
/// (#33968). Pixels without a source are `dst`. All three cover the same rect.
fn blended_source(fmt: &PixelFormat, src: &Region, dst: &Region, mode: BlendMode) -> Region {
    let (n, alpha) = (fmt.channels(), super::alpha_index(fmt));
    let mut out = dst.clone();
    for (pixel, sample) in out.data.chunks_exact_mut(n).zip(src.data.chunks_exact(n)) {
        // Skipped before an RGB round trip changes native CMYK or Lab values.
        if alpha.and_then(|a| sample.get(a)).is_some_and(|value| *value <= 0.0) {
            continue;
        }
        let blended = photocraft_color::blend::composite(mode, super::to_rgba(fmt, pixel), super::to_rgba(fmt, sample), 1.0);
        super::from_rgba_into(fmt, blended, pixel);
    }
    out
}

/// The reference's alert for the Healing Brush in an Indexed Color document (#12112). Bitmap,
/// Duotone and Multichannel weren't measured and heal as before.
const INDEXED_REFUSAL: &str = "Could not set the clone source because it does not work with Indexed Color images (convert image to RGB Color mode to edit).";

/// What a Healing Brush stroke takes its texture from: the sampled clone source, or - with the
/// options bar's Source control on Pattern (#12104) - the pattern's tile and placement phase,
/// both from the Pattern Stamp's rules.
enum HealedSource {
    Sampled(crate::presets::clone_source::Mapping),
    Pattern(std::sync::Arc<photocraft_compose::pattern::Tile>, (f32, f32)),
}

pub(super) fn healing_brush(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "paint.healingBrush";
    if s.active().is_some_and(|st| st.doc.mode == photocraft_color::ColorMode::Indexed) {
        return Err(EngineError::Other(INDEXED_REFUSAL.into()));
    }
    // Shared Clone Source mapping defaults to the Clone Stamp's Aligned setting. Apply
    // Healing's default to both resolution and successful-anchor bookkeeping. The UI
    // supplies a bool, so its ordinary stroke path does not copy the parameter object.
    let defaulted = p.as_object().filter(|fields| fields.get("aligned").and_then(Value::as_bool).is_none()).map(|fields| {
        let mut fields = fields.clone();
        fields.insert("aligned".into(), Value::Bool(false));
        Value::Object(fields)
    });
    let p = defaulted.as_ref().unwrap_or(p);
    let (stroke, id) = parse_brush(s, p, CMD)?;
    reject_huge_stroke(CMD, &stroke)?;
    let which = sample_layers(p, CMD)?;
    // The options bar's Source control (#12104): "pattern" takes the texture from the pattern
    // named by "pattern", resolved and tiled exactly like the Pattern Stamp's stroke, and needs
    // no sampled source point. The absent key, and a null one, is today's sampled stroke -
    // unchanged; a supplied value that is not a string is an error, as an unknown string already
    // is, so `"sourceMode": true` cannot quietly fall back to the sampled branch.
    let source_mode = match p.get("sourceMode") {
        None | Some(Value::Null) => "sampled",
        Some(v) => v.as_str().ok_or_else(|| bad(CMD, "`sourceMode` must be a string (sampled|pattern)"))?,
    };
    // The Clone Source slot is the sampled stroke's business: a pattern stroke samples nothing, so
    // a closed or incompatible source document in that slot must not refuse it. What the pattern
    // stroke takes from here is the working pixel format its tile is laid in, and the paint target
    // gives that on its own.
    let source = match source_mode {
        "pattern" => super::clone_sampling::CloneFrom::for_paint_target(p),
        _ => super::clone_sampling::resolve(s, p, CMD)?,
    };
    let mode = blend_param(p, CMD)?;
    // The options bar's Replace row (#12101): the stroke copies the source pixels without the
    // healing solve, composited through Normal. It is the command's word, not a blend
    // mode; `blend_param` already accepted it for this command alone.
    let replace = p.get("mode").and_then(Value::as_str) == Some("replace");
    let aligned = flag(p, "aligned", false);
    let healed_from = match source_mode {
        "sampled" => HealedSource::Sampled(clone_mapping(s, p, &stroke, CMD)?),
        "pattern" => {
            // `parse_brush` refuses an empty `points`; the guard keeps the index out of the code.
            let first = stroke.points.first().ok_or_else(|| bad(CMD, "`points` is empty"))?;
            let (_, tile, phase) = heal_pattern_setup(s, p, CMD, first)?;
            HealedSource::Pattern(tile, phase)
        }
        o => return Err(bad(CMD, format!("unknown sourceMode `{o}` (sampled|pattern)"))),
    };
    let off = match &healed_from {
        HealedSource::Sampled(map) => map.offset(),
        // A pattern stroke maps nothing: the tile repeats across the whole canvas.
        HealedSource::Pattern(..) => (0, 0),
    };
    // Only a sampled stroke pairs a destination with a source; a pattern stroke leaves the
    // Clone Source slot alone (#12104).
    let sampled = match &healed_from {
        HealedSource::Sampled(map) => Some(*map),
        HealedSource::Pattern(..) => None,
    };
    let (params, result_stroke) = (p.clone(), stroke.clone());
    let finish = move |s: &mut Session, dmg: Rect| {
        if let Some(map) = &sampled {
            crate::presets::clone_source::remember_mapping(s, &params, map);
        }
        clone_result(dmg, off, aligned, &params, &result_stroke)
    };
    let wrap = flag(p, "wrap", false);
    let work = move |pre: &Document, surf: &mut Surface, sel: Option<&Surface>, lock: bool| {
        // Pattern Preview: source and destination repeat across the canvas edges, so a stroke over
        // a seam heals as one patch and goes on wherever it repeats.
        let (bounds, cov) = coverage(CMD, &stroke)?;
        let (g, cov) = pad_coverage(bounds, &cov, 2);
        // Heal only on the canvas, as Patch and Spot Healing do: the solve then has a free boundary at
        // the canvas edge, where the empty pixels beyond it pulled the dab towards black (#33229).
        let (g, cov) = if wrap || replace { (g, cov) } else { clip_coverage(g, &cov, pre.bounds()) };
        if g.is_empty() {
            return Ok(Rect::EMPTY);
        }
        let fmt = source.sample_format(surf);
        // The stroke's source texture: the pattern tile laid at its placement, or the sampled
        // clone read. Both arrive in the sampling format, with a coverage channel for pixels.
        let mut src = match &healed_from {
            HealedSource::Pattern(tile, phase) => paint_region(tile, &pattern_placement(*phase), &fmt, g),
            HealedSource::Sampled(map) => clone_sample(pre, id, surf, which, &source, g, map, wrap, CMD)?,
        };
        // The solver can reconstruct positive alpha from the destination boundary even where
        // no source pixel exists. Keep source availability separate from the solved channels.
        let alpha = super::alpha_index(&fmt);
        let has_source = |pixel: &[f32]| alpha.is_none_or(|a| pixel.get(a).is_some_and(|value| *value > 0.0));
        let healed = if replace {
            // Replace (#12101): the stroke's source - sampled pixels or the pattern tile - as it
            // stands, no solve against the destination. Pixels with no source stay transparent,
            // as they do through the solver.
            src
        } else {
            // Fit the texture to the target layer or to the same composite sampling policy as the
            // source, so healing onto an empty layer matches that composite.
            let dst = if wrap { periodic::sample(pre, id, surf, which, g, CMD)? } else { super::sample(pre, id, surf, which, g) };
            let dst = if fmt.alpha && !surf.format().alpha { super::clone_sampling::opaque_alpha(dst, surf.format()) } else { dst };
            let has_src: Vec<bool> = src.data.chunks_exact(fmt.channels()).map(has_source).collect();
            // Pixels without a sampled source bound the solve. They take the destination's colour, so
            // the source passes unshifted there as in the reference, not pulled bright by a 0 (#33232).
            // Transparent parts of a pattern are not measured and stay as they were.
            if let (HealedSource::Sampled(_), Some(a)) = (&healed_from, alpha) {
                for ((pixel, ground), has) in src.data.chunks_exact_mut(fmt.channels()).zip(dst.data.chunks_exact(fmt.channels())).zip(&has_src) {
                    if !has {
                        pixel[..a].copy_from_slice(&ground[..a]);
                    }
                }
            }
            let mask: Vec<bool> = cov.iter().zip(&has_src).map(|(c, has)| *c > 0.0 && *has).collect();
            // The mode blends the source with the destination before the solve, as in the reference:
            // blending the healed result instead changes plain areas (#33968).
            let blended = (mode != BlendMode::Normal).then(|| blended_source(&fmt, &src, &dst, mode));
            let mut healed = heal_region(&fmt, blended.as_ref().unwrap_or(&src), &dst, &mask);
            for (pixel, has) in healed.data.chunks_exact_mut(fmt.channels()).zip(&has_src) {
                if !has {
                    pixel.fill(0.0);
                }
            }
            healed
        };
        if wrap {
            return periodic::stroke(pre, surf, &stroke, sel, lock, BlendMode::Normal, false, CMD, fmt, |_, r| {
                let part = healed.crop(r);
                if part.rect == r { Ok(part) } else { Err(bad(CMD, "the healed patch does not cover the stroke")) }
            });
        }
        Ok(apply_clone_coverage(surf, g, &cov, stroke.brush.opacity, sel, lock, &healed, BlendMode::Normal))
    };
    run_stroke_job(s, "Healing Brush", id, p, work, finish)
}

/// The regular History Brush cannot find the masked layer in its selected history state.
pub const HISTORY_BRUSH_MISSING_LAYER: &str = "The selected history state has no matching layer for the History Brush.";
/// The regular History Brush cannot find the targeted mask or channel in its selected history state.
pub const HISTORY_BRUSH_MISSING_CHANNEL: &str = "The selected history state has no matching channel for the History Brush.";

/// The History Brush's layer and source alerts (#12850), measured on a layer's pixels only.
pub const HISTORY_BRUSH_LOCKED: &str = "Could not use the history brush because the layer is locked.";
pub const HISTORY_BRUSH_GROUP: &str = "Could not use the history brush because the pixels in a group cannot be edited without merging the group.";
pub const HISTORY_BRUSH_LACKS_LAYER: &str = "Could not use the history brush because the history state does not contain a corresponding layer.";
pub const HISTORY_BRUSH_CANVAS_SIZE: &str = "Could not use the history brush because the current canvas size does not match that of the history state.";
pub const HISTORY_BRUSH_NO_SOURCE: &str = "Could not use the history brush because no history state has been designated as the source for painting.";

/// Whether the History Brush's measured texts (#12850) apply: its own stroke (not Erase to History)
/// on a layer's pixels, outside Indexed and Bitmap documents (not measured, they keep today's errors).
fn history_brush_measured(st: &crate::DocState, cmd: &str, p: &Value) -> bool {
    use crate::channel_cmds::{Target, target_of};
    cmd == "paint.historyBrush"
        && !flag(p, "eraseToHistory", false)
        && target_of(p) == Target::Pixels
        && !matches!(st.doc.mode, photocraft_color::ColorMode::Indexed | photocraft_color::ColorMode::Bitmap)
}

/// The History Brush's precondition: a pixel layer, with the measured group alert when a group
/// without a mask is active. A group's targeted mask still paints.
pub(super) fn history_brush_enabled(s: &Session) -> std::result::Result<(), String> {
    super::has_pixel_layer(s).map_err(|why| match crate::active_layer_of(s) {
        Ok(l) if l.is_group() => HISTORY_BRUSH_GROUP.into(),
        _ => why,
    })
}

/// The History Brush's refusal on a layer's pixels, if any, for the canvas's press preflight: its
/// group, locks or source are checked here so the alert opens at the press, not on release. The
/// engine command returns the same texts.
pub fn history_brush_refusal(s: &Session, p: &Value) -> Option<String> {
    use crate::channel_cmds::{Target, target_of};
    if target_of(p) != Target::Pixels {
        return None;
    }
    let id = crate::commands::layer_param(s, p).ok()?;
    let why = history_source(s, Some(id), p, "paint.historyBrush").err()?.to_string();
    // Only the measured refusals (#12850) become press alerts; format and bit-depth errors from the
    // source keep the status-bar path they had before.
    const MEASURED: [&str; 5] =
        [HISTORY_BRUSH_NO_SOURCE, HISTORY_BRUSH_CANVAS_SIZE, HISTORY_BRUSH_LACKS_LAYER, HISTORY_BRUSH_MISSING_LAYER, HISTORY_BRUSH_MISSING_CHANNEL];
    MEASURED.contains(&why.as_str()).then_some(why)
}

/// The History Brush's source: the targeted surface (pixels, mask, channel) as it was in History
/// panel row `state` or snapshot `snapshot` (default: the source set in the History panel,
/// `history.setSource`, else the oldest state still held, the "Open" state unless trimmed).
/// A layer that did not exist in that state has no pixels there. From a state holding a single
/// pixel layer, Background or not, the History Brush and the Art History Brush paint such a layer
/// with that layer's pixels at the same document coordinates (#12620, observed in Photoshop
/// 28.0.0); from any other state they refuse it as Photoshop's do. `eraseToHistory` (the Eraser's
/// Erase to History option) paints such a layer with that layer's own pixels (its opacity not
/// applied) from a state holding a single layer, Background or not, or past its path with a
/// shape's solid colour, else white, and refuses it from any other state: observed in Photoshop
/// 27.11.0, where a state with a second layer, even an empty one, gives an error. For the two
/// brushes, a single group, type layer, shape or smart object, or a source in another colour mode
/// or bit depth (Image › Mode › Indexed Color flattens into a new layer), wasn't measured and is
/// refused as before.
pub(super) fn history_source(s: &Session, id: Option<LayerId>, p: &Value, cmd: &str) -> Result<Surface> {
    history_source_indexed(s, id, p, cmd, None).map(|source| source.surface)
}

/// [`history_source`], and whether an Indexed source was repainted with an index past the end of the
/// current colour table (#17840), which a Threshold restore keeps (`restore_threshold`).
pub(super) fn history_source_past_end(s: &Session, id: Option<LayerId>, p: &Value, cmd: &str) -> Result<(Surface, bool)> {
    history_source_indexed(s, id, p, cmd, None).map(|source| (source.surface, source.past_end))
}

/// What a History Brush stroke paints from.
struct HistorySource {
    surface: Surface,
    /// An Indexed source was repainted with an index past the end of the current colour table (#17840).
    past_end: bool,
    /// The palette index of each pixel of the source (#22247): of a repainted source, and of a source
    /// state Erase to History reads in an Indexed document whose table it shares.
    indices: Option<Surface>,
}

impl HistorySource {
    fn plain(surface: Surface) -> Self {
        HistorySource { surface, past_end: false, indices: None }
    }
}

/// Record the palette indices of an Indexed layer after a History Brush stroke from a repainted
/// source (#22247). A pixel the stroke set to the source's colour takes the source's index; any
/// other keeps its index while that was known, else takes the current table's nearest entry: an
/// opaque one for a pixel that isn't clear, as in Color Table. Nor does such a pixel take the
/// transparent entry from the source. `coverage`: the stroke's coverage, its opacity and the least
/// coverage times opacity that paints a pixel, which says a pixel was painted even when its colour
/// did not change. Without `source_indices` (the source's own are not known) a painted pixel keeps
/// its index where its colour did not change, else takes the nearest entry. With neither
/// `source_indices` nor known indices of the layer before the stroke nothing is recorded: Color
/// Table takes the nearest entry for each pixel then.
fn record_painted_indices(
    pre: &Document,
    doc: &mut Document,
    id: LayerId,
    source: &Surface,
    source_indices: Option<&Surface>,
    coverage: Option<(Rect, Vec<f32>, f32, f32)>,
    damage: Rect,
) {
    let (Some(before), Some(after), Some(table)) = (pre.layer(id).and_then(|l| l.surface()), doc.layer(id).and_then(|l| l.surface()), &doc.color_table) else {
        return;
    };
    let fmt = after.format();
    let n = fmt.channels();
    let r = after.content_bounds();
    if r.is_empty() || n < 3 || before.format() != fmt || source.format() != fmt {
        return;
    }
    let known = pre.color_indices.as_ref().filter(|map| map.holds(id, before));
    // With no known indices on either side every pixel would take the nearest entry, as Color
    // Table does for pixels without known indices: skip the scan of the content bounds.
    if known.is_none() && source_indices.is_none() {
        return;
    }
    // A map may have entries beyond the content bounds, for example after import. Do not
    // retain them if a later stroke expands the surface into those positions again.
    let reusable = known.filter(|map| indices_within(&map.indices, r));
    let (work, mut indices) = match reusable {
        Some(map) => (r.intersect(&damage), map.indices.clone()),
        None => (r, Surface::new(PixelFormat::GRAY8)),
    };
    let rgb8 = |q: &[f32]| {
        let c = photocraft_raster::to_rgba(&fmt, q);
        [c[0], c[1], c[2]].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
    };
    let mut cache = std::collections::HashMap::<([u8; 3], bool), u8>::new();
    let mut after_pixels = Vec::new();
    let mut old_pixels = Vec::new();
    let mut source_pixels = Vec::new();
    let mut selected = Vec::new();
    let mut recorded = Vec::new();
    for tile in work.tiles() {
        let rect = tile.rect().intersect(&work);
        let changed = rect.intersect(&damage);
        let width = rect.width() as usize;
        let changed_width = changed.width() as usize;
        let known_indices = known.map(|map| map.indices.to_interleaved(rect));
        after.read_region_into(rect, &mut after_pixels);
        let painted_indices = if changed.is_empty() {
            Vec::new()
        } else {
            before.read_region_into(changed, &mut old_pixels);
            source.read_region_into(changed, &mut source_pixels);
            source_indices.map(|indices| indices.to_interleaved(changed)).unwrap_or_default()
        };
        selected.resize(changed_width, 1.0);
        recorded.clear();
        for y in rect.y0..rect.y1 {
            if let Some(selection) = &pre.selection
                && y >= changed.y0
                && y < changed.y1
            {
                selection.sample_row_strided(y, changed.x0, 1, 0, &mut selected);
            }
            for x in rect.x0..rect.x1 {
                let i = (y - rect.y0) as usize * width + (x - rect.x0) as usize;
                let new = &after_pixels[i * n..(i + 1) * n];
                let existing = known_indices.as_ref().map(|map| map[i]);
                let color = rgb8(new);
                let clear = photocraft_raster::to_rgba(&fmt, new)[3] <= 0.0;
                let index = if changed.contains(x, y) {
                    let col = (x - changed.x0) as usize;
                    let j = (y - changed.y0) as usize * changed_width + col;
                    let old = &old_pixels[j * n..(j + 1) * n];
                    let from = &source_pixels[j * n..(j + 1) * n];
                    let covered = coverage.as_ref().is_some_and(|(bounds, cov, opacity, least)| {
                        bounds.contains(x, y)
                            && cov
                                .get((y - bounds.y0) as usize * bounds.width() as usize + (x - bounds.x0) as usize)
                                .is_some_and(|c| c * opacity * selected[col] >= *least)
                    });
                    if (covered || old != new) && color == rgb8(from) && !painted_indices.is_empty() {
                        Some(painted_indices[j]).filter(|&k| clear || table.transparent != Some(k))
                    } else if old == new {
                        existing
                    } else {
                        None
                    }
                } else {
                    existing
                };
                recorded.push(index.unwrap_or_else(|| {
                    *cache.entry((color, clear)).or_insert_with(|| {
                        let c = color.map(|v| f32::from(v) / 255.0);
                        u8::try_from(if clear { table.nearest(c) } else { table.nearest_paint(c) }).unwrap_or(0)
                    })
                }));
            }
        }
        if indices.try_write_interleaved(rect, &recorded).is_err() {
            doc.color_indices = None;
            return;
        }
    }
    doc.color_indices = Some(ColorIndices { layer: id, pixels: after.clone(), indices });
}

/// Whether every non-default index lies within the layer's current content bounds. Tiles fully
/// inside `bounds` need no pixel inspection, including allocated all-zero tiles.
fn indices_within(indices: &Surface, bounds: Rect) -> bool {
    let default = indices.default_bytes();
    if default != [0] {
        return false;
    }
    indices.tiles().all(|(coord, tile)| {
        let tile_rect = coord.rect();
        if bounds.contains_rect(&tile_rect) {
            return true;
        }
        tile.content_bounds(default).is_none_or(|(x0, y0, x1, y1)| {
            let occupied = Rect::new(x0.into(), y0.into(), x1.into(), y1.into()).translate(tile_rect.x0, tile_rect.y0);
            bounds.contains_rect(&occupied)
        })
    })
}

fn history_source_indexed(s: &Session, id: Option<LayerId>, p: &Value, cmd: &str, within: Option<Rect>) -> Result<HistorySource> {
    use crate::channel_cmds::{Target, target_of};
    use crate::history_source::{SourceRefusal, checked_source};

    let st = s.active().ok_or(EngineError::NoDocument)?;
    let target = target_of(p);
    let erase = flag(p, "eraseToHistory", false);
    let measured = history_brush_measured(st, cmd, p);
    let source_doc = match checked_source(st, p, cmd)? {
        Ok(doc) => doc,
        Err(why) if measured => {
            // The History Brush's own text for its source refusals (#12850); the Art History
            // Brush and Fill › History word them themselves.
            let why = match why {
                SourceRefusal::NoSource => HISTORY_BRUSH_NO_SOURCE.to_owned(),
                SourceRefusal::CanvasSize { .. } => HISTORY_BRUSH_CANVAS_SIZE.to_owned(),
            };
            return Err(EngineError::Other(why));
        }
        Err(_) => crate::history_source::paint_source(st, p, cmd)?,
    };
    // Check before looking up the layer: an Indexed conversion can replace it.
    if cmd == "paint.historyBrush" {
        if erase {
            if source_doc.mode != st.doc.mode {
                return Err(EngineError::Other(crate::history_source::ERASER_MODE_MISMATCH.into()));
            }
        } else {
            crate::history_source::refuse_other_format(st, &source_doc)?;
        }
    }
    let missing = || {
        EngineError::Other(
            if measured { HISTORY_BRUSH_LACKS_LAYER } else { "the target did not exist (as pixels, a mask or a channel) in that history state" }.into(),
        )
    };
    match crate::history_source::read_source_target(&st.doc, source_doc.as_ref(), id, p) {
        Ok(surf) => {
            // A Threshold History Eraser stroke restores the source's own indices
            // where they are known and the source's table is the current one: an index means the
            // same entry then, which colours of one value can't tell apart.
            let indices = id
                .filter(|_| {
                    erase && target == Target::Pixels && st.doc.mode == photocraft_color::ColorMode::Indexed && source_doc.color_table == st.doc.color_table
                })
                .and_then(|id| source_doc.color_indices.as_ref().filter(|c| c.holds(id, surf)))
                .map(|c| c.indices.clone());
            Ok(HistorySource { surface: surf.clone(), past_end: false, indices })
        }
        // Image › Mode › Indexed Color again replaces the layers with a new Background: the
        // Background is the same layer for the source, and its pixels keep their palette indices
        // in the current table (#17840). A Color Table edit keeps the layer, so it isn't here.
        Err(_)
            if cmd == "paint.historyBrush"
                && !erase
                && target == Target::Pixels
                && (source_doc.mode, st.doc.mode) == (photocraft_color::ColorMode::Indexed, photocraft_color::ColorMode::Indexed)
                && id.is_some_and(|id| st.doc.is_background(id))
                && source_doc.background().is_some()
                && st.doc.color_table.is_some()
                && source_doc.color_table.is_some() =>
        {
            let (layer, to) = source_doc.background().zip(st.doc.color_table.as_ref()).ok_or_else(missing)?;
            let (surface, past_end, indices) = crate::history_source::indexed_with_current_table(&source_doc, layer, to, within).ok_or_else(missing)?;
            Ok(HistorySource { surface, past_end, indices: Some(indices) })
        }
        Err(_)
            if cmd == "paint.historyBrush"
                && erase
                && target == Target::Mask
                && id.is_some_and(|id| source_doc.layer(id).is_none() && st.doc.layer(id).is_some_and(|layer| layer.mask.is_some())) =>
        {
            // A missing layer is distinct from an existing layer without a mask. Only the former
            // was measured for the History Eraser.
            Err(EngineError::Other("Cannot erase to history because the source history state has no matching layer.".into()))
        }
        Err(_)
            if target == Target::Pixels
                && source_doc.layers.len() == 1
                && (erase
                    || (matches!(cmd, "paint.historyBrush" | "paint.artHistoryBrush")
                        && (source_doc.mode, source_doc.depth) == (st.doc.mode, st.doc.depth)
                        && source_doc.layers.first().is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Raster(_))))) =>
        {
            let fmt = id.and_then(|id| st.doc.layer(id)).and_then(|l| l.surface()).map(Surface::format).ok_or_else(missing)?;
            let only = source_doc.layers.first().ok_or_else(missing)?;
            // A shape paints past its path, as in Photoshop: a solid fill its colour, and a gradient,
            // a pattern or no fill plain white, whatever its outline.
            if let photocraft_doc::LayerContent::Shape(shape) = &only.content {
                let color = match &shape.fill {
                    Some(photocraft_doc::Fill::Solid(color)) => *color,
                    _ => photocraft_color::Color::WHITE,
                };
                let c = color.in_mode(fmt.mode);
                let mut pixel = c.c.get(..fmt.mode.color_channels()).unwrap_or_default().to_vec();
                if fmt.alpha {
                    pixel.push(c.alpha);
                }
                return Ok(HistorySource::plain(Surface::with_default(fmt, &pixel)));
            }
            let only = only.surface().ok_or_else(missing)?;
            Ok(HistorySource::plain(if only.format() == fmt { only.clone() } else { only.convert(fmt) }))
        }
        Err(_) if cmd == "paint.historyBrush" && !erase => {
            let message = match target {
                Target::Mask if id.is_some_and(|id| st.doc.layer(id).is_some_and(|layer| layer.mask.is_some())) => {
                    if id.is_some_and(|id| source_doc.layer(id).is_none()) { HISTORY_BRUSH_MISSING_LAYER } else { HISTORY_BRUSH_MISSING_CHANNEL }
                }
                Target::Alpha(i) if st.doc.channels.get(i).is_some_and(|channel| channel.spot.is_none()) => HISTORY_BRUSH_MISSING_CHANNEL,
                Target::QuickMask if st.doc.quick_mask.is_some() => HISTORY_BRUSH_MISSING_CHANNEL,
                _ => return Err(missing()),
            };
            Err(EngineError::Other(message.into()))
        }
        Err(_) => Err(missing()),
    }
}

/// `src` in format `fmt` over `r`: the surface itself when the formats match, else only the tiles
/// `r` touches converted (a small stroke on a large image converts a few tiles, not the whole
/// source; it reads within `r` exactly as a full conversion would, #11594).
pub(super) fn source_in_format(src: Surface, fmt: PixelFormat, r: Rect) -> Surface {
    if src.format() == fmt { src } else { convert_source(&src, fmt, r) }
}

/// `src` converted to `fmt` over `r` (the tiles `r` touches).
pub(super) fn convert_source(src: &Surface, fmt: PixelFormat, r: Rect) -> Surface {
    #[cfg(test)]
    if FULL_CONVERSION.with(std::cell::Cell::get) {
        return src.convert(fmt);
    }
    let out = src.convert_region(fmt, r);
    #[cfg(test)]
    CONVERTED_TILES.with(|c| c.set(c.get() + out.tile_count()));
    out
}

#[cfg(test)]
thread_local! {
    /// Tests set this to convert history sources whole, as before #11594: the oracle the
    /// region-limited conversion must match bit for bit.
    pub(super) static FULL_CONVERSION: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The tiles the region-limited conversion has produced on this thread: tests bound a
    /// command's conversion work with it.
    pub(super) static CONVERTED_TILES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Erase to History uses the Pencil Eraser's format-dependent tip in Pencil mode.
pub(super) fn history_eraser_renderer(stroke: &Stroke, p: &Value, format: PixelFormat) -> StrokeRenderer {
    let tip_format = (flag(p, "pencil", false) && !flag(p, "block", false)).then_some(format);
    StrokeRenderer::for_coverage(&stroke.brush, tip_format, 1.0)
}

/// The History Brush has the same restricted blend modes as Fill in Indexed and Bitmap documents.
pub fn history_brush_greyed_modes(mode: photocraft_color::ColorMode) -> &'static [BlendMode] {
    use photocraft_color::{ColorMode, SampleType};
    match mode {
        ColorMode::Indexed | ColorMode::Bitmap => crate::pixel_fill::greyed_modes(mode, SampleType::U8),
        _ => &[],
    }
}

/// Check the mode of a History Brush stroke, including the Eraser's Erase to History exception.
pub fn history_mode(s: &Session, p: &Value) -> Result<BlendMode> {
    const CMD: &str = "paint.historyBrush";
    let mode = if history_behind(p) { BlendMode::Normal } else { blend_param(p, CMD)? };
    if !flag(p, "eraseToHistory", false)
        && let Some(st) = s.active()
        && history_brush_greyed_modes(st.doc.mode).contains(&mode)
    {
        return Err(bad(CMD, format!("{} is unavailable for the History Brush in this color mode", mode.label())));
    }
    // Behind is greyed with the restricted Indexed and Bitmap lists (#12849): refused rather than
    // laid as a Threshold restore.
    if history_behind(p) && !flag(p, "eraseToHistory", false) && s.active().is_some_and(|st| !history_brush_greyed_modes(st.doc.mode).is_empty()) {
        return Err(bad(CMD, "Behind is unavailable for the History Brush in this color mode"));
    }
    Ok(mode)
}

/// Whether a History Brush stroke scatters whole source pixels: Dissolve on a layer's pixels, in
/// every colour mode as the Brush does. Erase to History scatters in Indexed Color and Bitmap
/// documents only (#17839; not measured elsewhere). The commit and the live stroke share this
/// condition.
pub(super) fn history_brush_scatters(mode: BlendMode, p: &Value, doc_mode: photocraft_color::ColorMode) -> bool {
    use photocraft_color::ColorMode;
    mode == BlendMode::Dissolve && super::targets_pixels(p) && (!flag(p, "eraseToHistory", false) || matches!(doc_mode, ColorMode::Indexed | ColorMode::Bitmap))
}

/// Whether a History Brush stroke with params `p` (not Erase to History) paints a mask whose locked
/// alert was measured (#28462), outside Indexed and Bitmap documents.
fn history_brush_mask_target(st: &crate::DocState, layer: &photocraft_doc::Layer, p: &Value) -> bool {
    use crate::channel_cmds::{Target, target_of};
    target_of(p) == Target::Mask
        && !flag(p, "eraseToHistory", false)
        && !matches!(st.doc.mode, photocraft_color::ColorMode::Indexed | photocraft_color::ColorMode::Bitmap)
        && photocraft_engine_core::hidden_target::history_brush_mask_measured(layer)
}

/// The History Brush's group and locks on a layer's pixels, with the reference application's alert
/// texts (#12850), and Lock All on a pixel layer's mask (#28462); the other locks let the mask be
/// painted. A channel target and the other masks keep the shared refusals (not measured).
fn refuse_history_brush_layer(s: &Session, id: Option<LayerId>, p: &Value) -> Result<()> {
    // Erase to History, a channel target and Indexed or Bitmap documents keep the shared
    // refusals; the measured texts are the History Brush's alone (#12850).
    let (Some(id), Some(st)) = (id, s.active()) else { return Ok(()) };
    let Some(layer) = st.doc.layer(id) else { return Ok(()) };
    if history_brush_mask_target(st, layer, p) {
        return if st.doc.effective_locks(id).all { Err(EngineError::Other(HISTORY_BRUSH_LOCKED.into())) } else { Ok(()) };
    }
    if !history_brush_measured(st, "paint.historyBrush", p) {
        return Ok(());
    }
    if layer.is_group() {
        return Err(EngineError::Other(HISTORY_BRUSH_GROUP.into()));
    }
    let locks = st.doc.effective_locks(id);
    if locks.all || locks.pixels {
        return Err(EngineError::Other(HISTORY_BRUSH_LOCKED.into()));
    }
    Ok(())
}

/// Behind (#12849), as the Pattern Stamp's: a painting mode, not a blend mode. The source goes
/// beneath the layer's pixels in Normal, so it shows only where the layer is transparent.
pub(super) fn history_behind(p: &Value) -> bool {
    p.get("mode").and_then(Value::as_str).is_some_and(|m| m.eq_ignore_ascii_case("behind"))
}

/// `paint.historyBrush`: paints the stroke from the `history_source` surface. With `eraseToHistory`
/// it is the Eraser's Erase to History, and its History row says History Eraser.
pub(super) fn history_brush(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "paint.historyBrush";
    let (stroke, id) = parse_brush(s, p, CMD)?;
    let mode = history_mode(s, p)?;
    // The coverage and the source region below are both dense over the stroke's bounds, so a
    // thin stroke across a large canvas would still ask for the whole box. Refuse it from the
    // points and brush size, before the source surface is cloned or anything is rendered (#4961).
    reject_huge_stroke(CMD, &stroke)?;
    let timed = stroke.brush.build_up && history_eraser_takes_time(s, p, CMD);
    let erase = flag(p, "eraseToHistory", false);
    let behind = !erase && history_behind(p);
    // #17837: in Indexed Color and Bitmap documents, History Brush works as Threshold: a hard
    // aliased disc regardless of hardness, opacity < 50 % changes nothing while still recording
    // "History Brush", >= 50 % copies full source pixels. Flow is ignored, on a click as on a
    // drag (#27100).
    let doc_mode = s.active().map(|st| st.doc.mode);
    let threshold = threshold_eligible(s, p, mode, &stroke.brush);
    // The live preview of a Threshold stroke paints through `restore_threshold` too (#20096), but
    // the stroke renders itself here rather than taking the previewed pixels.
    let live = s.live_commit.take().filter(|l| !threshold && l.matches(s, CMD, p, &stroke.points));
    let from_live = live.is_some();
    // The stroke a Threshold restore paints: a hard aliased disc at full Flow. Its dab
    // spacing can differ from the brush's, so the source region below comes from it too.
    let threshold_stroke = threshold.then(|| Stroke { brush: threshold_brush(&stroke.brush), points: stroke.points.clone() });
    let painted = threshold_stroke.as_ref().unwrap_or(&stroke);
    // A stroke reads only its own region of the source, so an Indexed source is repainted there only.
    let within = if doc_mode == Some(photocraft_color::ColorMode::Indexed) {
        let (bounds, _) = photocraft_paint::retouch::history_brush_coverage_within(painted, MAX_STROKE_PIXELS)
            .ok_or_else(|| bad(CMD, "History Brush exceeded the stroke budget or coverage allocation failed"))?;
        Some(bounds.inflate(2))
    } else {
        None
    };
    // A mask's lock is refused before the source (#28462), a layer's pixels after it (#12850).
    let mask = crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Mask;
    if mask {
        refuse_history_brush_layer(s, id, p)?;
    }
    let HistorySource { surface: src_surface, past_end, indices: source_indices } = history_source_indexed(s, id, p, CMD, within)?;
    if !mask {
        refuse_history_brush_layer(s, id, p)?;
    }
    let label = if erase { "History Eraser" } else { "History Brush" };
    // What the painted pixels' indices are read from.
    // Of the History Eraser's strokes only an Indexed Threshold one records, even without the
    // source's: it keeps the index of every pixel it leaves as it was, below half opacity too.
    // The other modes' footprints are not the recorder's, so they record none.
    let records = if erase { threshold } else { source_indices.is_some() };
    let repainted = records.then(|| (src_surface.clone(), source_indices));
    let paint_stroke = |pre: &Document, surf: &mut Surface, sel: Option<&Surface>, lock: bool| {
        if let Some(l) = live {
            *surf = l.surface;
            return Ok(l.bounds);
        }
        let (bounds, cov) = if timed {
            photocraft_paint::retouch::stationary_airbrush_coverage_within(&stroke, MAX_STROKE_PIXELS)
                .ok_or_else(|| bad(CMD, "Erase to History exceeded the stroke budget. Use a smaller brush or a shorter stroke."))?
        } else if erase && !threshold {
            photocraft_paint::retouch::coverage_with_renderer(&stroke, MAX_STROKE_PIXELS, history_eraser_renderer(&stroke, p, surf.format()))
                .ok_or_else(|| bad(CMD, format!("stroke too large (at most {MAX_STROKE_PIXELS} px)")))?
        } else {
            photocraft_paint::retouch::history_brush_coverage_within(painted, MAX_STROKE_PIXELS)
                .ok_or_else(|| bad(CMD, format!("stroke too large (at most {MAX_STROKE_PIXELS} px)")))?
        };
        let paint = Region::read(&source_in_format(src_surface, surf.format(), bounds), bounds);
        if threshold {
            let before = surf.clone();
            let mix =
                photocraft_paint::retouch::CoverageMix { rect: bounds, cov: &cov, opacity: stroke.brush.opacity, selection: sel, lock_transparency: lock };
            Ok(restore_threshold(pre, &before, surf, &mix, &paint, mode, past_end))
        } else if behind {
            Ok(super::pattern_stamp::lay_coverage(surf, bounds, &cov, stroke.brush.opacity, sel, lock, &paint, mode, true))
        } else if history_brush_scatters(mode, p, pre.mode) {
            let mix =
                photocraft_paint::retouch::CoverageMix { rect: bounds, cov: &cov, opacity: stroke.brush.opacity, selection: sel, lock_transparency: lock };
            Ok(photocraft_paint::retouch::restore_coverage_dissolve(surf, &mix, &paint, stroke.brush.seed))
        } else {
            Ok(restore_coverage(surf, bounds, &cov, stroke.brush.opacity, sel, lock, &paint, mode))
        }
    };
    let dmg = run_stroke_then(s, label, id, p, paint_stroke, |pre, doc, damage| {
        if let (Some(id), Some((source, indices))) = (id, &repainted) {
            // A stroke paints where its coverage says, changed colour or not: from half for a
            // Threshold stroke, anywhere above nothing for a blended or Dissolve one.
            let least = if threshold { 0.5 } else { f32::MIN_POSITIVE };
            let coverage = photocraft_paint::retouch::history_brush_coverage_within(painted, MAX_STROKE_PIXELS)
                .map(|(bounds, cov)| (bounds, cov, painted.brush.opacity, least));
            record_painted_indices(pre, doc, id, source, indices.as_ref(), coverage, damage);
        }
    })?;
    let mut r = json!({ "damage": damage_json(dmg) });
    if from_live {
        r["fromLive"] = json!(true);
    }
    Ok(r)
}

/// The History Brush restores whole pixels at any Flow in Indexed Color and Bitmap (#17837,
/// #27100). For Erase to History this was measured in Indexed Color without a transparent
/// entry, outside Block and Airbrush (#29354). Dissolve keeps its own scattering rule.
pub(super) fn threshold_eligible(s: &Session, p: &Value, mode: BlendMode, brush: &BrushSettings) -> bool {
    use photocraft_color::ColorMode;
    if !super::targets_pixels(p) || mode == BlendMode::Dissolve {
        return false;
    }
    let Some(st) = s.active() else { return false };
    if !flag(p, "eraseToHistory", false) {
        return matches!(st.doc.mode, ColorMode::Indexed | ColorMode::Bitmap);
    }
    st.doc.mode == ColorMode::Indexed
        && st.doc.color_table.as_ref().is_some_and(|table| table.transparent.is_none())
        && !flag(p, "block", false)
        && !brush.build_up
}

/// The brush a Threshold History Brush stroke renders its coverage with: a hard aliased tip at
/// full Flow, so overlapping dabs never leave part of the source's weight (#27100).
pub(super) fn threshold_brush(brush: &BrushSettings) -> BrushSettings {
    let mut b = brush.clone();
    b.aliased = true;
    b.hardness = 1.0;
    b.flow = 1.0;
    b
}

/// Paint a Threshold History Brush stroke (#17837) onto `surf`: `before` is `surf` before the
/// stroke. Both the commit and the live preview paint through here, so the preview shows what
/// is committed (#20096).
pub(super) fn restore_threshold(
    pre: &Document,
    before: &Surface,
    surf: &mut Surface,
    mix: &photocraft_paint::retouch::CoverageMix<'_>,
    paint: &Region,
    mode: BlendMode,
    past_end: bool,
) -> Rect {
    let dmg = photocraft_paint::retouch::restore_coverage_threshold(surf, mix, paint, mode);
    // The colour-table pass sets alpha to 0 or 1 and sends alpha below 0.5 to the transparent
    // entry. Lock Transparent Pixels keeps the alpha the compositor left, partial alpha included,
    // so map the colours as opaque and put that alpha back after.
    let composited = mix.lock_transparency.then(|| surf.clone());
    let mut opaque_before = None;
    if composited.is_some() {
        // Both sides, so pixels the stroke left alone still read as unchanged.
        set_alpha(surf, dmg, None);
        let mut b = before.clone();
        set_alpha(&mut b, dmg, None);
        opaque_before = Some(b);
    }
    let before = opaque_before.as_ref().unwrap_or(before);
    match pre.mode {
        photocraft_color::ColorMode::Indexed => {
            if let Some(table) = &pre.color_table {
                // An index past the end of the table was repainted black: keep it.
                let mut table = table.clone();
                if past_end {
                    table.colors.push([0, 0, 0]);
                }
                crate::brush_cmds::keep_in_color_table(&table, before, surf, dmg);
            }
        }
        photocraft_color::ColorMode::Bitmap => {
            let bw = photocraft_doc::ColorTable { colors: vec![[0, 0, 0], [255, 255, 255]], transparent: None };
            crate::brush_cmds::keep_in_color_table(&bw, before, surf, dmg);
        }
        _ => {}
    }
    if let Some(kept) = &composited {
        set_alpha(surf, dmg, Some(kept));
    }
    dmg
}

/// Set the alpha of `surf` over `r` to the alpha of `kept`, or to opaque without one, leaving the
/// colour channels alone.
fn set_alpha(surf: &mut Surface, r: Rect, kept: Option<&Surface>) {
    let fmt = surf.format();
    if !fmt.alpha || r.is_empty() {
        return;
    }
    let n = fmt.channels();
    for tc in r.tiles() {
        let t = tc.rect().intersect(&r);
        if t.is_empty() || !surf.has_tiles_in(t) {
            continue;
        }
        let mut data = surf.read_region(t);
        match kept {
            Some(kept) => {
                let src = kept.read_region(t);
                for (q, k) in data.chunks_exact_mut(n).zip(src.chunks_exact(n)) {
                    q[n - 1] = k[n - 1];
                }
            }
            None => data.chunks_exact_mut(n).for_each(|q| q[n - 1] = 1.0),
        }
        surf.write_region(t, &data);
    }
}

// ---------------------------------------------------------------------------------------------
// Spot Healing
// ---------------------------------------------------------------------------------------------

/// Dilate a mask by `r` pixels (square structuring element).
fn dilate(w: usize, h: usize, m: &[bool], r: usize) -> Vec<bool> {
    let mut tmp = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            if m[y * w + x] {
                for xx in x.saturating_sub(r)..(x + r + 1).min(w) {
                    tmp[y * w + xx] = true;
                }
            }
        }
    }
    let mut out = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            if tmp[y * w + x] {
                for yy in y.saturating_sub(r)..(y + r + 1).min(h) {
                    out[yy * w + x] = true;
                }
            }
        }
    }
    out
}

/// Copy a translated Proximity Match patch from the *pre-healing* pixels. Reading
/// `out` here would make overlapping offsets repeatedly copy the pixels just written,
/// leaving streaks instead of the selected source texture.
pub(super) fn proximity_source_patch(img: &[f32], w: usize, h: usize, ch: usize, mask: &[bool], dx: i32, dy: i32) -> Option<Vec<f32>> {
    if w == 0 || h == 0 || ch == 0 || mask.len() != w.checked_mul(h)? || img.len() != mask.len().checked_mul(ch)? {
        return None;
    }
    let mut out = img.to_vec();
    for (p, masked) in mask.iter().enumerate() {
        if !masked {
            continue;
        }
        let x = i32::try_from(p % w).ok()?.checked_add(dx)?;
        let y = i32::try_from(p / w).ok()?.checked_add(dy)?;
        if x < 0 || y < 0 || x >= i32::try_from(w).ok()? || y >= i32::try_from(h).ok()? {
            return None;
        }
        let src = (usize::try_from(y).ok()?.checked_mul(w)? + usize::try_from(x).ok()?).checked_mul(ch)?;
        let dst = p.checked_mul(ch)?;
        out.get_mut(dst..dst + ch)?.copy_from_slice(img.get(src..src + ch)?);
    }
    Some(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SpotType {
    ContentAware,
    CreateTexture,
    ProximityMatch,
}

/// When the intact pixels around a dab form an exact tile, copying that tile in phase avoids
/// importing unrelated patches from the wider sampling window. Require a whole repeat on every
/// side and agreement throughout the visible part, including the corners inside the dab's box.
fn repeating_patch(img: &Region, hole: &[bool], bounds: Rect, fmt: &PixelFormat) -> Option<Vec<f32>> {
    // Infer a possible period from each outer edge. A solid edge alone gives no texture evidence.
    fn period<'a>(len: i32, limit: i32, pixel: impl Fn(i32) -> &'a [f32]) -> Option<i32> {
        (1..=limit).find(|&p| (p..len).all(|i| pixel(i) == pixel(i - p))).filter(|&p| p > 1)
    }

    let margin = i32::try_from(bounds.width().min(bounds.height()) / 2).ok()?;
    let area = bounds.inflate(margin);
    if area.width().max(area.height()) as usize > CompleteParams::default().refine_extent || !img.rect.contains_rect(&area) {
        return None;
    }
    let dx = period(area.width() as i32, margin, |i| img.px(area.x0 + i, area.y0))?;
    let dy = period(area.height() as i32, margin, |i| img.px(area.x0, area.y0 + i))?;
    let tile = |x, y| img.px(area.x0 + (x - area.x0) % dx, area.y0 + (y - area.y0) % dy);
    for y in area.y0..area.y1 {
        for x in area.x0..area.x1 {
            let px = img.px(x, y);
            if !px.iter().all(|v| v.is_finite()) || (fmt.alpha && px.last() != Some(&1.0)) || (!hole[img.index(x, y)] && px != tile(x, y)) {
                return None;
            }
        }
    }
    let mut filled = img.clone();
    for y in bounds.y0..bounds.y1 {
        for x in bounds.x0..bounds.x1 {
            if hole[img.index(x, y)] {
                filled.px_mut(x, y).copy_from_slice(tile(x, y));
            }
        }
    }
    Some(filled.data)
}

enum SpotMode {
    Blend(BlendMode),
    Replace,
}

struct SpotOptions {
    kind: SpotType,
    mode: SpotMode,
    sample_all: bool,
}

/// Fill the stroke area from its surroundings, then adapt the patch to the destination unless
/// using Replace. Sample All Layers heals what is visible, even on an empty layer above the image.
///
/// Photoshop 25.4 (measured): a dab changes exactly the brush's footprint, and Content-Aware takes
/// its texture from around it, as Edit › Fill does from its window
/// ([`crate::content_sampling::sampling_window`] of the stroke's bounds), which is what this samples.
fn spot_heal_surface(surf: &mut Surface, pre: &Document, stroke: &Stroke, options: SpotOptions, sel: Option<&Surface>, lock: bool) -> Result<Rect> {
    let (bounds, cov) = coverage("paint.spotHealing", stroke)?;
    let size = stroke.brush.size;
    let region_rect = crate::content_sampling::sampling_window(bounds, pre.bounds());
    if region_rect.is_empty() {
        return Ok(Rect::EMPTY);
    }
    // Proximity Match looks for its source anywhere in that window.
    let margin = (region_rect.width().max(region_rect.height()) / 2) as i32;
    let fmt = surf.format();
    let img = if options.sample_all { composite_region(pre, None, SampleLayers::All, region_rect, fmt) } else { Region::read(surf, region_rect) };
    let (w, h, ch) = (img.width(), img.height(), img.ch);
    let bw = bounds.width() as usize;
    let mut stroke_cov = vec![0.0f32; w * h];
    for (i, c) in cov.iter().enumerate() {
        let (x, y) = (bounds.x0 + (i % bw) as i32, bounds.y0 + (i / bw) as i32);
        if region_rect.contains(x, y) {
            stroke_cov[img.index(x, y)] = *c;
        }
    }
    let hole: Vec<bool> = stroke_cov.iter().map(|c| *c > 0.0).collect();
    if !hole.iter().any(|h| *h) {
        return Ok(Rect::EMPTY);
    }
    // Synthesise over a slightly larger domain than the Poisson region, so the solve's boundary pixels
    // carry synthesised values that differ from the untouched surroundings: that mismatch is what the
    // membrane corrects (otherwise the Dirichlet data would be all zero and the blend a no-op).
    let domain = dilate(w, h, &hole, 2);
    let content_aware =
        |img: &[f32]| inpaint::complete(w, h, ch, img, &domain, &CompleteParams::default()).unwrap_or_else(|| poisson::membrane_fill(w, h, ch, img, &domain));
    let mut reconstructed = false;
    let filled = match options.kind {
        SpotType::ContentAware => {
            if let Some(tile) = (stroke.points.len() == 1).then(|| repeating_patch(&img, &hole, bounds, &fmt)).flatten() {
                tile
            } else {
                // Only a small, fully supported flat boundary opts into geometric continuation.
                // Texture, ambiguous junctions and missing/transparent evidence use the old fill.
                let area = bounds.inflate(2).intersect(&region_rect);
                let local = Rect::new(
                    area.x0.saturating_sub(region_rect.x0),
                    area.y0.saturating_sub(region_rect.y0),
                    area.x1.saturating_sub(region_rect.x0),
                    area.y1.saturating_sub(region_rect.y0),
                );
                let input = inpaint::FlatEdgeInput {
                    width: w,
                    height: h,
                    channels: ch,
                    pixels: &img.data,
                    mask: &domain,
                    bounds: local,
                    alpha: photocraft_paint::retouch::alpha_index(&fmt),
                };
                match flat_spot_region(&input, &hole) {
                    Some(flat) => {
                        reconstructed = true;
                        flat
                    }
                    None => content_aware(&img.data),
                }
            }
        }
        SpotType::CreateTexture => inpaint::synthesize(w, h, ch, &img.data, &domain, (size / 4.0).clamp(6.0, 32.0) as usize, 0x5eed),
        SpotType::ProximityMatch => {
            let ring = (size / 8.0).clamp(3.0, 16.0) as usize;
            match inpaint::best_offset(w, h, ch, &img.data, &domain, ring, margin) {
                Some((dx, dy)) => proximity_source_patch(&img.data, w, h, ch, &domain, dx, dy).unwrap_or_else(|| content_aware(&img.data)),
                None => content_aware(&img.data),
            }
        }
    };
    let src = Region { rect: region_rect, ch, data: filled };
    // The supported flat model already reconstructs the native colours. A membrane that
    // matches the still-present blemish beyond an end cap would add that colour back inside.
    // Texture completion keeps its original gradient-domain blend; both paths still paint
    // only through the exact brush/selection coverage below.
    let (paint, blend) = match options.mode {
        SpotMode::Blend(blend) if reconstructed => (src, blend),
        SpotMode::Blend(blend) => {
            let solver = if options.kind == SpotType::ProximityMatch { poisson::seamless_clone_trimmed } else { poisson::seamless_clone };
            (heal_region_with(&fmt, &src, &img, &dilate(w, h, &hole, 1), solver), blend)
        }
        // As with the Healing Brush, Replace copies the source patch without the healing solve.
        SpotMode::Replace => (src, BlendMode::Normal),
    };
    let dmg = bounds.intersect(&region_rect);
    let dmg_cov: Vec<f32> = (dmg.y0..dmg.y1).flat_map(|y| (dmg.x0..dmg.x1).map(move |x| (x, y))).map(|(x, y)| stroke_cov[img.index(x, y)]).collect();
    Ok(apply_coverage(surf, dmg, &dmg_cov, stroke.brush.opacity, sel, lock, &paint, blend))
}

/// The original stroke must support the model: dilation must not turn separate dabs into
/// a connected occlusion. The halo remains the synthesis mask, and refusal keeps legacy healing.
fn flat_spot_region(input: &inpaint::FlatEdgeInput<'_>, hole: &[bool]) -> Option<Vec<f32>> {
    if !inpaint::flat_edge_mask_supported(input.width, input.height, hole, input.bounds) {
        return None;
    }
    inpaint::flat_edge_fill(input, &photocraft_raster::Interrupt::NONE).ok().flatten()
}

/// The reference's alert for the Spot Healing Brush in an Indexed Color document (#12582). Bitmap, Duotone and
/// Multichannel weren't measured and heal as before.
pub const SPOT_INDEXED_REFUSAL: &str =
    "Could not use the spot healing brush because it does not work with Indexed Color images (convert image to RGB Color mode to edit).";

fn spot_mode_named(name: &str) -> Option<SpotMode> {
    Some(match name {
        "normal" => SpotMode::Blend(BlendMode::Normal),
        "replace" => SpotMode::Replace,
        "multiply" => SpotMode::Blend(BlendMode::Multiply),
        "screen" => SpotMode::Blend(BlendMode::Screen),
        "darken" => SpotMode::Blend(BlendMode::Darken),
        "lighten" => SpotMode::Blend(BlendMode::Lighten),
        "color" => SpotMode::Blend(BlendMode::Color),
        "luminosity" => SpotMode::Blend(BlendMode::Luminosity),
        _ => return None,
    })
}

/// Whether this is a canonical Spot Healing mode (also used to restore the tool's saved choice).
pub fn spot_healing_mode_supported(name: &str) -> bool {
    spot_mode_named(name).is_some()
}

const SPOT_CMD: &str = "paint.spotHealing";

fn spot_healing_mode(s: &Session, p: &Value) -> Result<SpotMode> {
    if s.active().is_some_and(|st| st.doc.mode == photocraft_color::ColorMode::Indexed) {
        return Err(EngineError::Other(SPOT_INDEXED_REFUSAL.into()));
    }
    let name = match p.get("mode") {
        None => "normal",
        Some(value) => value.as_str().ok_or_else(|| bad(SPOT_CMD, "mode must be a string"))?,
    };
    spot_mode_named(name).ok_or_else(|| bad(SPOT_CMD, format!("unknown blend mode `{name}`")))
}

/// Refuse unsupported modes before dispatch commits a floating selection.
pub(crate) fn spot_healing_admit(s: &Session, p: &Value) -> Result<()> {
    spot_healing_mode(s, p).map(|_| ())
}

pub(super) fn spot_healing(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = SPOT_CMD;
    let mode = spot_healing_mode(s, p)?;
    let (stroke, id) = parse_brush(s, p, CMD)?;
    reject_huge_stroke(CMD, &stroke)?;
    let kind = match string(p, "type", "contentAware") {
        "contentAware" => SpotType::ContentAware,
        "createTexture" => SpotType::CreateTexture,
        "proximityMatch" => SpotType::ProximityMatch,
        o => return Err(bad(CMD, format!("unknown type `{o}` (contentAware|createTexture|proximityMatch)"))),
    };
    let options = SpotOptions { kind, mode, sample_all: sample_all_layers(p) };
    run_stroke_job(
        s,
        "Spot Healing Brush",
        id,
        p,
        move |pre, surf, sel, lock| spot_heal_surface(surf, pre, &stroke, options, sel, lock),
        |_, dmg| json!({ "damage": damage_json(dmg) }),
    )
}

#[cfg(test)]
#[path = "heal_indexed_tests.rs"]
mod heal_indexed_tests;

#[cfg(test)]
#[path = "heal_blend_mode_tests.rs"]
mod heal_blend_mode_tests;

#[cfg(test)]
#[path = "spot_healing_indexed_tests.rs"]
mod spot_healing_indexed_tests;

#[cfg(test)]
#[path = "spot_healing_texture_tests.rs"]
mod spot_healing_texture_tests;

#[cfg(test)]
#[path = "history_brush_dissolve_tests.rs"]
mod history_brush_dissolve_tests;

#[cfg(test)]
#[path = "history_brush_transparency_tests.rs"]
mod history_brush_transparency_tests;

#[cfg(test)]
#[path = "heal_pattern_tests.rs"]
mod heal_pattern_tests;

#[cfg(test)]
#[path = "heal_source_edge_tests.rs"]
mod heal_source_edge_tests;

#[cfg(test)]
#[path = "heal_replace_tests.rs"]
mod heal_replace_tests;

#[cfg(test)]
#[path = "heal_canvas_edge_tests.rs"]
mod heal_canvas_edge_tests;

#[cfg(test)]
#[path = "history_brush_single_layer_source_tests.rs"]
mod history_brush_single_layer_source_tests;

#[cfg(test)]
#[path = "history_brush_indexed_threshold_tests.rs"]
mod history_brush_indexed_threshold_tests;

#[cfg(test)]
#[path = "history_brush_indexed_indices_tests.rs"]
mod history_brush_indexed_indices_tests;

#[cfg(test)]
#[path = "history_brush_background_layer_tests.rs"]
mod history_brush_background_layer_tests;

#[cfg(test)]
#[path = "history_brush_mask_channel_refusal_tests.rs"]
mod history_brush_mask_channel_refusal_tests;

#[cfg(test)]
#[path = "history_brush_airbrush_hold_tests.rs"]
mod history_brush_airbrush_hold_tests;

#[cfg(test)]
#[path = "spot_healing_proximity_tests.rs"]
mod spot_healing_proximity_tests;

#[cfg(test)]
#[path = "history_brush_behind_tests.rs"]
mod history_brush_behind_tests;

#[cfg(test)]
#[path = "spot_healing_edge_tests.rs"]
mod spot_healing_edge_tests;
