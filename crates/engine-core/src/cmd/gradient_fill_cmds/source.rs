//! A Gradient Fill layer's kept Photoshop gradient (#13557). A fill read from a PSD with
//! Smoothness, a method other than Classic or Lab stops renders dense stops baked from
//! Photoshop's own few stops, which it keeps as [`GradientInterpolation`]. Its editors work on
//! a *view* of the fill holding those stops ([`source_view`]); an edited view is written back
//! into the record and baked again ([`rebake`]).

use std::sync::Arc;

use photocraft_color::convert::{CmykSpace, cmyk_to_rgb, rgb_to_cmyk, srgb_to_lab, with_cmyk_space};
use photocraft_color::{Color, ColorMode};
use photocraft_doc::effects::GradientInterpolation;
use photocraft_doc::{Document, Fill};
use photocraft_io::gradient_bake;
use serde_json::Value;

use super::bad;
use crate::Result;

/// The fill as its editors show it: when it keeps Photoshop's own gradient, that gradient's
/// colour stops and midpoints (and its own opacity stops, when it has them) in place of the
/// baked ones. Any other fill is returned as it is.
pub fn source_view(f: &Fill) -> Fill {
    let mut out = f.clone();
    if let Fill::Gradient { stops, midpoints, opacity_stops, interpolation: Some(src), .. } = &mut out {
        let mut held = src.stops.clone();
        held.sort_by(|a, b| a.0.total_cmp(&b.0));
        *stops = held;
        *midpoints = src.midpoints.clone();
        if !src.opacity_stops.is_empty() {
            let mut held = src.opacity_stops.clone();
            held.sort_by(|a, b| a.0.total_cmp(&b.0));
            *opacity_stops = held;
        }
    }
    out
}

/// Colour stops, midpoints, opacity stops and (method, Smoothness) of a view.
type BakeInputs<'a> = (&'a Vec<(f32, photocraft_color::Color)>, &'a Vec<f32>, &'a Vec<(f32, f32)>, Option<(&'a str, f32)>);

/// The parts of a view that baking depends on.
fn bake_inputs(f: &Fill) -> Option<BakeInputs<'_>> {
    match f {
        Fill::Gradient { stops, midpoints, opacity_stops, interpolation, .. } => {
            Some((stops, midpoints, opacity_stops, interpolation.as_ref().map(|s| (s.method.as_str(), s.smoothness))))
        }
        _ => None,
    }
}

/// [`rebake_with`] for the fill or stroke of a shape, which keeps the kind of ramp it has: the shared one that shapes
/// store, or a fill layer's curve when the shape was read from a fill layer with a vector mask (#27126). An opacity that is
/// the same all along doesn't always tell which one it had; then it gets the shared one.
pub fn rebake(edited: Fill, before: &Fill, original: &Fill) -> Fill {
    let from_layer = matches!(original, Fill::Gradient { opacity_stops, interpolation: Some(src), .. }
        if gradient_bake::bake_fill_opacity(src).as_ref() == Some(opacity_stops) && gradient_bake::bake_interpolation_opacity(src).as_ref() != Some(opacity_stops));
    rebake_with(edited, before, original, if from_layer { gradient_bake::bake_fill_opacity } else { gradient_bake::bake_interpolation_opacity })
}

/// [`rebake_with`] for a fill layer, whose Smooth transparency follows its own curve (#27126).
pub(super) fn rebake_layer(edited: Fill, before: &Fill, original: &Fill) -> Fill {
    rebake_with(edited, before, original, gradient_bake::bake_fill_opacity)
}

/// The opacity stops that draw a record, if its transparency needs any: a fill layer's or the shared ones.
type BakeOpacity = fn(&GradientInterpolation) -> Option<Vec<(f32, f32)>>;

/// `edited` (a [`source_view`] of `original`, as `before`, with edits) as a fill again. When
/// nothing baking depends on changed, the original stops are kept exactly (geometry edits don't
/// bake again); else the view's stops become Photoshop's gradient and are baked. A gradient
/// that is plain again (Classic, Smoothness 0, not Lab) drops its record: its stops and
/// midpoints render as they are. `bake_opacity` gives the opacity stops to draw.
fn rebake_with(mut edited: Fill, before: &Fill, original: &Fill, bake_opacity: BakeOpacity) -> Fill {
    let unchanged = bake_inputs(&edited) == bake_inputs(before);
    let Fill::Gradient { stops, midpoints, opacity_stops, interpolation, .. } = &mut edited else { return edited };
    if unchanged {
        if let Fill::Gradient { stops: s0, midpoints: m0, opacity_stops: o0, interpolation: i0, .. } = original {
            (*stops, *midpoints, *opacity_stops, *interpolation) = (s0.clone(), m0.clone(), o0.clone(), i0.clone());
        }
        return edited;
    }
    let Some(src) = interpolation else { return edited };
    let lab = stops.iter().all(|(_, c)| c.mode == ColorMode::Lab);
    let opaque = opacity_stops.iter().all(|o| o.1 >= 1.0 - 1e-4);
    if opaque {
        src.opacity_stops.clear();
        src.opacity_midpoints.clear();
    } else {
        if opacity_stops.len() != src.opacity_stops.len() {
            src.opacity_midpoints = kept_segment_mids(&src.opacity_stops, &src.opacity_midpoints, opacity_stops);
        }
        src.opacity_stops = opacity_stops.clone();
    }
    let method = gradient_bake::interpolation_method(src);
    if method.is_none_or(|m| m == gradient_bake::Method::Classic) && src.smoothness <= 0.0 && !lab {
        // A fill holds no opacity midpoints: ones off the middle stay baked in.
        if let Some(baked) = gradient_bake::bake_interpolation_opacity(src) {
            *opacity_stops = baked;
        }
        *interpolation = None;
        return edited;
    }
    if stops.len() != src.stops.len() {
        // A new segment starts halfway; the view's midpoints already follow its stops.
        midpoints.resize(stops.len().saturating_sub(1), 0.5);
    }
    src.stops = stops.clone();
    src.midpoints = if midpoints.iter().all(|m| (m - 0.5).abs() < 1e-6) { Vec::new() } else { std::mem::take(midpoints) };
    midpoints.clear();
    *stops = gradient_bake::bake_interpolation(src);
    if let Some(baked) = bake_opacity(src) {
        *opacity_stops = baked;
    }
    edited
}

/// `f` with its colours in the model of `doc`'s mode, as a fill layer of a document in that mode holds them
/// ([`Fill::in_mode`]); the one exception is the profile path below, where the kept and baked stops stay
/// RGB. A kept gradient whose render stops are still it baked is baked again:
/// - Smooth keeps its own stops in the model they were given in, as the reference application's
///   gradient does, and converts their bake once: its curve comes from the stops' RGB colours,
///   and a CMYK document renders it converted (an RGB red stop renders as that red painted).
///   Converting the kept stops first would bake from their CMYK round trip, off by up to 7 levels.
/// - Other methods have their own stops converted and baked from them, as before.
///
/// Converting the baked stops of either afterwards would no longer match the record, and a save
/// would drop it; [`gradient_bake::interpolation_matches`] compares each baked colour in the stored
/// stop's mode.
///
/// A CMYK document with its own profile follows [`through_document_inks`] for the Smooth, Perceptual,
/// Linear and Classic methods and for a fill that keeps no gradient (Classic at Smoothness 0), whose
/// stops it keeps in RGB. Stripes, stops given in inks and a fill already stored in inks are converted
/// as above. `before` is the layer's fill that `f` is an edit of.
pub fn fill_in_mode(f: Fill, before: Option<&Fill>, doc: &Document) -> Fill {
    match photocraft_compose::cmyk_space(doc) {
        Some(space) => through_document_inks(f, before, &space),
        None => converted(f, doc.mode),
    }
}

/// A gradient fill in a CMYK document whose own profile is `space` (#28530). The reference
/// application takes the stop colours to the document's inks and back, blends them there and
/// separates each pixel with the document's profile. So the kept stops become the RGB colours the
/// document can print, and their bake stays RGB: the compositor separates it with the profile. For
/// the Classic method it separates the two stops and blends their inks instead (#28532).
///
/// RGB stops read the same with and without the profile, for editors, thumbnails and files. A
/// profile's two tables don't invert each other exactly, so a colour `before` already holds is
/// kept: editing a fill again doesn't move its stops.
///
/// A fill that keeps no gradient has its own stops made printable and kept in RGB too, so a later
/// Smoothness or method starts from RGB stops. A fill whose stops are inks (given so, or stored
/// before the document had its profile) keeps them.
fn through_document_inks(mut f: Fill, before: Option<&Fill>, space: &Arc<CmykSpace>) -> Fill {
    let rgb = |stops: &[(f32, Color)]| stops.iter().all(|(_, c)| c.mode != ColorMode::Cmyk);
    if let Fill::Gradient { stops, opacity_stops, interpolation, .. } = &mut f
        && rgb(stops)
    {
        match interpolation {
            None => {
                print_stops(stops, before, space);
                return f;
            }
            Some(src)
                if !matches!(gradient_bake::interpolation_method(src), None | Some(gradient_bake::Method::Stripes))
                    // Stops given in inks (from a file) were not measured (#28532): an edit keeps their inks.
                    && rgb(&src.stops)
                    && gradient_bake::interpolation_matches(src, stops, opacity_stops) =>
            {
                print_stops(&mut src.stops, before, space);
                *stops = gradient_bake::bake_interpolation(src);
                return f;
            }
            Some(_) => {}
        }
    }
    converted(f, ColorMode::Cmyk)
}

/// `stops` as the RGB colours `space` can print. A colour `before` holds, in its editors' view, is kept.
fn print_stops(stops: &mut [(f32, Color)], before: Option<&Fill>, space: &Arc<CmykSpace>) {
    let held = before.map(source_view);
    let held: Vec<(f32, [f32; 3])> = match &held {
        Some(Fill::Gradient { stops, .. }) => stops.iter().map(|(t, c)| (*t, c.to_rgb())).collect(),
        _ => Vec::new(),
    };
    for (t, c) in stops {
        let rgb = c.to_rgb();
        // The stop at the same location, else the closest colour: two stops can differ by less than a level.
        let kept = held.iter().filter(|h| sent_back(h.1, rgb)).min_by(|a, b| {
            let rank = |h: &(f32, [f32; 3])| (h.0 != *t, h.1.iter().zip(rgb).map(|(a, b)| (a - b).abs()).sum::<f32>());
            let (a, b) = (rank(a), rank(b));
            a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
        });
        let [r, g, b] = kept.map_or_else(|| printed(rgb, space), |h| h.1);
        *c = Color::rgba(r, g, b, c.alpha);
    }
}

/// Whether `sent` is the colour `held` as an edit sends it back: unchanged, or in the 8-bit levels the
/// editors show. Any other colour is a new one, however close.
fn sent_back(held: [f32; 3], sent: [f32; 3]) -> bool {
    let same = |held: [f32; 3]| held.iter().zip(sent).all(|(a, b)| (a - b).abs() <= 1e-5);
    same(held) || same(held.map(|v| (v * 255.0).round() / 255.0))
}

/// The just noticeable difference between two Lab colours.
const NOTICEABLE: f32 = 2.3;

/// The darkest a channel comes back from the inks: the reference application's black returns as 0.2,
/// 0.3, 0.1 of a level. Smooth and Perceptual blend cube roots, so this much is visible in the ramp.
const DARKEST: f32 = 0.2 / 255.0;

/// The colour `space` prints for `rgb`: `rgb` itself when the print looks the same. A profile's
/// round trip isn't exact, and black shows by how much: it is always printable, yet comes back a
/// few levels lighter, which near black would cost many points of ink.
fn printed(rgb: [f32; 3], space: &Arc<CmykSpace>) -> [f32; 3] {
    let print = |rgb| with_cmyk_space(Some(space), || cmyk_to_rgb(rgb_to_cmyk(rgb)));
    let moved = |rgb| {
        let [a, b] = [rgb, print(rgb)].map(srgb_to_lab);
        a.iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum::<f32>().sqrt()
    };
    let kept = moved(rgb) < NOTICEABLE + moved([0.0; 3]);
    (if kept { rgb } else { print(rgb) }).map(|v| v.max(DARKEST))
}

/// [`fill_in_mode`] with the built-in conversions.
pub(super) fn converted(f: Fill, mode: ColorMode) -> Fill {
    let baked = matches!(&f, Fill::Gradient { stops, opacity_stops, interpolation: Some(src), .. }
        if gradient_bake::interpolation_matches(src, stops, opacity_stops));
    if !baked {
        return f.in_mode(mode);
    }
    let mut f = f;
    if let Fill::Gradient { stops, interpolation: Some(src), .. } = &mut f {
        if gradient_bake::interpolation_method(src) == Some(gradient_bake::Method::Smooth) {
            *stops = gradient_bake::bake_interpolation(src).into_iter().map(|(t, c)| (t, c.in_mode(mode))).collect();
        } else {
            src.stops.iter_mut().for_each(|(_, c)| *c = c.in_mode(mode));
            *stops = gradient_bake::bake_interpolation(src);
        }
    }
    f
}

/// The midpoints of `new`'s segments after a stop was added or deleted: a segment between the
/// same two locations as one of `old`'s keeps its midpoint, a split or merged one starts halfway.
fn kept_segment_mids(old: &[(f32, f32)], old_mids: &[f32], new: &[(f32, f32)]) -> Vec<f32> {
    let sorted = |s: &[(f32, f32)]| {
        let mut t: Vec<f32> = s.iter().map(|s| s.0).collect();
        t.sort_by(f32::total_cmp);
        t
    };
    let (old, new) = (sorted(old), sorted(new));
    let mids: Vec<f32> =
        new.windows(2).map(|w| old.windows(2).position(|o| o[0] == w[0] && o[1] == w[1]).and_then(|k| old_mids.get(k).copied()).unwrap_or(0.5)).collect();
    if mids.iter().all(|m| (m - 0.5).abs() < 1e-6) { Vec::new() } else { mids }
}

/// The interpolation method `method` names, `None` without one.
pub(super) fn method_param(cmd: &str, p: &Value) -> Result<Option<gradient_bake::Method>> {
    match p.get("method") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_str()
            .and_then(gradient_bake::Method::from_name)
            .map(Some)
            .ok_or_else(|| bad(cmd, "`method` is \"classic\", \"perceptual\", \"linear\", \"smooth\" or \"stripes\"")),
    }
}

/// `gradient.fill.set`'s `method` and `smoothness` (Photoshop's interpolation) on a view: they
/// start a record when the fill has none (its stops and midpoints as they are).
pub fn apply_interpolation_params(cmd: &str, view: &mut Fill, p: &Value) -> Result<()> {
    let method = method_param(cmd, p)?;
    let smoothness = match p.get("smoothness") {
        None | Some(Value::Null) => None,
        Some(v) => {
            Some(v.as_f64().filter(|s| s.is_finite() && (0.0..=100.0).contains(s)).ok_or_else(|| bad(cmd, "`smoothness` is a percentage 0..100"))? as f32)
        }
    };
    if method.is_none() && smoothness.is_none() {
        return Ok(());
    }
    let Fill::Gradient { stops, midpoints, interpolation, .. } = view else { return Err(bad(cmd, "not a gradient fill")) };
    let src = interpolation.get_or_insert_with(|| {
        let mut src = GradientInterpolation::new("classic", 0.0, stops.clone());
        src.midpoints = midpoints.clone();
        Box::new(src)
    });
    if let Some(m) = method {
        src.method = m.name().to_string();
    }
    if let Some(s) = smoothness {
        src.smoothness = s;
    }
    Ok(())
}
