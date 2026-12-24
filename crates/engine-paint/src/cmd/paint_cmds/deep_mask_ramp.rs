//! A Smooth, Perceptual or Linear gradient on a 16- or 32-bit layer mask of an RGB document (#19361).
//!
//! The method interpolates the colours as light and the mask stores the working gray's level of each
//! colour's luminance. The two depths differ only in how they read a stop: a 16-bit document takes
//! RGB 128 as an sRGB number (it stores 0.4137), a 32-bit document as linear light (0.6725). Black,
//! white and the primaries are the same number either way, so their ramps are the same in both.

use std::sync::Arc;

use photocraft_color::convert::{rgb_to_gray, srgb_to_linear};
use photocraft_color::{ColorMode, SampleType};
use photocraft_io::GradientMethod;
use photocraft_io::gradient_bake::{bake_deep_mask_luminance, bake_smooth_mask_opacity};
use serde_json::Value;

use super::gradients;
use crate::{Result, Session};

/// Mask level at lightness `Y^(1/3)` = 0, 1/40, …, 1 with the default Dot Gain 20 % gray, measured
/// on black → white ramps (Smooth and Perceptual agree within 0.0003). `craft-cms` gives levels
/// 0.001 lower in the middle and up to 0.004 higher in the darkest tenth.
const DOT_GAIN_20_LEVEL: [f32; 41] = [
    0.0000, 0.0003, 0.0020, 0.0068, 0.0161, 0.0276, 0.0377, 0.0492, 0.0621, 0.0760, 0.0912, 0.1076, 0.1250, 0.1435, 0.1631, 0.1838, 0.2054, 0.2281, 0.2518,
    0.2764, 0.3021, 0.3286, 0.3561, 0.3845, 0.4139, 0.4441, 0.4752, 0.5072, 0.5401, 0.5738, 0.6084, 0.6439, 0.6802, 0.7173, 0.7552, 0.7940, 0.8336, 0.8740,
    0.9152, 0.9572, 1.0000,
];

/// How the Gradient tool is set for this drag.
#[derive(Clone, Copy)]
pub(super) struct Tool {
    pub method: Option<GradientMethod>,
    pub classic: bool,
    pub use_transparency: bool,
    /// 0..=1.
    pub smoothness: f32,
    /// The target is a 32-bit RGB document's mask and the blend mode is Normal, the only one
    /// measured there.
    pub normal_float: bool,
}

/// Luminance to mask level.
enum Levels {
    DotGain20,
    /// Another gray working space, from linear light.
    Space(Arc<craft_cms::Transform>),
}

impl Levels {
    fn new(s: &Session) -> Option<Self> {
        use crate::color_cmds::ColorExt;
        if s.color().settings.working_gray == craft_cms::Builtin::DotGain20Compat.id() {
            return Some(Self::DotGain20);
        }
        let opts = craft_cms::TransformOptions { intent: craft_cms::Intent::RelativeColorimetric, bpc: true, ..Default::default() };
        let light = Arc::new(craft_cms::Builtin::LinearSrgb.profile().clone());
        craft_cms::cached(&light, &s.color().working(ColorMode::Grayscale), opts).ok().map(Self::Space)
    }

    fn level(&self, y: f32) -> f32 {
        let y = y.clamp(0.0, 1.0);
        match self {
            Self::DotGain20 => {
                let x = y.cbrt() * 40.0;
                let i = (x as usize).min(39);
                let at = |i: usize| DOT_GAIN_20_LEVEL.get(i).copied().unwrap_or(1.0);
                at(i) + (at(i + 1) - at(i)) * (x - i as f32)
            }
            Self::Space(to_gray) => {
                let mut out = [0.0f32; 16];
                match to_gray.eval(&[y; 3], &mut out) {
                    Ok(_) if out[0].is_finite() => out[0].clamp(0.0, 1.0),
                    _ => y,
                }
            }
        }
    }

    /// The luminance stored as `level` ([`Self::level`] only rises, so halving finds it).
    fn luminance(&self, level: f32) -> f32 {
        if level <= 0.0 {
            return 0.0;
        }
        if level >= 1.0 {
            return 1.0;
        }
        let (mut low, mut high) = (0.0f32, 1.0f32);
        for _ in 0..24 {
            let mid = (low + high) * 0.5;
            if self.level(mid) < level { low = mid } else { high = mid }
        }
        (low + high) * 0.5
    }
}

/// The mask levels of the drag's gradient as dense stops, or `None` on another target and for a method with
/// no measured ramp here (Classic, Stripes). `merged` are the command's stops with their opacity joined in.
pub(super) fn stops(s: &Session, p: &Value, tool: Tool, merged: &gradients::Stops, ends: [[f32; 4]; 2]) -> Result<Option<gradients::Stops>> {
    let Some(method @ (GradientMethod::Smooth | GradientMethod::Perceptual | GradientMethod::Linear)) = tool.method else { return Ok(None) };
    let Some(st) = s.active() else { return Ok(None) };
    let deep = crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Mask && st.doc.mode == ColorMode::Rgb && st.doc.depth == SampleType::U16;
    if !deep && !tool.normal_float {
        return Ok(None);
    }
    let Some(levels) = Levels::new(s) else { return Ok(None) };
    let float = st.doc.depth == SampleType::F32;
    let (colours, opacity) = source(s, p, ends)?;
    let from_document = if float { None } else { document_light(s, &st.doc) };
    let from_document = from_document.as_deref();
    let light: Vec<(f32, [f32; 3])> = colours.iter().map(|(t, c)| (*t, stop_light(&levels, [c[0], c[1], c[2]], float, tool.classic, from_document))).collect();
    let mut ramp = bake_deep_mask_luminance(&light, method, tool.smoothness);
    if ramp.is_empty() {
        return Ok(None);
    }

    let translucent = tool.use_transparency && opacity.iter().any(|(_, o)| *o < 1.0);
    let fade: Option<Vec<(f32, f32)>> = (method == GradientMethod::Smooth && tool.smoothness >= 1.0 && translucent && colours.iter().all(|(_, c)| c[3] >= 1.0))
        .then(|| {
            let mids = vec![0.5; opacity.len().saturating_sub(1)];
            let stops: Vec<(f32, f32)> = opacity.iter().map(|(t, o)| (t.clamp(0.0, 1.0), o.clamp(0.0, 1.0))).collect();
            // The 32-bit fade keeps the curve it had.
            let mut fade =
                if float { photocraft_io::bake_gradient_smooth_opacity(opacity.clone(), &mids) } else { bake_smooth_mask_opacity(opacity.clone(), &mids) };
            // The curve runs through its stops; one between two of its samples would be lost.
            fade.retain(|(t, _)| stops.iter().all(|(at, _)| at != t));
            fade.extend(stops);
            fade.sort_by(|a, b| a.0.total_cmp(&b.0));
            fade
        });
    let fade: gradients::Stops = match fade {
        Some(fade) => fade.into_iter().map(|(t, o)| (t, [0.0, 0.0, 0.0, o])).collect(),
        None if translucent => with_opacity_steps(merged, &colours, &opacity),
        None => merged.clone(),
    };
    // The opacity has its own sample positions, also outside the colour stops: a narrow notch would
    // fall between the colours' samples. Coincident colour stops stay as they are. An opacity that
    // never changes (transparency off, or fully opaque) has nothing to place.
    let opacity_varies = fade.windows(2).any(|w| w[0].1[3] != w[1].1[3]);
    // Two opacity stops at one position are a step: the ramp needs two entries there, the first with
    // the opacity before the position and the last with the opacity after it.
    let between: Vec<(f32, f32)> = fade
        .iter()
        .enumerate()
        .filter(|_| opacity_varies)
        .filter(|(_, (t, _))| (0.0..=1.0).contains(t))
        .filter(|(i, (t, _))| i.checked_sub(1).and_then(|k| fade.get(k)).is_none_or(|(at, _)| at != t))
        .flat_map(|(_, (t, _))| {
            let (first, end) = (ramp.partition_point(|(at, _)| at < t), ramp.partition_point(|(at, _)| at <= t));
            let wanted = (fade.partition_point(|(at, _)| at <= t) - fade.partition_point(|(at, _)| at < t)).min(2);
            let y = match (first.checked_sub(1).and_then(|k| ramp.get(k)), ramp.get(first), end.checked_sub(1).and_then(|k| ramp.get(k))) {
                (_, Some((at, _)), Some((_, y))) if at == t => Some(*y),
                (Some((t0, y0)), Some((t1, y1)), _) => Some(y0 + (y1 - y0) * (t - t0) / (t1 - t0)),
                (Some((_, y)), None, _) | (None, Some((_, y)), _) => Some(*y),
                (None, None, _) => None,
            };
            let missing = wanted.saturating_sub(end - first);
            std::iter::repeat_n(y.map(|y| (*t, y)), missing).flatten()
        })
        .collect();
    ramp.extend(between);
    ramp.sort_by(|a, b| a.0.total_cmp(&b.0));
    // The ramp is sorted, so the opacity is read in one ordered pass over its stops.
    let mut alpha = OrderedOpacity::new(&fade);
    let mut previous = f32::NAN;
    let dense: gradients::Stops = ramp
        .into_iter()
        .map(|(t, y)| {
            let g = levels.level(y);
            // The first entry at a position takes the opacity up to it, the others the opacity after it.
            let a = if t == previous { alpha.after(t) } else { alpha.at(t) };
            previous = t;
            (t, [g, g, g, a])
        })
        .collect();
    Ok(Some(thin(dense, MAX_STOPS)))
}

/// The merged stops with each opacity step put back. Merging joins stops at one position into a
/// single stop with the opacity up to it, so the opacity after it would fade in over the next
/// interval. Here such a position gets two stops: the opacity before the step and the one after
/// it, each times the colours' own alpha.
fn with_opacity_steps(merged: &gradients::Stops, colours: &gradients::Stops, opacity: &[(f32, f32)]) -> gradients::Stops {
    let mut sorted: Vec<(f32, f32)> = opacity.iter().filter(|(t, _)| t.is_finite()).map(|(t, o)| (t.clamp(0.0, 1.0), o.clamp(0.0, 1.0))).collect();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut fade = merged.clone();
    for group in sorted.chunk_by(|a, b| a.0 == b.0) {
        let (Some((t, before)), Some((_, after))) = (group.first(), group.last()) else { continue };
        if before == after {
            continue;
        }
        let colour_alpha = photocraft_algo::paint::sample_stops(colours, *t)[3];
        let start = fade.partition_point(|(at, _)| *at < *t - 1e-6);
        let end = fade.partition_point(|(at, _)| *at <= *t + 1e-6);
        fade.splice(start..end, [(*t, [0.0, 0.0, 0.0, colour_alpha * before]), (*t, [0.0, 0.0, 0.0, colour_alpha * after])]);
    }
    fade
}

/// The most stops handed to the rasterizer, whatever the number of colour and opacity stops: it
/// searches them for every pixel it paints. A ramp from a few stops is far below this.
const MAX_STOPS: usize = 256;

/// `stops` (sorted) reduced to at most `max` of them (`max >= 2`): the end stops stay, then the stop
/// whose level or opacity is furthest from the straight line between its kept neighbours is added
/// until the budget is spent. A hard step (coincident stops) is that far off, so it stays unless a
/// bigger deviation takes the last place. Fewer than `max` stops come back as they are.
fn thin(stops: gradients::Stops, max: usize) -> gradients::Stops {
    let n = stops.len();
    if n <= max.max(2) {
        return stops;
    }
    // The interior stop of `lo..hi` furthest from the line between those two, and by how much.
    let worst = |lo: usize, hi: usize| -> Option<(usize, usize, usize, f32)> {
        let (a, b) = (stops.get(lo)?, stops.get(hi)?);
        (lo + 1..hi)
            .filter_map(|m| {
                let (t, v) = stops.get(m)?;
                let k = if b.0 > a.0 { (t - a.0) / (b.0 - a.0) } else { 0.0 };
                let d = [0, 3].iter().map(|&c| (v[c] - (a.1[c] + (b.1[c] - a.1[c]) * k)).abs()).fold(0.0, f32::max);
                Some((lo, hi, m, d))
            })
            .max_by(|x, y| x.3.total_cmp(&y.3))
    };
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;
    let mut kept = 2;
    let mut spans: Vec<(usize, usize, usize, f32)> = worst(0, n - 1).into_iter().collect();
    while kept < max {
        let Some(at) = spans.iter().enumerate().max_by(|x, y| x.1.3.total_cmp(&y.1.3)).map(|(i, _)| i) else { break };
        let (lo, hi, m, d) = spans.swap_remove(at);
        if d <= 0.0 {
            // What is left lies on its lines.
            break;
        }
        keep[m] = true;
        kept += 1;
        spans.extend(worst(lo, m));
        spans.extend(worst(m, hi));
    }
    stops.into_iter().zip(keep).filter_map(|(s, k)| k.then_some(s)).collect()
}

/// The opacity of sorted stops at ascending positions: [`photocraft_algo::paint::sample_stops`]'s
/// value (the first stop up to its position, the last one after it, a step where stops coincide),
/// with the segment carried forward instead of searched again for each position.
struct OrderedOpacity<'a> {
    stops: &'a [(f32, [f32; 4])],
    /// The end of the segment the last position fell in.
    end: usize,
}

impl<'a> OrderedOpacity<'a> {
    fn new(stops: &'a [(f32, [f32; 4])]) -> Self {
        Self { stops, end: 1 }
    }

    /// The opacity just after `t`: at coincident stops, the last one's.
    fn after(&self, t: f32) -> f32 {
        let end = self.stops.partition_point(|(at, _)| *at <= t);
        self.stops.get(end.saturating_sub(1)).map_or(0.0, |s| s.1[3])
    }

    fn at(&mut self, t: f32) -> f32 {
        let stops = self.stops;
        let (Some(first), Some(last)) = (stops.first(), stops.last()) else { return 0.0 };
        if stops.len() < 2 || t <= first.0 {
            return first.1[3];
        }
        while self.end < stops.len() && t > stops[self.end].0 {
            self.end += 1;
        }
        let Some((a, b)) = stops.get(self.end).zip(stops.get(self.end - 1)).map(|(b, a)| (a, b)) else { return last.1[3] };
        let k = if b.0 > a.0 { (t - a.0) / (b.0 - a.0) } else { 0.0 };
        a.1[3] + (b.1[3] - a.1[3]) * k
    }
}

/// The gradient's colour stops and its opacity stops, apart and not yet converted.
fn source(s: &Session, p: &Value, ends: [[f32; 4]; 2]) -> Result<(gradients::Stops, Vec<(f32, f32)>)> {
    if let Some((colours, opacity)) = gradients::tool_fill_stops(s, p)? {
        let colours = colours.into_iter().map(|(t, c)| (t, c.to_rgb())).map(|(t, [r, g, b])| (t, [r, g, b, 1.0])).collect();
        return Ok((colours, opacity));
    }
    // The legacy `colors` list, evenly spaced.
    let colours: Vec<[f32; 4]> = match p.get("colors").and_then(Value::as_array) {
        Some(list) => list.iter().map(|v| super::color(Some(v), ends[0])).collect(),
        None => ends.to_vec(),
    };
    let last = colours.len().saturating_sub(1).max(1) as f32;
    let colours = colours.into_iter().enumerate().map(|(i, c)| (i as f32 / last, c)).collect();
    Ok((colours, gradients::transparency_param(p, "paint.gradient")?.unwrap_or_default()))
}

/// A 16-bit document's RGB numbers as linear sRGB light, through its own profile (as the 8-bit
/// mask reads them); a wide-gamut colour comes out outside 0..=1.
fn document_light(s: &Session, doc: &photocraft_doc::Document) -> Option<Arc<craft_cms::Transform>> {
    use crate::color_cmds::ColorExt;
    let opts = craft_cms::TransformOptions { intent: craft_cms::Intent::RelativeColorimetric, bpc: true, ..Default::default() };
    craft_cms::cached(&s.color().document_profile(doc), &Arc::new(craft_cms::Builtin::LinearSrgb.profile().clone()), opts).ok()
}

/// A colour stop as linear light. Gradient mode stores a fixed level for a stop (16-bit: its luma,
/// 32-bit: a colour's HSL lightness), so there the stop is the grey light that gives this level.
fn stop_light(levels: &Levels, rgb: [f32; 3], float: bool, classic: bool, from_document: Option<&craft_cms::Transform>) -> [f32; 3] {
    let rgb = rgb.map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 });
    let grey = (rgb[0] - rgb[1]).abs() <= 1e-5 && (rgb[1] - rgb[2]).abs() <= 1e-5;
    match (float, classic) {
        (true, _) if classic || grey => rgb,
        (true, _) => {
            let high = rgb[0].max(rgb[1]).max(rgb[2]);
            let low = rgb[0].min(rgb[1]).min(rgb[2]);
            [levels.luminance((high + low) * 0.5); 3]
        }
        (false, true) => {
            let mut out = [0.0f32; 16];
            match from_document.map(|t| t.eval(&rgb, &mut out)) {
                Some(Ok(_)) if out[..3].iter().all(|v| v.is_finite()) => [out[0], out[1], out[2]],
                _ => rgb.map(srgb_to_linear),
            }
        }
        (false, false) => [levels.luminance(rgb_to_gray(rgb)); 3],
    }
}
