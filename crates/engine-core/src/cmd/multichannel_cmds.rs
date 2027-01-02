//! Image › Mode › Multichannel, and conversions out of it.
//!
//! A Multichannel document's image is a set of ink channels, kept as spot channels in
//! [`Document::channels`] (value = ink density, 1 = solid; the compositor prints them over white,
//! see `photocraft_compose::multichannel`). The conversion retains a locked Background row with
//! no pixels of its own, so it does not cover those inks. Like Photoshop the conversion flattens
//! and turns each colour channel into an ink:
//!
//! * RGB → Cyan, Magenta, Yellow (the red, green and blue data read as ink: density = 1 − value);
//! * CMYK → Cyan, Magenta, Yellow, Black (the plates as they are);
//! * Lab → Alpha 1, Alpha 2, Alpha 3 (lightness, a, b data, printed in black);
//! * Grayscale → Black; Duotone → one channel per ink (its curve applied).
//!
//! Existing alpha channels stay alpha channels. Converting back reinterprets the channel data when
//! the count matches the target (3 → RGB / Lab, 4 → CMYK, 1 → Grayscale), the inverse of the
//! above. For a Cyan, Magenta, Yellow triplet with no layer content converted to Grayscale (see
//! `convert_from`), Cyan becomes the picture and the two other inks remain channels. Otherwise the
//! printed look is converted.

use photocraft_color::{Color, ColorMode, PixelFormat};
use photocraft_doc::{AlphaChannel, Document, Layer, LayerContent};
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::channel_cmds::{ChannelTarget, ChannelView};
use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

/// Display colours of the process inks (sRGB).
const CYAN: Color = Color::rgb(0.0, 0.682, 0.937);
const MAGENTA: Color = Color::rgb(0.925, 0.0, 0.549);
const YELLOW: Color = Color::rgb(1.0, 0.949, 0.0);
const BLACK: Color = Color::rgb(0.137, 0.122, 0.125);

/// Modes Photoshop converts to Multichannel.
const SOURCES: [ColorMode; 5] = [ColorMode::Rgb, ColorMode::Cmyk, ColorMode::Lab, ColorMode::Grayscale, ColorMode::Duotone];

fn enabled(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    if SOURCES.contains(&d.doc.mode) {
        Ok(())
    } else {
        Err(format!("Multichannel needs an RGB, CMYK, Lab, Grayscale or Duotone image (the document is {:?})", d.doc.mode))
    }
}

/// Native colour planes of the flattened image (opaque over white): one `Vec` per colour
/// channel of the document's pixel format. A lone plain layer is read exactly; anything else
/// goes through the compositor.
fn flattened_planes(doc: &Document) -> Vec<Vec<f32>> {
    let fmt = doc.pixel_format();
    let cc = fmt.mode.color_channels();
    let canvas = doc.bounds();
    let n = canvas.width() as usize * canvas.height() as usize;
    let white = photocraft_raster::from_rgba(&fmt, [1.0, 1.0, 1.0, 1.0]);
    let mut planes = vec![Vec::with_capacity(n); cc];
    let plain = match doc.layers.as_slice() {
        [l] if l.visible
            && l.opacity >= 1.0
            && l.fill_opacity >= 1.0
            && l.mask.is_none()
            && l.vector_mask.is_none()
            && !photocraft_compose::effects::has_effects(l) =>
        {
            match &l.content {
                LayerContent::Raster(s) if s.format().mode == fmt.mode => Some(s),
                _ => None,
            }
        }
        _ => None,
    };
    if let Some(s) = plain {
        let ch = s.channels();
        let alpha = s.format().alpha;
        for px in s.read_region(canvas).chunks_exact(ch) {
            let a = if alpha { px[ch - 1] } else { 1.0 };
            for (c, plane) in planes.iter_mut().enumerate() {
                plane.push(px[c] * a + white[c] * (1.0 - a));
            }
        }
    } else {
        let buf = photocraft_compose::flatten(doc).over_background([1.0, 1.0, 1.0]);
        for p in &buf.px {
            let v = photocraft_raster::from_rgba(&fmt, *p);
            for (c, plane) in planes.iter_mut().enumerate() {
                plane.push(v[c]);
            }
        }
    }
    planes
}

fn channel_surface(doc: &Document, vals: &[f32]) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, doc.depth, false));
    let clamped: Vec<f32> = vals.iter().map(|v| v.clamp(0.0, 1.0)).collect();
    s.write_region(doc.bounds(), &clamped);
    s.prune();
    s
}

/// The ink channels (name, display colour, densities) of the flattened document.
fn inks_of(doc: &Document) -> Vec<(String, Color, Vec<f32>)> {
    let planes = flattened_planes(doc);
    let inv = |p: &Vec<f32>| p.iter().map(|v| 1.0 - v).collect::<Vec<f32>>();
    match doc.mode {
        ColorMode::Rgb => {
            [("Cyan", CYAN), ("Magenta", MAGENTA), ("Yellow", YELLOW)].into_iter().zip(&planes).map(|((n, c), p)| (n.to_string(), c, inv(p))).collect()
        }
        ColorMode::Cmyk => [("Cyan", CYAN), ("Magenta", MAGENTA), ("Yellow", YELLOW), ("Black", BLACK)]
            .into_iter()
            .zip(planes)
            .map(|((n, c), p)| (n.to_string(), c, p))
            .collect(),
        ColorMode::Lab => planes.iter().enumerate().map(|(k, p)| (format!("Alpha {}", k + 1), Color::BLACK, inv(p))).collect(),
        ColorMode::Duotone if doc.duotone.as_ref().is_some_and(|d| !d.inks.is_empty()) => doc
            .duotone
            .iter()
            .flat_map(|d| d.inks.iter())
            .map(|ink| (ink.name.clone(), Color::rgb(ink.color[0], ink.color[1], ink.color[2]), planes[0].iter().map(|g| ink.density(1.0 - g)).collect()))
            .collect(),
        _ => vec![("Black".to_string(), Color::BLACK, inv(&planes[0]))],
    }
}

fn to_multichannel(s: &mut Session, _p: &Value) -> Result<Value> {
    // The conversion changes the Channels view (every ink's eye comes on, every ink is targeted); undo brings back the view it started from.
    let view_before = crate::channel_cmds::view_before_step(s);
    let Some((old, view)) = s.active().map(|st| (st.doc.channels.len(), st.channel_view.clone())) else {
        return Err(EngineError::NoDocument);
    };
    let target_before = view.target;
    let names = s.edit("Multichannel", |doc, active| {
        // Every ink is built as dense planes over the whole canvas (the flattened image, its
        // colour planes, the inverted densities and each clamped channel), however few tiles
        // the document stores: refuse a canvas past the working budget before allocating.
        // Per pixel: the flattened image (16 B), its colour planes (4 B each), and per ink an f32
        // density and the stored plane (up to 4 B at F32).
        let cc = doc.pixel_format().mode.color_channels() as u64;
        let inks = crate::channel_cmds::ink_count(doc) as u64;
        crate::channel_cmds::admit_mode(doc, ColorMode::Multichannel)?;
        let per_px = cc.saturating_mul(4).saturating_add(inks.saturating_mul(8)).saturating_add(16);
        crate::allocation::check_dense(doc.bounds(), per_px, "converting to Multichannel")?;
        let inks = inks_of(doc);
        let mut channels: Vec<AlphaChannel> = inks
            .iter()
            .map(|(name, ink, vals)| AlphaChannel { spot: Some((*ink, 0.0)), ..AlphaChannel::new(name.clone(), channel_surface(doc, vals)) })
            .collect();
        // Existing alpha / spot channels follow the inks, converted to the document depth.
        let fmt = PixelFormat::new(ColorMode::Grayscale, doc.depth, false);
        for mut ch in std::mem::take(&mut doc.channels) {
            if ch.surface.format() != fmt {
                ch.surface = ch.surface.convert(fmt);
            }
            channels.push(ch);
        }
        doc.channels = channels;
        doc.mode = ColorMode::Multichannel;
        // The image stays in its channels. An opaque layer would cover the compositor's ink
        // backdrop, so the Background row uses a sparse, transparent surface at this depth.
        let mut background = Layer::raster("Background", doc.pixel_format());
        background.locks.transparency = true;
        background.locks.position = true;
        *active = Some(background.id);
        doc.layers = vec![background].into();
        doc.quick_mask = None;
        doc.color_table = None;
        doc.duotone = None;
        doc.icc_profile = None;
        Ok(inks.into_iter().map(|(n, _, _)| n).collect::<Vec<_>>())
    })?;
    // The alpha channels moved behind the inks.
    let map: Vec<Option<usize>> = (0..old).map(|i| Some(i + names.len())).collect();
    remap_view(s, &view, &map);
    // The inks are the image now: as the reference leaves it after Image › Mode › Multichannel,
    // every ink has its eye on (#19850). A targeted alpha channel stays targeted (#7002); when the
    // composite was the target, which has no row there, every ink is the target instead.
    // The alpha channels behind the inks keep the eyes `remap_view` gave them.
    if let Some(st) = s.active_mut() {
        for i in 0..names.len() {
            st.channel_view.set_alpha_visible(i, true);
        }
        // The composite was the target: every ink is, as every colour channel is in RGB.
        // `remap_view` already folded a colour-channel target into the composite, so this reads
        // the target from before the conversion: a colour channel stays one ink, the one at its
        // index, and only the composite fans out to every ink.
        match (target_before, st.channel_view.target) {
            (ChannelTarget::Color(k), ChannelTarget::Composite) if k < names.len() => st.channel_view.target = ChannelTarget::Alpha(k),
            (_, ChannelTarget::Composite) => {
                st.channel_view.target = ChannelTarget::Alpha(0);
                st.channel_view.all_inks = true;
            }
            _ => {}
        }
        crate::channel_cmds::fix_view(st);
    }
    // The swatches follow the target the conversion made (every ink together has a pair of its own): `Session::execute`
    // syncs them after a command, `Session::start` and a nested step of an action do not (#32178).
    s.sync_tools_mask_target();
    s.sync_tools_quick_mask();
    // The eyes, target and `all_inks` above are set after the edit, so redo needs them kept too.
    let after = s.active().map(|st| Box::new(st.channel_view.clone()));
    if let Some(after) = after {
        crate::channel_cmds::keep_view_for_undo_and_redo(s, view_before, crate::channel_cmds::RedoView::Whole(after));
    }
    Ok(json!({ "mode": "multichannel", "channels": names }))
}

/// Keep the Channels target and eyes on the same channels after a conversion moved them:
/// `before` is the view before the conversion, `map[i]` the new index of old channel `i`, `None`
/// when it left (a targeted ink becomes the composite).
fn remap_view(s: &mut Session, before: &ChannelView, map: &[Option<usize>]) {
    let Some(st) = s.active_mut() else { return };
    let n = st.doc.channels.len();
    let moved = |eyes: &[bool]| {
        let mut to_eyes = vec![false; n];
        for (&on, to) in eyes.iter().zip(map) {
            if let (true, Some(slot)) = (on, to.and_then(|j| to_eyes.get_mut(j))) {
                *slot = true;
            }
        }
        to_eyes
    };
    let v = &mut st.channel_view;
    v.alpha_visible = moved(&before.alpha_visible);
    v.alpha_eye_set = moved(&before.alpha_eye_set);
    v.alpha_hidden_by_user = moved(&before.alpha_hidden_by_user);
    if let ChannelTarget::Alpha(t) = before.target {
        v.target = map.get(t).copied().flatten().map_or(ChannelTarget::Composite, ChannelTarget::Alpha);
    }
    crate::channel_cmds::fix_view(st);
}

/// Image › Mode › RGB / CMYK / Lab / Grayscale from a Multichannel document (called by
/// `color_cmds::convert_mode`). Profiles are not involved: Multichannel has none. `flatten` is the
/// command that was asked to flatten first: the new Background then holds the rendered look of
/// the layers over the inks, even where the inks alone would be reused as the new channels (not for
/// the first plate as Gray below: that document has no layer content, so `flatten` changes nothing).
///
/// Grayscale takes the first plate as the picture and keeps the other two as channels when the
/// document is 8-bit without a Quick Mask, has no layer besides the empty Background, its only
/// channels are the inks Cyan, Magenta and Yellow, and the target is every ink or the composite.
/// A document with other layers prints them over the inks. The document records no earlier mode, so
/// the ink names and count stand for the RGB triplet: a CMYK-derived triplet with Black deleted
/// also takes this conversion.
pub(crate) fn convert_from(s: &mut Session, mode: ColorMode, flatten: Option<&str>) -> Result<Value> {
    if !matches!(mode, ColorMode::Rgb | ColorMode::Cmyk | ColorMode::Lab | ColorMode::Grayscale) {
        return Err(EngineError::Other(format!("a Multichannel document can't be converted to {mode:?}")));
    }
    // The inks leave; the other channels close up.
    let Some((spots, mut view)) = s.active().map(|st| (st.doc.channels.iter().map(|c| c.spot.is_some()).collect::<Vec<_>>(), st.channel_view.clone())) else {
        return Err(EngineError::NoDocument);
    };
    let first_as_gray = mode == ColorMode::Grayscale
        && s.active().is_some_and(|st| {
            st.doc.depth == photocraft_color::SampleType::U8
                && st.doc.quick_mask.is_none()
                && st.doc.is_multichannel_inks_only()
                && st.doc.channels.len() == 3
                && ink_names(&st.doc) == ["Cyan", "Magenta", "Yellow"]
                && (view.all_inks || view.target == ChannelTarget::Composite)
        });
    let map: Vec<Option<usize>> = if first_as_gray {
        vec![None, Some(0), Some(1)]
    } else {
        spots.iter().enumerate().map(|(i, &spot)| (!spot).then(|| spots.iter().take(i).filter(|&&sp| !sp).count())).collect()
    };
    let view_before = crate::channel_cmds::view_before_step(s);
    if first_as_gray {
        view.target_picture_plate();
    }
    let how = s.edit(crate::color_cmds::mode_step_label(mode), |doc, active| {
        crate::channel_cmds::admit_mode(doc, mode)?;
        if let Some(command) = flatten {
            crate::file_cmds::check_flattenable(doc, command)?;
            // As before any flatten: a placed layer with no stored pixels is rendered, not left out.
            crate::color_cmds::prepare_profile_smart_layers(doc, false)?;
        }
        let (mut inks, mut others): (Vec<AlphaChannel>, Vec<AlphaChannel>) = std::mem::take(&mut doc.channels).into_iter().partition(|c| c.spot.is_some());
        if first_as_gray {
            others = inks.split_off(1);
        }
        let canvas = doc.bounds();
        // The interleaved output, the rendered look (straight RGBA f32) and one ink plane at a
        // time, all over the canvas: refuse a canvas past the working budget before allocating.
        // The appearance branch also holds the stored surface (up to 4 B per sample) while `shown`
        // and the interleaved output are alive; the reinterpret branch drops each plane first.
        let out_cc = mode.color_channels() as u64;
        // The first plate as Gray has no layer content to add, so `flatten` does not change the branch.
        let reinterpret = (flatten.is_none() || first_as_gray)
            && matches!((mode, inks.len()), (ColorMode::Rgb | ColorMode::Lab, 3) | (ColorMode::Cmyk, 4) | (ColorMode::Grayscale, 1));
        let samples = out_cc.saturating_add(1).saturating_mul(4);
        let stored = if reinterpret { 0 } else { samples };
        crate::allocation::check_dense(canvas, samples.saturating_add(20).saturating_add(stored), "converting from Multichannel")?;
        let n = canvas.width() as usize * canvas.height() as usize;
        // The printed look, rendered before the inks leave the document.
        let shown = (!reinterpret).then(|| {
            let mut d = doc.clone();
            d.channels = inks.clone();
            photocraft_compose::flatten(&d)
        });
        doc.mode = mode;
        // The n-colour profile the inks were converted to (#27660) does not describe the new pixels: the
        // document leaves untagged instead of carrying it into its files. Any other tag stays as it was.
        if doc.icc_profile.as_ref().and_then(|b| crate::color_cmds::profile_from_bytes(b).ok()).is_some_and(|p| crate::color_cmds::n_colour_count(&p).is_some())
        {
            doc.icc_profile = None;
        }
        let fmt = doc.pixel_format();
        let cc = fmt.mode.color_channels();
        let mut data = vec![0.0f32; n * (cc + 1)];
        if let Some(buf) = &shown {
            for (px, p) in data.chunks_exact_mut(cc + 1).zip(&buf.px) {
                px.copy_from_slice(&photocraft_raster::from_rgba(&fmt, [p[0], p[1], p[2], 1.0])[..cc + 1]);
            }
        } else {
            for (k, ch) in inks.iter().enumerate() {
                let vals = ch.surface.read_region(canvas);
                let step = ch.surface.channels();
                for (i, v) in vals.chunks_exact(step).enumerate() {
                    // CMYK plates are ink amounts already; other modes store light.
                    data[i * (cc + 1) + k] = if mode == ColorMode::Cmyk { v[0] } else { 1.0 - v[0] };
                }
            }
            for i in 0..n {
                data[i * (cc + 1) + cc] = 1.0;
            }
        }
        let mut surf = Surface::new(fmt);
        surf.write_region(canvas, &data);
        surf.prune();
        let mut bg = Layer::new("Background", LayerContent::Raster(surf));
        bg.locks.transparency = true;
        bg.locks.position = true;
        *active = Some(bg.id);
        doc.layers = vec![bg].into();
        doc.channels = others;
        Ok(if reinterpret { "channels" } else { "appearance" })
    })?;
    remap_view(s, &view, &map);
    if let Some(st) = s.active() {
        let redo = if first_as_gray {
            // Replay the removal on the current view so an eye set after undo stays on a surviving plate.
            crate::channel_cmds::RedoView::FirstPlateToGray
        } else {
            // Restore the remapped target and eyes after the inks leave their old indices.
            crate::channel_cmds::RedoView::Whole(Box::new(st.channel_view.clone()))
        };
        crate::channel_cmds::keep_view_for_undo_and_redo(s, view_before, redo);
    }
    // The inks are gone: so is the pair of every ink together, and the target may have left them.
    s.sync_tools_mask_target();
    s.sync_tools_quick_mask();
    Ok(json!({ "mode": format!("{mode:?}").to_lowercase(), "from": "multichannel", "converted": how }))
}

/// Names of the ink (spot) channels that make up a Multichannel image.
pub fn ink_names(doc: &Document) -> Vec<String> {
    doc.channels.iter().filter(|c| c.spot.is_some()).map(|c| c.name.clone()).collect()
}

/// The ink (spot) channels of a Multichannel image, in order, to write into.
pub fn inks_mut(doc: &mut Document) -> impl Iterator<Item = &mut Surface> {
    doc.channels.iter_mut().filter(|c| c.spot.is_some()).map(|c| &mut c.surface)
}

/// The ink channels (indices into [`Document::channels`]) that a Type commit fills in a
/// Multichannel document (#17919), or `None` when the commit keeps today's behaviour: the document
/// must be an 8-bit Multichannel image with no Quick Mask, whose only layers besides the working
/// type layer `besides` are the empty Background row, and whose targeted channel is the composite
/// (every ink is active) or one ink. A layer mask, a colour channel or a plain alpha channel as the
/// target, and 16- or 32-bit documents, are not measured.
pub fn active_inks(st: &crate::DocState, besides: Option<photocraft_doc::LayerId>) -> Option<Vec<usize>> {
    let doc = &st.doc;
    if doc.mode != ColorMode::Multichannel || doc.depth != photocraft_color::SampleType::U8 || doc.quick_mask.is_some() {
        return None;
    }
    let only_background = doc.layers.iter().filter(|l| Some(l.id) != besides).all(|l| {
        doc.is_background(l.id)
            && l.surface().is_some_and(|surface| {
                surface.format() == doc.pixel_format()
                    && surface.default_pixel().iter().all(|&value| value == 0.0)
                    && (surface.tile_count() == 0 || surface.content_bounds().is_empty())
            })
    });
    if !only_background {
        return None;
    }
    let inks: Vec<usize> = doc.channels.iter().enumerate().filter(|(_, c)| c.spot.is_some()).map(|(i, _)| i).collect();
    match st.channel_view.target {
        ChannelTarget::Composite if !inks.is_empty() => Some(inks),
        ChannelTarget::Alpha(i) if inks.contains(&i) && st.channel_view.all_inks => Some(inks),
        ChannelTarget::Alpha(i) if inks.contains(&i) => Some(vec![i]),
        _ => None,
    }
}

/// Prints `coverage` (0..=1 over `area`, row by row) as 100 % ink into the ink channels `inks`:
/// each pixel's density moves towards solid by its coverage, times the selection's own coverage
/// when `clip` is given, so an existing selection clips the fill. The part of `area` off the canvas
/// has no ink to print on and is left out.
pub fn fill_inks_with_coverage(doc: &mut Document, inks: &[usize], coverage: &[f32], area: photocraft_geom::Rect, clip: Option<&Surface>) {
    let canvas = area.intersect(&doc.bounds());
    if canvas.is_empty() || coverage.len() != area.width() as usize * area.height() as usize {
        return;
    }
    let width = area.width() as usize;
    let (cw, ch) = (canvas.width() as usize, canvas.height() as usize);
    let mut alpha = Vec::with_capacity(cw * ch);
    for y in canvas.y0..canvas.y1 {
        let row = (y - area.y0) as usize * width;
        for x in canvas.x0..canvas.x1 {
            let c = coverage[row + (x - area.x0) as usize];
            alpha.push(c * clip.map_or(1.0, |m| m.sample_channel(x, y, 0)));
        }
    }
    for &i in inks {
        let Some(channel) = doc.channels.get_mut(i) else { continue };
        let surface = &mut channel.surface;
        let mut density = surface.read_region(canvas);
        for (d, a) in density.iter_mut().zip(&alpha) {
            *d += (1.0 - *d) * a.clamp(0.0, 1.0);
        }
        surface.write_region(canvas, &density);
    }
}

/// The colorant count `edit.convertToProfile` converts to: the reference application was measured with a
/// five-colour profile only (#27660).
const MEASURED_COLORANTS: u8 = 5;

/// Whether the ICC `bytes` carry a `tag` (read from the tag table; a short or odd file has none).
fn has_tag(bytes: &[u8], tag: &[u8; 4]) -> bool {
    let count = bytes.get(128..132).map_or(0, |c| u32::from_be_bytes([c[0], c[1], c[2], c[3]]) as usize).min(1024);
    (0..count).any(|i| bytes.get(132 + i * 12..136 + i * 12) == Some(tag.as_slice()))
}

/// Refuses, before anything changes, a Convert to Profile of `doc` to the n-colour profile `dst`
/// outside what #27660 measured in the reference application: a three-layer 8-bit RGB document
/// without channels, a five-colour output profile without ink names, Use Dither off. Each error
/// names the case, so nothing is guessed.
pub(crate) fn admit_n_colour(doc: &Document, dst: &craft_cms::Profile, intent: craft_cms::Intent, dither: bool) -> Result<()> {
    let refuse = |why: String| Err(EngineError::Other(format!("Convert to Profile to the n-colour profile `{}` is not available: {why}", dst.description)));
    if dst.class != craft_cms::ProfileClass::Output {
        return refuse(format!("it is a {:?} profile, and only output profiles are converted to", dst.class));
    }
    let n = dst.channels();
    if n != usize::from(MEASURED_COLORANTS) {
        return refuse(format!("it has {n} colorants, and only profiles with {MEASURED_COLORANTS} are supported for now"));
    }
    if has_tag(&dst.to_bytes(), b"clrt") {
        return refuse("it stores ink names (a colorant table), which is not supported yet".into());
    }
    if dst.pcs_to_device(intent).is_err() || dst.device_to_pcs(intent).is_err() {
        return refuse("it needs tables in both directions (AToB and BToA)".into());
    }
    if doc.mode != ColorMode::Rgb || doc.depth != photocraft_color::SampleType::U8 {
        return refuse(format!("only 8-bit RGB documents are converted for now (this one is {}-bit {:?})", doc.depth.bits(), doc.mode));
    }
    if !doc.channels.is_empty() || doc.quick_mask.is_some() {
        return refuse("the document has alpha or spot channels or a Quick Mask; delete them first".into());
    }
    if dither {
        return refuse("Use Dither is not supported for it yet".into());
    }
    Ok(())
}

/// The display colour (sRGB) of each of `dst`'s `n` inks: its solid on paper through the
/// profile's own device-to-PCS table. The reference application's colours were not measured.
fn colorant_colours(dst: &craft_cms::Profile, n: usize) -> Result<Vec<Color>> {
    let shown = craft_cms::Transform::new(dst, craft_cms::Builtin::Srgb.profile(), craft_cms::Intent::RelativeColorimetric, false)
        .map_err(|e| EngineError::Other(e.to_string()))?;
    (0..n)
        .map(|i| {
            let mut solid = vec![0.0f32; n];
            if let Some(ink) = solid.get_mut(i) {
                *ink = 1.0;
            }
            let mut rgb = [0.0f32; 3];
            shown.eval(&solid, &mut rgb).map_err(|e| EngineError::Other(e.to_string()))?;
            Ok(Color::rgb(rgb[0].clamp(0.0, 1.0), rgb[1].clamp(0.0, 1.0), rgb[2].clamp(0.0, 1.0)))
        })
        .collect()
}

/// Edit › Convert to Profile to an n-colour output profile (called by
/// `color_cmds::convert_to_profile`, #27660): the document is flattened whatever Flatten says and
/// becomes a Multichannel document tagged with `dst`, one spot channel per colorant in the
/// profile's order, named "Colorant N", holding the device value as ink density. One "Convert to
/// Profile" state; `untagged` is the source profile of a document without one.
pub(crate) fn convert_to_n_colour(
    s: &mut Session,
    untagged: &craft_cms::Profile,
    dst: &craft_cms::Profile,
    intent: craft_cms::Intent,
    bpc: bool,
    dither: bool,
) -> Result<Vec<String>> {
    let cms = |e: craft_cms::CmsError| EngineError::Other(e.to_string());
    let Some((doc, view)) = s.active().map(|st| (&st.doc, st.channel_view.clone())) else {
        return Err(EngineError::NoDocument);
    };
    admit_n_colour(doc, dst, intent, dither)?;
    let n = dst.channels();
    let colours = colorant_colours(dst, n)?;
    let view_before = crate::channel_cmds::view_before_step(s);
    let target_before = view.target;
    let names = s.edit("Convert to Profile", |doc, active| {
        // Dense over the canvas, per pixel: the flattened image (16 B), its three planes and their
        // interleaved copy (12 B each), the converted inks (4 B each) and each ink's density
        // and stored plane (8 B): refuse a canvas past the working budget before allocating.
        let per_px = 40u64.saturating_add((n as u64).saturating_mul(12));
        crate::allocation::check_dense(doc.bounds(), per_px, "converting to an n-colour profile")?;
        crate::color_cmds::flatten_for_conversion(doc, active, "edit.convertToProfile")?;
        let embedded = crate::color_cmds::embedded_profile(doc);
        let src = embedded.as_deref().unwrap_or(untagged);
        let to_inks = craft_cms::Transform::new(src, dst, intent, bpc).map_err(cms)?;
        let planes = flattened_planes(doc);
        let [r, g, b] = planes.as_slice() else {
            return Err(EngineError::Other("an RGB document has three colour channels".into()));
        };
        let rgb: Vec<f32> = r.iter().zip(g).zip(b).flat_map(|((r, g), b)| [*r, *g, *b]).collect();
        let mut device = vec![0.0f32; r.len().saturating_mul(n)];
        to_inks.convert_f32(&rgb, 3, &mut device, n, false).map_err(cms)?;
        drop(rgb);
        let names: Vec<String> = (1..=n).map(|i| format!("Colorant {i}")).collect();
        // The device value is the ink density (0 = paper, 1 = solid).
        doc.channels = names
            .iter()
            .zip(colours)
            .enumerate()
            .map(|(i, (name, colour))| {
                let density: Vec<f32> = device.iter().skip(i).step_by(n).copied().collect();
                AlphaChannel { spot: Some((colour, 0.0)), ..AlphaChannel::new(name.clone(), channel_surface(doc, &density)) }
            })
            .collect();
        doc.mode = ColorMode::Multichannel;
        // As Image › Mode › Multichannel leaves it: the image is its channels, above an empty, locked Background row.
        let mut background = Layer::raster("Background", doc.pixel_format());
        background.locks.transparency = true;
        background.locks.position = true;
        *active = Some(background.id);
        doc.layers = vec![background].into();
        doc.color_table = None;
        doc.duotone = None;
        doc.icc_profile = Some(dst.to_bytes());
        Ok(names)
    })?;
    // The Channels view, as after Image › Mode › Multichannel: every ink's eye is on; a targeted
    // colour channel stays the ink at its index, the composite becomes every ink.
    remap_view(s, &view, &[]);
    if let Some(st) = s.active_mut() {
        for i in 0..names.len() {
            st.channel_view.set_alpha_visible(i, true);
        }
        match (target_before, st.channel_view.target) {
            (ChannelTarget::Color(k), ChannelTarget::Composite) if k < names.len() => st.channel_view.target = ChannelTarget::Alpha(k),
            (_, ChannelTarget::Composite) => {
                st.channel_view.target = ChannelTarget::Alpha(0);
                st.channel_view.all_inks = true;
            }
            _ => {}
        }
        crate::channel_cmds::fix_view(st);
    }
    let after = s.active().map(|st| Box::new(st.channel_view.clone()));
    if let Some(after) = after {
        crate::channel_cmds::keep_view_for_undo_and_redo(s, view_before, crate::channel_cmds::RedoView::Whole(after));
    }
    Ok(names)
}

pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: "image.mode.multichannel",
        label: "Multichannel",
        menu: &["Image", "Mode"],
        shortcut: None,
        params: r##"{} (flattens; RGB → Cyan/Magenta/Yellow, CMYK → Cyan/Magenta/Yellow/Black, Lab → Alpha 1–3, Grayscale → Black, Duotone → its inks)"##,
        enabled,
        run: to_multichannel,
        journal: true,
    }]
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "multichannel_background_tests.rs"]
mod background_tests;

#[cfg(test)]
#[path = "multichannel_to_gray_tests.rs"]
mod multichannel_to_gray_tests;
