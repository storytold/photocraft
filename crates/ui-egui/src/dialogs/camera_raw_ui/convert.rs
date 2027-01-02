use photocraft_engine::color_cmds::ColorExt;
#[cfg(not(target_arch = "wasm32"))]
use rayon::prelude::*;
use std::sync::Arc;

use craft::behavior::PixelSize;
use craft::imaging::ui::raw_develop::{RawDevelopOpen, RawDevelopSource, RawDevelopWorkspace, RawFilmItem, RawTarget};
use craft::ui::dialog::HostedWorkspace;

use super::open::{Coverage, RawOpen, Target};
use super::{CameraRaw, LayerId, PROXY_SIDE, PcRawSource, PhotocraftApp, RawSession, Rect, SourceInit, hosted_mut, to_framework};
use serde_json::json;

/// Camera Raw Defaults › Sharpen For: output sharpening, folded into the Camera Raw step `rest`
/// as the workflow's Sharpen For is. Returns what it applied.
pub(super) fn output_sharpening(d: &photocraft_engine::prefs::RawDefaults, rest: &mut CameraRaw) -> Vec<&'static str> {
    if d.apply_output_sharpening(rest) { vec!["sharpenFor"] } else { Vec::new() }
}

/// The Camera Raw Defaults [`apply_raw_conversions`] applies. Resolution is not among them: the
/// open itself sets it (`file_cmds::raw_defaults`), and a re-develop keeps it.
pub(super) fn raw_conversions(d: &photocraft_engine::prefs::RawDefaults) -> Vec<&'static str> {
    use photocraft_engine::prefs::{RawColorSpace, RawDepth};
    let mut out = Vec::new();
    // Raws develop into ProPhoto-compatible RGB (`photocraft_io::raw`); the other spaces are a
    // conversion.
    if d.color_space != RawColorSpace::ProPhoto {
        out.push("colorSpace");
    }
    if d.bit_depth == RawDepth::Eight {
        out.push("bitDepth");
    }
    if d.open_as_smart_object {
        out.push("openAsSmartObject");
    }
    out
}

/// Camera Raw Defaults (Preferences) after the Camera Raw step: the colour space and bit depth
/// the developed document opens in, and Open as Smart Object.
pub(super) fn apply_raw_conversions(app: &mut PhotocraftApp, index: usize, d: &photocraft_engine::prefs::RawDefaults) -> Result<(), String> {
    app.session.set_active(index);
    for step in raw_conversions(d) {
        if step == "colorSpace" {
            let notice = photocraft_engine::file_cmds::apply_raw_color_space(&mut app.session, d).map_err(|e| e.to_string())?;
            if notice.is_some() {
                crate::notices::post(
                    app,
                    tl!("RAW color profile unavailable"),
                    vec![tl!("The saved RAW color profile is unavailable. The image opened in Display P3.").into()],
                    crate::notices::Tone::Neutral,
                    None,
                );
            }
            continue;
        }
        if step == "openAsSmartObject" {
            open_as_smart_object(app)?;
            continue;
        }
        app.session.execute("image.mode.bits8", json!({})).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The active document's photo as a smart object named after the file, without its extension
/// (#28614), in one step. A layer that has a name already, as after File › Open as Smart Object,
/// passes it on.
fn open_as_smart_object(app: &mut PhotocraftApp) -> Result<(), String> {
    let unnamed = app.session.active().is_some_and(|st| st.active_layer.is_some_and(|id| st.doc.is_background(id)));
    let step = photocraft_engine::extra_cmds::step_key(&app.session, "rawSmartObject");
    app.session.execute("layer.smartObjects.convertToSmartObject", json!({"coalesce": step})).map_err(|e| e.to_string())?;
    let file = app.session.active().map(|st| st.doc.name.clone()).unwrap_or_default();
    let name = std::path::Path::new(&file).file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
    if unnamed && !name.trim().is_empty() {
        app.session.execute("layer.renameLayer", json!({"name": name, "coalesce": step})).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// `area` of `surf` averaged over `k`×`k` blocks, row-major (`ceil(w/k)` × `ceil(h/k)`). A block
/// past the last row repeats that row, as a clamped edge; each source row is still read once,
/// weighted by the block rows it stands for (a one-row domain read the same row `k` times, which
/// is quadratic in its width).
fn box_average(surf: &photocraft_raster::Surface, area: Rect, k: usize) -> Vec<[f32; 4]> {
    let (w, h) = (area.width() as usize, area.height() as usize);
    let (pw, ph) = (w.div_ceil(k), h.div_ceil(k));
    let mut proxy = vec![[0.0f32; 4]; pw * ph];
    let average = |row: &mut Vec<[f32; 4]>, (py, out): (usize, &mut [[f32; 4]])| {
        // f64: a weighted f32 sample near f32::MAX would overflow to infinity.
        let mut acc = vec![[0.0f64; 5]; pw];
        for sy in py * k..((py + 1) * k).min(h) {
            let weight = if sy == h - 1 { ((py + 1) * k - sy) as f64 } else { 1.0 };
            let y = area.y0 + sy as i32;
            surf.read_rgba_into(Rect::new(area.x0, y, area.x1, y + 1), row);
            for (a, block) in acc.iter_mut().zip(row.chunks(k)) {
                for q in block {
                    for c in 0..4 {
                        a[c] += f64::from(q[c]) * weight;
                    }
                    a[4] += weight;
                }
            }
        }
        for (o, a) in out.iter_mut().zip(&acc) {
            *o = [0, 1, 2, 3].map(|c| (a[c] / a[4]) as f32);
        }
    };
    #[cfg(not(target_arch = "wasm32"))]
    proxy.par_chunks_mut(pw.max(1)).enumerate().for_each_init(|| vec![[0.0f32; 4]; w], average);
    #[cfg(target_arch = "wasm32")]
    {
        let mut row = vec![[0.0f32; 4]; w];
        proxy.chunks_mut(pw.max(1)).enumerate().for_each(|item| average(&mut row, item));
    }
    proxy
}

/// Checks that `area` fits the preview size bounds and returns `(area, width, height)`.
fn bounded_area(area: Rect) -> Result<(Rect, usize, usize), String> {
    let width = area.x1.checked_sub(area.x0).filter(|n| (1..=1_048_576).contains(n));
    let height = area.y1.checked_sub(area.y0).filter(|n| (1..=1_048_576).contains(n));
    let (Some(w), Some(h)) = (width, height) else {
        return Err("RAW Develop preview bounds are too large".into());
    };
    let (w, h) = (w as usize, h as usize);
    if w.checked_mul(h).is_none_or(|pixels| pixels > 512_000_000) {
        return Err("RAW Develop preview bounds are too large".into());
    }
    Ok((area, w, h))
}

/// What the preview develops, and its size: the engine filter domain, including pixels outside the
/// canvas, since spatial Camera Raw stages (vignette, grain, local contrast) must agree with the
/// committed result.
pub(super) fn preview_area(canvas: Rect, surf: &photocraft_raster::Surface) -> Result<(Rect, usize, usize), String> {
    bounded_area(canvas.union(&surf.content_bounds()))
}

/// `area` of `surf` (`w`×`h`) box-averaged down to at most [`PROXY_SIDE`] pixels on its long side:
/// the proxy, its size, and the side of the blocks averaged.
pub(super) fn box_proxy(surf: &photocraft_raster::Surface, area: Rect, w: usize, h: usize) -> (Vec<[f32; 4]>, usize, usize, usize) {
    let k = w.max(h).div_ceil(PROXY_SIDE).max(1);
    let (pw, ph) = (w.div_ceil(k), h.div_ceil(k));
    let proxy = box_average(surf, area, k);
    (proxy, pw, ph, k)
}

/// [`box_average`] for the screen-sized develop, asking `stop` before each source row: `None` when it ended early.
pub(super) fn box_average_until(surf: &photocraft_raster::Surface, area: Rect, k: usize, stop: &dyn Fn() -> bool) -> Option<Vec<[f32; 4]>> {
    let (w, h) = (area.width() as usize, area.height() as usize);
    let (pw, ph) = (w.div_ceil(k), h.div_ceil(k));
    let mut proxy = vec![[0.0f32; 4]; pw * ph];
    let mut row = vec![[0.0f32; 4]; w];
    for py in 0..ph {
        // f64: a weighted f32 sample near f32::MAX would overflow to infinity.
        let mut acc = vec![[0.0f64; 5]; pw];
        for sy in py * k..((py + 1) * k).min(h) {
            if stop() {
                return None;
            }
            let weight = if sy == h - 1 { ((py + 1) * k - sy) as f64 } else { 1.0 };
            let y = area.y0 + sy as i32;
            surf.read_rgba_into(Rect::new(area.x0, y, area.x1, y + 1), &mut row);
            for (x, q) in row.iter().enumerate() {
                let a = &mut acc[x / k];
                for c in 0..4 {
                    a[c] += f64::from(q[c]) * weight;
                }
                a[4] += weight;
            }
        }
        for (x, a) in acc.iter().enumerate() {
            proxy[py * pw + x] = [0, 1, 2, 3].map(|c| (a[c] / a[4]) as f32);
        }
    }
    Some(proxy)
}

fn read_coverage_row(coverage: &crate::dialogs::camera_raw_detail_ui::Coverage, r: Rect, out: &mut Vec<f32>) {
    use crate::dialogs::camera_raw_detail_ui::Coverage as DetailCoverage;
    match coverage {
        DetailCoverage::Selection(mask) => {
            mask.read_region_into(r, out);
            let ch = mask.channels();
            if ch > 1 {
                let w = r.width() as usize;
                for i in 0..w {
                    out[i] = out[i * ch];
                }
                out.truncate(w);
            }
        }
        DetailCoverage::Mask(mask) => mask.values_into(r, out),
        DetailCoverage::None => {
            out.clear();
            out.resize(r.width() as usize, 1.0);
        }
    }
}

fn accumulate_coverage_row(
    coverage: &crate::dialogs::camera_raw_detail_ui::Coverage,
    row_rect: Rect,
    weight: f64,
    k: usize,
    row: &mut Vec<f32>,
    acc: &mut [[f64; 2]],
) {
    read_coverage_row(coverage, row_rect, row);
    for (a, block) in acc.iter_mut().zip(row.chunks(k)) {
        for &v in block {
            a[0] += f64::from(v.clamp(0.0, 1.0)) * weight;
            a[1] += weight;
        }
    }
}

/// `area` of `coverage` averaged over the same `k`×`k` block footprint and clamped bottom edge as
/// [`box_average`], row-major (`ceil(w/k)` × `ceil(h/k)`). Averaging preserves thin selected
/// regions regardless of `area`'s origin.
pub(super) fn box_coverage(coverage: &crate::dialogs::camera_raw_detail_ui::Coverage, area: Rect, k: usize) -> Vec<f32> {
    let (w, h) = (area.width() as usize, area.height() as usize);
    if w == 0 || h == 0 || k == 0 {
        return Vec::new();
    }
    let (pw, ph) = (w.div_ceil(k), h.div_ceil(k));
    let mut out = vec![0.0f32; pw * ph];
    let average = |row: &mut Vec<f32>, (py, dst): (usize, &mut [f32])| {
        let mut acc = vec![[0.0f64; 2]; pw];
        for sy in py * k..((py + 1) * k).min(h) {
            let weight = if sy == h - 1 { ((py + 1) * k - sy) as f64 } else { 1.0 };
            let y = area.y0 + sy as i32;
            accumulate_coverage_row(coverage, Rect::new(area.x0, y, area.x1, y + 1), weight, k, row, &mut acc);
        }
        for (o, a) in dst.iter_mut().zip(&acc) {
            *o = if a[1] > 0.0 { (a[0] / a[1]) as f32 } else { 0.0 };
        }
    };
    #[cfg(not(target_arch = "wasm32"))]
    out.par_chunks_mut(pw.max(1)).enumerate().for_each_init(|| Vec::with_capacity(w), average);
    #[cfg(target_arch = "wasm32")]
    {
        let mut row = Vec::with_capacity(w);
        out.chunks_mut(pw.max(1)).enumerate().for_each(|item| average(&mut row, item));
    }
    out
}

/// [`box_coverage`] for the screen-sized develop, asking `stop` before each source row: `None` when it ended early.
pub(super) fn box_coverage_until(coverage: &crate::dialogs::camera_raw_detail_ui::Coverage, area: Rect, k: usize, stop: &dyn Fn() -> bool) -> Option<Vec<f32>> {
    let (w, h) = (area.width() as usize, area.height() as usize);
    if w == 0 || h == 0 || k == 0 {
        return Some(Vec::new());
    }
    let (pw, ph) = (w.div_ceil(k), h.div_ceil(k));
    let mut out = vec![0.0f32; pw * ph];
    let mut row = Vec::with_capacity(w);
    for py in 0..ph {
        let mut acc = vec![[0.0f64; 2]; pw];
        for sy in py * k..((py + 1) * k).min(h) {
            if stop() {
                return None;
            }
            let weight = if sy == h - 1 { ((py + 1) * k - sy) as f64 } else { 1.0 };
            let y = area.y0 + sy as i32;
            accumulate_coverage_row(coverage, Rect::new(area.x0, y, area.x1, y + 1), weight, k, &mut row, &mut acc);
        }
        for (x, a) in acc.iter().enumerate() {
            out[py * pw + x] = if a[1] > 0.0 { (a[0] / a[1]) as f32 } else { 0.0 };
        }
    }
    Some(out)
}

/// A raw being opened: what the open-time dialog starts from.
pub(super) struct RawStart {
    pub(super) raw: RawOpen,
    /// The settings Reset restores when they differ from the ones shown (a filmstrip raw shown again).
    pub(super) original: Option<CameraRaw>,
    /// Camera Raw Defaults › Apply auto tone: the shown settings start from Auto.
    pub(super) auto_tone: bool,
}

/// The filmstrip tiles of the open-time dialog (one per queued raw, with its rating, label and sort
/// data; with `settings`, each with the settings it opens with) and the one shown.
fn film_items(app: &PhotocraftApp, raw: &RawOpen, settings: bool) -> (Vec<RawFilmItem>, usize) {
    let tile = |h: &super::filmstrip::HeldRaw| {
        let item = super::filmstrip::film_item(app, &h.raw);
        if settings { super::filmstrip::with_settings(app, h, item) } else { item }
    };
    let mut items: Vec<RawFilmItem> = app.raw_shelf.iter().map(tile).collect();
    let current = match app.raw_shelf.iter().position(|h| h.raw.document == raw.document) {
        Some(i) => i,
        None => {
            items.push(super::filmstrip::film_item(app, raw));
            items.len() - 1
        }
    };
    (items, current)
}

/// Opens RAW Develop as a filter (`target` is [`Target::NewFilter`] or [`Target::SmartFilter`]) on `surf`.
pub(super) fn open_pixels(
    app: &mut PhotocraftApp,
    ctx: &egui::Context,
    layer: LayerId,
    surf: photocraft_raster::Surface,
    params: CameraRaw,
    coverage: Coverage,
    target: Target,
) -> Result<(), String> {
    open_session(app, ctx, layer, surf, params, coverage, target, None)
}

/// Opens, or on a filmstrip pick shows in the open workspace, the open-time dialog of `start.raw` on `surf`.
pub(super) fn open_raw_pixels(
    app: &mut PhotocraftApp,
    ctx: &egui::Context,
    layer: LayerId,
    surf: photocraft_raster::Surface,
    params: CameraRaw,
    start: RawStart,
) -> Result<(), String> {
    open_session(app, ctx, layer, surf, params, Coverage::None, Target::OpenRaw, Some(start))
}

#[allow(clippy::too_many_arguments)]
fn open_session(
    app: &mut PhotocraftApp,
    ctx: &egui::Context,
    layer: LayerId,
    surf: photocraft_raster::Surface,
    params: CameraRaw,
    coverage: Coverage,
    target: Target,
    raw: Option<RawStart>,
) -> Result<(), String> {
    // One RAW Develop at a time; the open-time dialog shows another of its raws in place.
    let showing_another = raw.is_some() && app.raw.as_ref().is_some_and(|s| s.target == Target::OpenRaw) && hosted_mut(app).is_some();
    if hosted_mut(app).is_some() && !showing_another {
        return Err(tl!("RAW Develop is already open").to_string());
    }
    // A raw being opened is not the active document: the dialog holds it.
    let doc: &photocraft_doc::Document = match &raw {
        Some(start) => super::open::raw_document(app, &start.raw).ok_or("the raw document was closed")?,
        None => &app.session.active().ok_or("no document")?.doc,
    };
    let document = doc.id;
    let canvas = doc.bounds();
    let name = doc.layer(layer).map(|l| l.name.clone()).unwrap_or_default();
    // The engine derives the same value for the command (`lens_cmds::camera_raw_cmd`).
    let encoding_gamma = photocraft_engine::lens_cmds::encoding_gamma(doc);
    // Use the engine's filter area so spatial stages (vignette, grain, local contrast, and future
    // masks/spots/geometry) match what OK commits (#28758).
    let area = match (&coverage, &target) {
        (Coverage::Selection, Target::NewFilter(destination)) => photocraft_engine::lens_cmds::camera_raw_filter_area(doc, layer, &surf, destination),
        _ => canvas.union(&surf.content_bounds()),
    };
    let (area, w, h) = bounded_area(area)?;
    let (proxy, pw, ph, k) = box_proxy(&surf, area, w, h);
    let detail_coverage = match coverage {
        Coverage::Selection => {
            doc.selection.clone().map(crate::dialogs::camera_raw_detail_ui::Coverage::Selection).unwrap_or(crate::dialogs::camera_raw_detail_ui::Coverage::None)
        }
        Coverage::Mask(mask) => crate::dialogs::camera_raw_detail_ui::Coverage::Mask(mask),
        Coverage::None => crate::dialogs::camera_raw_detail_ui::Coverage::None,
    };
    let selection = match &detail_coverage {
        crate::dialogs::camera_raw_detail_ui::Coverage::None => None,
        cov => Some(box_coverage(cov, area, k)),
    };
    let source = photocraft_engine::color_cmds::composite_profile(doc);
    let display = app.session.color().canvas_display(doc).map_err(|e| e.to_string())?;
    let lab_transform = craft::cms::cached(&source, craft::cms::Builtin::LabD50.profile(), Default::default()).map_err(|e| e.to_string())?;
    let scope_transform = craft::cms::cached(&source, craft::cms::Builtin::Srgb.profile(), Default::default()).map_err(|e| e.to_string())?;
    let float = surf.format().sample == photocraft_color::SampleType::F32;
    // Masks, channels and the layers of a Grayscale document.
    let gray = surf.format().mode == photocraft_color::ColorMode::Grayscale;
    // Builds the GPU pass the first time any Camera Raw dialog opens.
    let gpu = crate::camera_raw_gpu::for_app(app);
    let detail = crate::dialogs::camera_raw_detail_ui::DetailPreview::new(surf, area, detail_coverage);
    let navigation = crate::canvas::document_display::navigation(app);
    let checkerboard = crate::canvas::document_display::checkerboard(app);
    let source = Arc::new(PcRawSource::new(SourceInit {
        proxy,
        selection,
        gray,
        proxy_size: (pw, ph),
        full_size: (w, h),
        block: k,
        float,
        display,
        gpu: gpu.clone(),
        encoding_gamma,
        lab_transform,
        scope_transform,
        detail,
        ctx: ctx.clone(),
    }));
    let original = raw.as_ref().and_then(|r| r.original.clone()).unwrap_or_else(|| params.clone());
    let mut settings = params;
    let mut raw_open = None;
    let mut subject = name.clone();
    let mut demosaic = None;
    let mut film = None;
    let mut save = None;
    if let Some(mut start) = raw {
        if start.auto_tone {
            photocraft_algo::camera_raw::auto_tone(&source.proxy, &mut settings);
            start.raw.initial_auto = Some(Arc::new(settings.clone()));
        }
        // The curve it was developed with: Shadows / Highlights act on the raw data in linear light before it, and the
        // full-size preview retones the whole frame with it, as Open will.
        source.set_raw_curve(start.raw.curve.clone());
        subject = start.raw.name.clone();
        demosaic = Some(to_framework(start.raw.demosaic));
        // A raw shown in place of another needs only its place: the workspace keeps the tiles.
        let mut items = film_items(app, &start.raw, !showing_another);
        // The shown raw's tile holds what it opens with now, which Reset to Open gives back, and its defaults.
        if !showing_another && let Some(tile) = items.0.get_mut(items.1) {
            tile.settings = Some(settings.clone());
            if tile.defaults.is_none() {
                tile.defaults = Some(super::filmstrip::default_settings(app, &start.raw));
            }
        }
        film = Some(items);
        save = Some((super::save_images::formats(), super::save_images::name_inputs(app, &start.raw)));
        raw_open = Some(start.raw);
    }
    let raw_target = match target {
        Target::NewFilter(_) => RawTarget::Filter,
        Target::SmartFilter(_) => RawTarget::SmartFilter,
        Target::OpenRaw => RawTarget::OpenRaw,
    };
    let dyn_source: Arc<dyn RawDevelopSource> = source.clone();
    // A raw shown in place of another keeps the tiles the dialog opened with.
    let tiles = match &app.raw {
        Some(open) if showing_another => open.tiles,
        _ => app.raw_shelf.len(),
    };
    if showing_another {
        let (_, current) = film.unwrap_or_default();
        if let Some(hosted) = hosted_mut(app) {
            hosted.set_source(dyn_source);
            hosted.workspace_mut().show_item(current, settings, original.clone(), demosaic);
        }
    } else {
        let mut open = RawDevelopOpen::new(subject, PixelSize::new(w as u32, h as u32), raw_target, settings).original(original.clone()).navigation(navigation);
        if let Some(checker) = checkerboard {
            open = open.checkerboard(checker);
        }
        if let Some(demosaic) = demosaic {
            open = open.demosaic(demosaic);
        }
        if let Some((items, current)) = film {
            open = open.filmstrip(items, current);
        }
        if let Some((formats, inputs)) = save {
            open = open.save_images(formats, inputs);
        }
        // OK is held: a failed filter command keeps the workspace open with its settings.
        app.framework.dialogs.open(HostedWorkspace::new(RawDevelopWorkspace::new(open), dyn_source).held_ok());
    }
    app.raw = Some(RawSession {
        document,
        layer,
        target,
        raw_open,
        tiles,
        original,
        source,
        #[cfg(test)]
        gpu,
    });
    if raw_target == RawTarget::OpenRaw {
        super::filmstrip::sync_pictures(app, ctx);
    }
    Ok(())
}

#[cfg(test)]
#[path = "smart_object_name_tests.rs"]
mod smart_object_name_tests;

#[cfg(test)]
mod box_average_tests {
    use super::{Rect, box_average};
    use photocraft_color::PixelFormat;
    use photocraft_raster::Surface;

    /// The clamped reference: every block row read, past the last row the last row again.
    fn reference(surf: &Surface, area: Rect, k: usize) -> Vec<[f32; 4]> {
        let (w, h) = (area.width() as usize, area.height() as usize);
        let (pw, ph) = (w.div_ceil(k), h.div_ceil(k));
        let mut out = Vec::new();
        let mut row = vec![[0.0f32; 4]; w];
        for py in 0..ph {
            let mut acc = vec![[0.0f32; 5]; pw];
            for dy in 0..k {
                let y = area.y0 + (py * k + dy).min(h - 1) as i32;
                surf.read_rgba_into(Rect::new(area.x0, y, area.x1, y + 1), &mut row);
                for (x, q) in row.iter().enumerate() {
                    for c in 0..4 {
                        acc[x / k][c] += q[c];
                    }
                    acc[x / k][4] += 1.0;
                }
            }
            out.extend(acc.iter().map(|a| [a[0] / a[4], a[1] / a[4], a[2] / a[4], a[3] / a[4]]));
        }
        out
    }

    #[test]
    fn blocks_past_the_last_row_match_the_clamped_average() {
        let mut surf = Surface::new(PixelFormat::RGBA32F);
        for x in 0..37 {
            for y in 0..5 {
                surf.fill_rect(Rect::new(x, y, x + 1, y + 1), &[x as f32 / 37.0, y as f32 / 5.0, 0.5, 1.0]);
            }
        }
        for (area, k) in [(Rect::new(0, 0, 37, 5), 2), (Rect::new(0, 0, 37, 5), 4), (Rect::new(0, 2, 37, 3), 16), (Rect::new(3, 0, 37, 5), 7)] {
            let (got, want) = (box_average(&surf, area, k), reference(&surf, area, k));
            assert_eq!(got.len(), want.len());
            for (g, w) in got.iter().zip(&want) {
                assert!(g.iter().zip(w).all(|(a, b)| (a - b).abs() < 1e-5), "{area:?} k={k}: {g:?} vs {w:?}");
            }
        }
    }

    /// Samples near f32::MAX stay finite: the weighted sums are held in f64.
    #[test]
    fn huge_samples_do_not_overflow() {
        let mut surf = Surface::new(PixelFormat::RGBA32F);
        let big = f32::MAX / 2.0;
        surf.fill_rect(Rect::new(0, 0, 2, 1), &[big, -big, big, 1.0]);
        let got = box_average(&surf, Rect::new(0, 0, 2, 1), 4);
        assert!(got.iter().flatten().all(|v| v.is_finite()), "{got:?}");
    }

    #[test]
    fn box_coverage_matches_box_average_footprint_across_partial_edges_and_nonzero_origins() {
        use super::{box_coverage, box_coverage_until};
        use crate::dialogs::camera_raw_detail_ui::Coverage as DetailCoverage;

        let mut sel = Surface::new(PixelFormat::GRAY8);
        // 1-px thin lines starting at odd origin (101, 101) plus a 1-px pixel on the partial far edge.
        for x in 101..138 {
            sel.write_pixel(x, 101, &[1.0]);
        }
        for y in 101..106 {
            sel.write_pixel(101, y, &[1.0]);
        }
        sel.write_pixel(137, 105, &[1.0]);

        let mut rgba = Surface::new(PixelFormat::RGBA32F);
        for y in 101..106 {
            for x in 101..138 {
                let v = sel.sample_channel(x, y, 0);
                rgba.write_pixel(x, y, &[v, v, v, 1.0]);
            }
        }
        let cov = DetailCoverage::Selection(sel);
        for (area, k) in [(Rect::new(101, 101, 138, 106), 2), (Rect::new(101, 101, 138, 106), 4), (Rect::new(101, 101, 138, 106), 7)] {
            let expected: Vec<f32> = reference(&rgba, area, k).into_iter().map(|p| p[0]).collect();
            let got = box_coverage(&cov, area, k);
            let got_until = box_coverage_until(&cov, area, k, &|| false).expect("not stopped");
            assert_eq!(got.len(), expected.len());
            assert_eq!(got_until.len(), expected.len());
            for (i, ((a, b), w)) in got.iter().zip(&got_until).zip(&expected).enumerate() {
                assert!((a - w).abs() < 1e-5, "{area:?} k={k} idx={i}: box_coverage {a} vs {w}");
                assert!((b - w).abs() < 1e-5, "{area:?} k={k} idx={i}: box_coverage_until {b} vs {w}");
            }
            // Corner block (0, 0) and far partial edge block both retain non-zero coverage.
            assert!(got[0] > 0.0, "{area:?} k={k}: origin corner must keep thin selection");
            assert!(*got.last().unwrap() > 0.0, "{area:?} k={k}: partial far edge must keep thin selection");
        }
        assert!(box_coverage_until(&cov, Rect::new(101, 101, 138, 106), 2, &|| true).is_none());
    }
}
