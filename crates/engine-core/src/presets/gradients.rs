//! Window › Gradients: gradient presets in groups, the Gradient tool's current gradient and
//! Gradient Fill layers made from presets.
//!
//! A preset has colour stops (a fixed colour, or the live foreground/background colour, as in
//! Photoshop's "Foreground to Background") and transparency stops, both at `0..=1`. Midpoints are
//! centred in the editor. Imported GRD midpoints are retained for re-export. Built-in colours are our own.

use crate::presets::PresetsExt;
use crate::presets::presets_changed;
use photocraft_doc::effects::GradientInterpolation;
use photocraft_doc::{BlendMode, Color, DocId, Document, Effect, Fill, Gradient, Knockout, Layer, LayerContent, LayerId};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Group, Named, always, bad, edit_groups, find_item, group_index, req_str, str_param, unique_name};
use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

/// A stop colour: fixed, or the current foreground/background colour.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(rename_all = "camelCase")]
pub enum StopColor {
    Foreground,
    Background,
    Rgb([f32; 3]),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub struct GradientPreset {
    pub name: String,
    /// Folder path below the group or subgroup that holds the preset, outermost first: the deeper folders of an
    /// imported `.grd`, which the panel does not draw (it shows one level of subgroups) but an export writes again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folder: Vec<String>,
    /// Colour stops `(location 0..1, colour)`, sorted by location.
    pub stops: Vec<(f32, StopColor)>,
    /// Transparency stops `(location, opacity 0..1)`; empty = opaque.
    #[serde(default)]
    pub opacity: Vec<(f32, f32)>,
    /// Imported midpoint for each sorted colour stop. Missing values are centred.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub color_midpoints: Vec<f32>,
    /// Imported midpoint for each sorted opacity stop. Missing values are centred.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub opacity_midpoints: Vec<f32>,
}

impl Named for GradientPreset {
    fn name(&self) -> &str {
        &self.name
    }
    fn set_name(&mut self, n: String) {
        self.name = n;
    }
}

fn hex(s: &str) -> [f32; 3] {
    let s = s.trim_start_matches('#');
    let b = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).map_or(0.0, |v| v as f32 / 255.0);
    [b(0), b(2), b(4)]
}

fn hex_of(c: [f32; 3]) -> String {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", q(c[0]), q(c[1]), q(c[2]))
}

/// A foreground or background colour with its channels in 0..1. `tools.setColors` keeps what a
/// script gives, so `[255,0,0]` arrives as is: a gradient made from it ramped from far past red
/// to far past blue and clipped to a flat magenta band (#19543).
fn in_range(c: [f32; 4]) -> [f32; 4] {
    c.map(|v| v.clamp(0.0, 1.0))
}

fn lerp4(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

/// Piecewise-linear value of sorted `(t, v)` stops at `t` (clamped at the ends).
fn sample<V: Copy>(stops: &[(f32, V)], t: f32, mix: impl Fn(V, V, f32) -> V) -> Option<V> {
    let first = stops.first()?;
    if t <= first.0 {
        return Some(first.1);
    }
    // Sorted stops: bisect rather than rescan them for every generated position.
    let j = stops.partition_point(|s| s.0 < t);
    // j == 0 for a NaN position (no stop compares below it): the last stop, as a scan gave.
    if j >= stops.len() || j == 0 {
        return stops.last().map(|s| s.1);
    }
    let ((t0, a), (t1, b)) = (stops[j - 1], stops[j]);
    let u = if t1 > t0 { (t - t0) / (t1 - t0) } else { 1.0 };
    Some(mix(a, b, u))
}

impl GradientPreset {
    pub fn new(name: &str, colors: &[&str]) -> Self {
        let n = colors.len().max(2) - 1;
        GradientPreset {
            name: name.into(),
            folder: Vec::new(),
            stops: colors.iter().enumerate().map(|(i, c)| (i as f32 / n as f32, StopColor::Rgb(hex(c)))).collect(),
            opacity: Vec::new(),
            color_midpoints: Vec::new(),
            opacity_midpoints: Vec::new(),
        }
    }
    pub fn foreground_to_background() -> Self {
        GradientPreset {
            name: "Foreground to Background".into(),
            folder: Vec::new(),
            stops: vec![(0.0, StopColor::Foreground), (1.0, StopColor::Background)],
            opacity: Vec::new(),
            color_midpoints: Vec::new(),
            opacity_midpoints: Vec::new(),
        }
    }

    /// RGBA stops for painting: colour and transparency stops merged (see [`apply_opacity`]).
    pub fn resolve(&self, fg: [f32; 4], bg: [f32; 4]) -> Vec<(f32, [f32; 4])> {
        let (fg, bg) = (in_range(fg), in_range(bg));
        let rgb = |c: StopColor| match c {
            StopColor::Foreground => [fg[0], fg[1], fg[2], 1.0],
            StopColor::Background => [bg[0], bg[1], bg[2], 1.0],
            StopColor::Rgb(c) => [c[0], c[1], c[2], 1.0],
        };
        let mut cs: Vec<(f32, [f32; 4])> = self.stops.iter().map(|(t, c)| (t.clamp(0.0, 1.0), rgb(*c))).collect();
        cs.sort_by(|a, b| a.0.total_cmp(&b.0));
        if cs.is_empty() {
            cs = vec![(0.0, [fg[0], fg[1], fg[2], 1.0]), (1.0, [bg[0], bg[1], bg[2], 1.0])];
        }
        apply_opacity(cs, &self.opacity)
    }

    /// Colour stops (live colours resolved now, sorted, opaque) and opacity stops (sorted; empty
    /// when fully opaque) kept apart, as an editable Gradient Fill layer holds them.
    pub fn fill_stops(&self, fg: [f32; 4], bg: [f32; 4]) -> FillStops {
        let (fg, bg) = (in_range(fg), in_range(bg));
        let rgb = |c: StopColor| match c {
            StopColor::Foreground => Color::rgb(fg[0], fg[1], fg[2]),
            StopColor::Background => Color::rgb(bg[0], bg[1], bg[2]),
            StopColor::Rgb(c) => Color::rgb(c[0], c[1], c[2]),
        };
        let mut cs: Vec<(f32, Color)> = self.stops.iter().map(|(t, c)| (t.clamp(0.0, 1.0), rgb(*c))).collect();
        cs.sort_by(|a, b| a.0.total_cmp(&b.0));
        if cs.is_empty() {
            cs = vec![(0.0, rgb(StopColor::Foreground)), (1.0, rgb(StopColor::Background))];
        }
        let mut os: Vec<(f32, f32)> = self.opacity.iter().map(|(t, a)| (t.clamp(0.0, 1.0), a.clamp(0.0, 1.0))).collect();
        os.sort_by(|a, b| a.0.total_cmp(&b.0));
        if os.iter().all(|o| (o.1 - 1.0).abs() < 1e-6) {
            os.clear();
        }
        (cs, os)
    }

    /// Stops for a Gradient Fill layer / overlay (live colours resolved now, like Photoshop).
    pub fn doc_stops(&self, fg: [f32; 4], bg: [f32; 4]) -> Vec<(f32, Color)> {
        self.resolve(fg, bg).into_iter().map(|(t, c)| (t, Color::rgba(c[0], c[1], c[2], c[3]))).collect()
    }

    pub fn to_json(&self) -> Value {
        let stops: Vec<Value> = self
            .stops
            .iter()
            .map(|(t, c)| match c {
                StopColor::Foreground => json!([t, "foreground"]),
                StopColor::Background => json!([t, "background"]),
                StopColor::Rgb(c) => json!([t, hex_of(*c)]),
            })
            .collect();
        let opacity: Vec<Value> = self.opacity.iter().map(|(t, a)| json!([t, (a * 100.0).round()])).collect();
        json!({"name": self.name, "stops": stops, "transparency": opacity})
    }

    /// Parse `{"stops":[[t,"#hex"|"foreground"|"background"],…],"transparency":[[t,0..100],…]}`.
    pub fn from_params(name: &str, p: &Value, cmd: &str) -> Result<Self> {
        let arr = p.get("stops").and_then(Value::as_array).ok_or_else(|| bad(cmd, "missing `stops`"))?;
        let mut stops = Vec::new();
        for (i, s) in arr.iter().enumerate() {
            let (t, c) = match s {
                Value::Array(a) if a.len() == 2 => (a[0].as_f64().map(|v| v as f32), a[1].as_str()),
                Value::String(c) => (Some(if arr.len() > 1 { i as f32 / (arr.len() - 1) as f32 } else { 0.0 }), Some(c.as_str())),
                _ => (None, None),
            };
            let (Some(t), Some(c)) = (t, c) else { return Err(bad(cmd, "stops are [location, \"#rrggbb\"|\"foreground\"|\"background\"]")) };
            let c = match c {
                "foreground" => StopColor::Foreground,
                "background" => StopColor::Background,
                h if h.trim_start_matches('#').len() == 6 && h.trim_start_matches('#').chars().all(|c| c.is_ascii_hexdigit()) => StopColor::Rgb(hex(h)),
                o => return Err(bad(cmd, format!("bad stop colour `{o}`"))),
            };
            stops.push((t.clamp(0.0, 1.0), c));
        }
        if stops.len() < 2 {
            return Err(bad(cmd, "a gradient needs at least 2 colour stops"));
        }
        stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        GradientPreset { name: name.into(), folder: Vec::new(), stops, opacity: Vec::new(), color_midpoints: Vec::new(), opacity_midpoints: Vec::new() }
            .with_transparency(p, cmd)
    }

    /// This gradient with its transparency stops replaced by explicit `"transparency"` stops,
    /// when `p` has them (see [`transparency_param`]).
    pub fn with_transparency(mut self, p: &Value, cmd: &str) -> Result<Self> {
        if let Some(opacity) = transparency_param(p, cmd)? {
            self.opacity = opacity;
            self.opacity_midpoints.clear();
        }
        Ok(self)
    }
}

/// Sorted RGBA colour stops `cs` with transparency stops `(location, opacity 0..1)` multiplied
/// into their alpha. Where both vary, extra samples keep the product close to the reference app's
/// per-pixel interpolation.
pub fn apply_opacity(cs: Stops, opacity: &[(f32, f32)]) -> Stops {
    let mut os: Vec<(f32, f32)> = opacity.iter().map(|(t, a)| (t.clamp(0.0, 1.0), a.clamp(0.0, 1.0))).collect();
    os.sort_by(|a, b| a.0.total_cmp(&b.0));
    if os.is_empty() || os.iter().all(|o| (o.1 - 1.0).abs() < 1e-6) {
        return cs;
    }
    let mut ts: Vec<f32> = cs.iter().map(|s| s.0).chain(os.iter().map(|s| s.0)).chain([0.0, 1.0]).collect();
    ts.sort_by(f32::total_cmp);
    ts.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    let mut all = Vec::new();
    for w in ts.windows(2) {
        for k in 0..4 {
            all.push(w[0] + (w[1] - w[0]) * k as f32 / 4.0);
        }
    }
    all.push(1.0);
    all.into_iter()
        .map(|t| {
            let mut c = sample(&cs, t, lerp4).unwrap_or([0.0; 4]);
            c[3] *= sample(&os, t, |a, b, u| a + (b - a) * u).unwrap_or(1.0);
            (t, c)
        })
        .collect()
}

/// Explicit `"transparency":[[location 0..1, opacity 0..100], …]` as sorted `(location,
/// opacity 0..1)` stops (`[]` = opaque); `None` when `p` has none.
pub fn transparency_param(p: &Value, cmd: &str) -> Result<Option<Vec<(f32, f32)>>> {
    transparency_param_preserving(p, cmd, &[])
}

/// Keep existing opacity values when an edit sends their unchanged percentages back.
pub(crate) fn transparency_param_preserving(p: &Value, cmd: &str, existing: &[(f32, f32)]) -> Result<Option<Vec<(f32, f32)>>> {
    let Some(v) = p.get("transparency") else { return Ok(None) };
    let arr = v.as_array().ok_or_else(|| bad(cmd, "`transparency` is [[location, opacity %], …]"))?;
    if arr.len() > 1024 {
        return Err(bad(cmd, "too many opacity stops (max 1024)"));
    }
    let mut stops = Vec::with_capacity(arr.len());
    for s in arr {
        let pair = s.as_array().filter(|a| a.len() == 2).ok_or_else(|| bad(cmd, "an opacity stop is [location 0..1, opacity 0..100]"))?;
        let f = |i: usize| pair.get(i).and_then(Value::as_f64).map(|v| v as f32).filter(|v| v.is_finite());
        let (Some(t), Some(o)) = (f(0), f(1)) else { return Err(bad(cmd, "opacity stops are numbers")) };
        stops.push((t.clamp(0.0, 1.0), o));
    }
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (index, (location, opacity)) in stops.iter_mut().enumerate() {
        // Encoding as a percentage and dividing again can move a sampled value by one bit.
        *opacity = match existing.get(index) {
            Some((old_location, old_opacity)) if location == old_location && *opacity == old_opacity * 100.0 => *old_opacity,
            _ => (*opacity / 100.0).clamp(0.0, 1.0),
        };
    }
    Ok(Some(stops))
}

/// HSL → sRGB in 0..1. `h` is degrees (wrapped); `s` and `l` are 0..1.
fn hsl(h: f32, s: f32, l: f32) -> [f32; 3] {
    let h = ((h % 360.0) + 360.0) % 360.0 / 360.0;
    let (s, l) = (s.clamp(0.0, 1.0), l.clamp(0.0, 1.0));
    if s < 1e-6 {
        return [l, l, l];
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let t = |t: f32| {
        let t = if t < 0.0 {
            t + 1.0
        } else if t > 1.0 {
            t - 1.0
        } else {
            t
        };
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    [t(h + 1.0 / 3.0), t(h), t(h - 1.0 / 3.0)]
}

fn from_rgbs(name: String, colors: &[[f32; 3]]) -> GradientPreset {
    let n = colors.len().max(2) - 1;
    GradientPreset {
        name,
        folder: Vec::new(),
        stops: colors.iter().enumerate().map(|(i, c)| (i as f32 / n as f32, StopColor::Rgb(*c))).collect(),
        opacity: Vec::new(),
        color_midpoints: Vec::new(),
        opacity_midpoints: Vec::new(),
    }
}

/// One family's `count` presets. `seed` keeps the first few hand-authored (tests pin a few of
/// those colours); the rest fill the hue band with 2–5 stop ramps. Colours are our own.
fn family(prefix: &str, count: usize, hue0: f32, hue1: f32, seed: &[&[&str]]) -> Vec<GradientPreset> {
    let mut out: Vec<GradientPreset> = seed.iter().enumerate().map(|(i, c)| GradientPreset::new(&format!("{prefix}_{:02}", i + 1), c)).collect();
    for i in out.len()..count {
        let t = i as f32 / (count - 1).max(1) as f32;
        let h = hue0 + (hue1 - hue0) * t;
        let sat = 0.42 + 0.48 * (((i * 5) % 7) as f32 / 6.0);
        let stops = match i % 5 {
            0 => vec![hsl(h, sat, 0.22 + 0.2 * t), hsl(h + 8.0, sat * 0.85, 0.72 - 0.15 * t)],
            1 => vec![hsl(h - 6.0, sat, 0.18), hsl(h, sat * 0.9, 0.48), hsl(h + 10.0, sat * 0.7, 0.82)],
            2 => vec![hsl(h, sat * 0.95, 0.55), hsl(h + 12.0, sat * 0.55, 0.92)],
            3 => {
                vec![hsl(h - 10.0, sat, 0.15), hsl(h, sat, 0.38), hsl(h + 6.0, sat * 0.8, 0.62), hsl(h + 14.0, sat * 0.5, 0.88)]
            }
            _ => vec![
                hsl(h, sat, 0.12),
                hsl(h + 4.0, sat * 0.95, 0.32),
                hsl(h + 8.0, sat * 0.85, 0.52),
                hsl(h + 12.0, sat * 0.7, 0.72),
                hsl(h + 16.0, sat * 0.55, 0.90),
            ],
        };
        out.push(from_rgbs(format!("{prefix}_{:02}", i + 1), &stops));
    }
    debug_assert_eq!(out.len(), count);
    out
}

fn gray_family(count: usize, seed: &[&[&str]]) -> Vec<GradientPreset> {
    let mut out: Vec<GradientPreset> = seed.iter().enumerate().map(|(i, c)| GradientPreset::new(&format!("Gray_{:02}", i + 1), c)).collect();
    for i in out.len()..count {
        let a = (0.05 + 0.35 * ((i % 6) as f32 / 5.0)).clamp(0.0, 1.0);
        let b = (0.55 + 0.4 * (((i * 3) % 5) as f32 / 4.0)).clamp(0.0, 1.0);
        let stops = match i % 3 {
            0 => vec![[a, a, a], [b, b, b]],
            1 => vec![[a, a, a], [(a + b) * 0.5; 3], [b, b, b]],
            _ => vec![[b, b, b], [a, a, a], [b, b, b]],
        };
        out.push(from_rgbs(format!("Gray_{:02}", i + 1), &stops));
    }
    out
}

fn cloud_family(count: usize) -> Vec<GradientPreset> {
    (0..count)
        .map(|i| {
            let t = i as f32 / (count - 1).max(1) as f32;
            let stops = match i % 4 {
                0 => vec![hsl(205.0, 0.25 + 0.2 * t, 0.55), hsl(210.0, 0.15, 0.95)],
                1 => vec![hsl(200.0, 0.35, 0.40 + 0.1 * t), hsl(215.0, 0.2, 0.78), hsl(220.0, 0.1, 0.96)],
                2 => vec![hsl(195.0, 0.2, 0.70), hsl(205.0, 0.35, 0.55), hsl(215.0, 0.15, 0.92)],
                _ => vec![hsl(210.0, 0.4, 0.30 + 0.15 * t), hsl(200.0, 0.25, 0.65), hsl(190.0, 0.1, 0.88), hsl(220.0, 0.05, 0.98)],
            };
            from_rgbs(format!("Cloud_{:02}", i + 1), &stops)
        })
        .collect()
}

fn iridescent_family(count: usize) -> Vec<GradientPreset> {
    (0..count)
        .map(|i| {
            let shift = i as f32 * 17.0;
            let sat = 0.55 + 0.35 * ((i % 4) as f32 / 3.0);
            let light = 0.35 + 0.25 * (((i * 2) % 5) as f32 / 4.0);
            let stops = match i % 5 {
                0 => vec![hsl(shift, sat, light), hsl(shift + 60.0, sat, light + 0.2), hsl(shift + 140.0, sat * 0.9, light)],
                1 => vec![hsl(shift + 20.0, sat, 0.25), hsl(shift + 80.0, sat, 0.5), hsl(shift + 160.0, sat, 0.55), hsl(shift + 240.0, sat * 0.8, 0.4)],
                2 => vec![hsl(shift + 40.0, sat * 0.7, 0.7), hsl(shift + 120.0, sat, 0.45), hsl(shift + 200.0, sat * 0.8, 0.65)],
                3 => vec![
                    hsl(shift, sat, 0.2),
                    hsl(shift + 50.0, sat, 0.4),
                    hsl(shift + 100.0, sat, 0.55),
                    hsl(shift + 160.0, sat, 0.45),
                    hsl(shift + 220.0, sat * 0.7, 0.3),
                ],
                _ => vec![hsl(shift + 30.0, sat, 0.55), hsl(shift + 180.0, sat * 0.85, 0.4)],
            };
            from_rgbs(format!("Iridescent_{:02}", i + 1), &stops)
        })
        .collect()
}

fn pastels_family(count: usize) -> Vec<GradientPreset> {
    (0..count)
        .map(|i| {
            let h = 20.0 + i as f32 * 35.0;
            let stops = match i % 3 {
                0 => vec![hsl(h, 0.35, 0.82), hsl(h + 25.0, 0.3, 0.92)],
                1 => vec![hsl(h, 0.4, 0.75), hsl(h + 40.0, 0.35, 0.85), hsl(h + 70.0, 0.25, 0.93)],
                _ => vec![hsl(h + 10.0, 0.28, 0.88), hsl(h + 55.0, 0.32, 0.78), hsl(h + 100.0, 0.22, 0.94)],
            };
            from_rgbs(format!("Pastels_{:02}", i + 1), &stops)
        })
        .collect()
}

/// Built-in groups in the reference Gradients panel order and sizes (Basics, then hue folders,
/// Cloud, Iridescent, Pastels, Neutrals). Colours are our own — not taken from another product's
/// preset files.
pub fn builtin() -> Vec<Group<GradientPreset>> {
    let fg_transparent = GradientPreset {
        name: "Foreground to Transparent".into(),
        folder: Vec::new(),
        stops: vec![(0.0, StopColor::Foreground), (1.0, StopColor::Foreground)],
        opacity: vec![(0.0, 1.0), (1.0, 0.0)],
        color_midpoints: Vec::new(),
        opacity_midpoints: Vec::new(),
    };
    vec![
        Group::new("Basics", vec![GradientPreset::foreground_to_background(), fg_transparent, GradientPreset::new("Black, White", &["#000000", "#ffffff"])]),
        Group::new(
            "Blues",
            family(
                "Blue",
                32,
                195.0,
                250.0,
                &[
                    &["#0b3d91", "#4fa3e0"],
                    &["#1c2a5a", "#3f6fd8", "#a8d4ff"],
                    &["#00b4d8", "#03045e"],
                    &["#5ec8f2", "#e6f6ff"],
                    &["#253b80", "#20b2aa"],
                    &["#89c2ff", "#1d4ed8", "#0a1a40"],
                ],
            ),
        ),
        Group::new(
            "Purples",
            family(
                "Purple",
                23,
                265.0,
                310.0,
                &[
                    &["#3c096c", "#c77dff"],
                    &["#5a189a", "#e0aaff"],
                    &["#240046", "#7b2cbf", "#f3d9ff"],
                    &["#9d4edd", "#4361ee"],
                    &["#6a0572", "#ab83a1"],
                    &["#2d0b59", "#ff6fd8"],
                ],
            ),
        ),
        Group::new(
            "Pinks",
            family(
                "Pink",
                17,
                320.0,
                350.0,
                &[
                    &["#ff4d8d", "#ffd1e1"],
                    &["#c9184a", "#ff8fab"],
                    &["#ff70a6", "#ffd670"],
                    &["#8e2c5a", "#f7a1c4", "#fff0f5"],
                    &["#ff5fa2", "#a855f7"],
                    &["#ffc2d6", "#ff2e63"],
                ],
            ),
        ),
        Group::new(
            "Reds",
            family(
                "Red",
                7,
                0.0,
                18.0,
                &[
                    &["#7f0000", "#ff3b30"],
                    &["#d00000", "#ffba08"],
                    &["#370617", "#9d0208", "#f48c06"],
                    &["#e5383b", "#f5f3f4"],
                    &["#a4161a", "#0b090a"],
                    &["#ff595e", "#ffca3a"],
                ],
            ),
        ),
        Group::new(
            "Oranges",
            family(
                "Orange",
                13,
                20.0,
                42.0,
                &[
                    &["#ff6d00", "#ffd60a"],
                    &["#e85d04", "#ffba08"],
                    &["#9c3d0b", "#ff9e40", "#fff1d6"],
                    &["#ff7b00", "#ff0054"],
                    &["#fb8500", "#023047"],
                    &["#ffb703", "#fb5607"],
                ],
            ),
        ),
        Group::new(
            "Greens",
            family(
                "Green",
                31,
                95.0,
                160.0,
                &[
                    &["#004b23", "#70e000"],
                    &["#2d6a4f", "#b7e4c7"],
                    &["#1b4332", "#40916c", "#d8f3dc"],
                    &["#38b000", "#ccff33"],
                    &["#0b6e4f", "#08a0a8"],
                    &["#606c38", "#dda15e"],
                ],
            ),
        ),
        Group::new(
            "Grays",
            gray_family(
                14,
                &[
                    &["#212529", "#f8f9fa"],
                    &["#495057", "#dee2e6"],
                    &["#000000", "#6c757d", "#ffffff"],
                    &["#343a40", "#adb5bd", "#343a40"],
                    &["#8d99ae", "#2b2d42"],
                    &["#e9ecef", "#ced4da", "#868e96"],
                ],
            ),
        ),
        Group::new("Cloud", cloud_family(8)),
        Group::new("Iridescent", iridescent_family(22)),
        Group::new("Pastels", pastels_family(9)),
        Group::new(
            "Neutrals",
            vec![
                GradientPreset::new("Off white_01", &["#f7f4ef", "#e8e2d6"]),
                GradientPreset::new("Off white_02", &["#f2efe8", "#d9d2c5", "#faf8f4"]),
                GradientPreset::new("Sand_01", &["#c4a882", "#e8d5b7"]),
                GradientPreset::new("Sand_02", &["#a89070", "#d4c4a8", "#f0e6d2"]),
            ],
        ),
    ]
}

/// The Legacy Gradients group (#17550): older-style gradients in eleven subgroups, in the measured order and
/// sizes. Colours and names are our own work in the themes the subgroup names describe; nothing is taken from
/// another product's preset files. Noise Samples are Solid ramps until Noise gradients exist.
pub fn legacy() -> Group<GradientPreset> {
    fn sub(name: &str, items: Vec<GradientPreset>) -> Group<GradientPreset> {
        Group::new(name, items)
    }
    fn ramp(name: &str, colors: &[&str]) -> GradientPreset {
        GradientPreset::new(name, colors)
    }
    fn spectrum(name: &str, sat: f32, light: f32, hues: &[f32]) -> GradientPreset {
        from_rgbs(name.into(), &hues.iter().map(|&h| hsl(h, sat, light)).collect::<Vec<_>>())
    }
    let fg_transparent = GradientPreset {
        name: "Foreground to Transparent".into(),
        stops: vec![(0.0, StopColor::Foreground), (1.0, StopColor::Foreground)],
        opacity: vec![(0.0, 1.0), (1.0, 0.0)],
        folder: Vec::new(),
        color_midpoints: Vec::new(),
        opacity_midpoints: Vec::new(),
    };
    let legacy_default = {
        let mut items = vec![
            GradientPreset::foreground_to_background(),
            fg_transparent,
            ramp("Black, White", &["#000000", "#ffffff"]),
            ramp("Spectrum", &["#ff0000", "#ff8000", "#ffff00", "#00c853", "#2962ff", "#8e24aa"]),
            ramp("Chrome", &["#5a5a5a", "#d9d9d9", "#8a8a8a", "#f2f2f2", "#6e6e6e"]),
            ramp("Copper", &["#4a2110", "#b87333", "#e8a06a", "#f7d9b8", "#8c4a26"]),
            ramp("Neutral Density", &["#101010", "#3d3d3d", "#6e6e6e", "#a3a3a3", "#d9d9d9"]),
            GradientPreset {
                name: "Transparent Rainbow".into(),
                stops: vec![
                    (0.0, StopColor::Rgb(hex("#ff0000"))),
                    (0.25, StopColor::Rgb(hex("#ffff00"))),
                    (0.5, StopColor::Rgb(hex("#00c853"))),
                    (0.75, StopColor::Rgb(hex("#2962ff"))),
                    (1.0, StopColor::Rgb(hex("#8e24aa"))),
                ],
                opacity: vec![(0.0, 0.0), (0.5, 1.0), (1.0, 0.0)],
                folder: Vec::new(),
                color_midpoints: Vec::new(),
                opacity_midpoints: Vec::new(),
            },
            GradientPreset {
                name: "Transparent Stripes".into(),
                stops: vec![(0.0, StopColor::Rgb(hex("#263238"))), (1.0, StopColor::Rgb(hex("#90a4ae")))],
                opacity: vec![(0.0, 1.0), (0.25, 0.0), (0.5, 1.0), (0.75, 0.0), (1.0, 1.0)],
                folder: Vec::new(),
                color_midpoints: Vec::new(),
                opacity_midpoints: Vec::new(),
            },
        ];
        for (name, colors) in [
            ("Blue to Teal", &["#0d47a1", "#26a69a"][..]),
            ("Magenta to Orange", &["#ad1457", "#fb8c00"][..]),
            ("Forest", &["#1b5e20", "#9ccc65"][..]),
            ("Sunset", &["#e65100", "#fbc02d", "#fff59d"][..]),
            ("Plum", &["#4a148c", "#ba68c8"][..]),
            ("Slate", &["#263238", "#78909c"][..]),
            ("Rose", &["#880e4f", "#f48fb1"][..]),
        ] {
            items.push(ramp(name, colors));
        }
        items
    };
    let toning: Vec<GradientPreset> = (0..38)
        .map(|i| {
            let t = i as f32 / 37.0;
            let hue = 18.0 + 30.0 * t;
            let sat = 0.25 + 0.35 * (((i * 7) % 5) as f32 / 4.0);
            let stops = match i % 4 {
                0 => vec![hsl(hue, sat, 0.14), hsl(hue + 6.0, sat * 0.8, 0.45), hsl(hue + 10.0, sat * 0.5, 0.78)],
                1 => vec![hsl(hue, sat * 0.6, 0.85), hsl(hue + 4.0, sat, 0.5), hsl(hue + 8.0, sat * 1.1, 0.2)],
                2 => vec![hsl(hue - 4.0, sat, 0.25), hsl(hue + 2.0, sat * 0.7, 0.62)],
                _ => vec![hsl(hue, sat * 0.5, 0.92), hsl(hue + 6.0, sat, 0.55), hsl(hue + 12.0, sat * 0.8, 0.3), hsl(hue + 16.0, sat * 0.6, 0.12)],
            };
            from_rgbs(format!("Toning_{:02}", i + 1), &stops)
        })
        .collect();
    let noise: Vec<GradientPreset> = (0..11)
        .map(|i| {
            // Solid fallback (#17550): jittered multi-stop ramps until Noise gradients exist.
            let hue = (i as f32 * 47.0) % 360.0;
            let stops: Vec<[f32; 3]> = (0..6)
                .map(|k| {
                    let jitter = (((i * 31 + k * 57) % 10) as f32) / 10.0;
                    hsl(hue + 24.0 * k as f32, 0.3 + 0.4 * jitter, 0.15 + 0.7 * (((i * 13 + k * 29) % 10) as f32 / 9.0))
                })
                .collect();
            from_rgbs(format!("Noise_{:02}", i + 1), &stops)
        })
        .collect();
    let simple: Vec<GradientPreset> = (0..14)
        .map(|i| {
            let h = i as f32 * 26.0;
            from_rgbs(format!("Simple_{:02}", i + 1), &[hsl(h, 0.65, 0.3), hsl(h + 40.0, 0.55, 0.68)])
        })
        .collect();
    let mut group = Group::new("Legacy Gradients", Vec::new());
    group.subgroups = vec![
        sub("Legacy Default Gradients", legacy_default),
        sub(
            "Color Harmonies 1",
            family("Harmony", 16, 350.0, 710.0, &[&["#7a1f1f", "#e0a458"], &["#1f3a5f", "#4fa3e0"], &["#14532d", "#86c98a"], &["#4a1f5f", "#c77dff"]]),
        ),
        sub(
            "Color Harmonies 2",
            family("Harmony", 13, 180.0, 540.0, &[&["#0b3d5c", "#38b6a5"], &["#5c1f1f", "#e08a4f"], &["#2d2a5f", "#7d8ae0"], &["#5f431f", "#e0c34f"]]),
        ),
        sub(
            "Metals",
            vec![
                ramp("Gold", &["#4d3200", "#b8860b", "#f2d06b", "#fff3b0", "#8a5a00"]),
                ramp("Copper", &["#3d1c0a", "#b87333", "#e8a06a", "#f7d9b8", "#7a3c1e"]),
                ramp("Silver", &["#3a3a3a", "#9a9a9a", "#e8e8e8", "#ffffff", "#6e6e6e"]),
                ramp("Chrome", &["#2e3440", "#8a94a6", "#e8edf2", "#ffffff", "#59616e"]),
                ramp("Bronze", &["#33200d", "#8c5a2b", "#c98d4b", "#eed3a8", "#5e3c1a"]),
            ],
        ),
        sub(
            "Neutral Density",
            gray_family(16, &[&["#0a0a0a", "#2e2e2e", "#555555", "#808080", "#b0b0b0", "#d9d9d9", "#f5f5f5"]])
                .into_iter()
                .map(|mut p| {
                    p.name = p.name.replace("Gray", "Neutral Density");
                    p
                })
                .collect(),
        ),
        sub("Noise Samples", noise),
        sub("Pastels", pastels_family(8)),
        sub("Photographic Toning", toning),
        sub("Simple", simple),
        sub(
            "Special Effects",
            vec![
                ramp("Electric", &["#0033cc", "#00cfff", "#7CFC00", "#d4ff00"]),
                ramp("Solar Flare", &["#4a0e00", "#e65100", "#ff9800", "#ffd54f", "#fff8e1"]),
                ramp("Deep Sea", &["#001219", "#005f73", "#0a9396", "#94d2bd", "#e9d8a6"]),
                ramp("Ultraviolet", &["#10002b", "#3c096c", "#7b2cbf", "#c77dff", "#e0aaff"]),
                ramp("Aurora", &["#051923", "#0b3d5c", "#00f5d4", "#00bbf9", "#9b5de5"]),
            ],
        ),
        sub(
            "Spectrums",
            vec![
                spectrum("Spectrum", 0.95, 0.5, &[0.0, 60.0, 120.0, 180.0, 240.0, 300.0]),
                spectrum("Warm Spectrum", 0.9, 0.55, &[345.0, 15.0, 45.0, 75.0, 105.0]),
                spectrum("Cool Spectrum", 0.85, 0.5, &[160.0, 200.0, 240.0, 280.0, 320.0]),
                spectrum("Pastel Spectrum", 0.45, 0.78, &[0.0, 60.0, 120.0, 180.0, 240.0, 300.0]),
            ],
        ),
    ];
    debug_assert_eq!(group.subgroups.iter().map(|g| g.items.len()).collect::<Vec<_>>(), vec![16, 16, 13, 5, 16, 11, 8, 38, 14, 5, 4]);
    group
}

fn append_legacy(s: &mut Session, _: &Value) -> Result<Value> {
    s.presets_mut().gradients.push(legacy());
    presets_changed(s);
    Ok(
        json!({"group": "Legacy Gradients", "groups": s.presets().gradients.len(), "presets": s.presets().gradients.iter().map(Group::item_count).sum::<usize>()}),
    )
}

// ------------------------------------------------------------------ commands

/// RGBA stops `(location, colour)` ready to paint.
pub type Stops = Vec<(f32, [f32; 4])>;

/// Colour stops and opacity stops of a Gradient Fill layer.
pub type FillStops = (Vec<(f32, Color)>, Vec<(f32, f32)>);

const CMD_SELECT: &str = "gradient.presets.select";

/// The Gradient tool's current gradient, as a one-stop edit target (`gradient.presets.stop`).
pub const STOP: &str = "gradient.presets.stop";

/// Gradient for the Gradient tool: `"gradient": preset name`, else explicit `"stops"`, else the
/// current gradient (Gradients panel selection); explicit `"transparency"` stops replace its
/// own. `None` when the caller gave `colors` (the legacy evenly spaced form `paint.gradient`
/// handles itself). Colour and opacity stops are kept apart: [`apply_opacity`] merges them.
pub fn tool_fill_stops(s: &Session, p: &Value) -> Result<Option<FillStops>> {
    Ok(tool_preset(s, p)?.map(|g| g.fill_stops(s.tools.foreground, s.tools.background)))
}

/// Which of [`tool_fill_stops`]' colour stops, in their order, are the live foreground (`Some(0)`) or
/// background (`Some(1)`), whose picked inks a CMYK document keeps (#28532); `None` for a fixed colour.
pub fn tool_stop_roles(s: &Session, p: &Value) -> Result<Vec<Option<usize>>> {
    if let Some(colors) = p.get("colors").and_then(Value::as_array).filter(|a| !a.is_empty()) {
        return Ok(vec![None; colors.len()]);
    }
    let mut stops = tool_preset(s, p)?.map(|g| g.stops).unwrap_or_default();
    if stops.is_empty() {
        return Ok(vec![Some(0), Some(1)]);
    }
    stops.sort_by(|a, b| a.0.clamp(0.0, 1.0).total_cmp(&b.0.clamp(0.0, 1.0)));
    let role = |c: StopColor| match c {
        StopColor::Foreground => Some(0),
        StopColor::Background => Some(1),
        StopColor::Rgb(_) => None,
    };
    Ok(stops.into_iter().map(|(_, c)| role(c)).collect())
}

fn tool_preset(s: &Session, p: &Value) -> Result<Option<GradientPreset>> {
    const CMD: &str = "paint.gradient";
    if p.get("colors").and_then(Value::as_array).is_some_and(|a| !a.is_empty()) {
        return Ok(None);
    }
    Ok(Some(if let Some(name) = str_param(p, "gradient") {
        let preset = find_item(&s.presets().gradients, name, None).ok_or_else(|| bad(CMD, format!("no gradient preset \"{name}\"")))?;
        preset.clone().with_transparency(p, CMD)?
    } else if p.get("stops").is_some() {
        GradientPreset::from_params("Custom", p, CMD)?
    } else {
        s.presets().gradient.clone().with_transparency(p, CMD)?
    }))
}

/// The preset named by `"preset"` (else the current gradient), or explicit `"stops"`.
fn preset_param(s: &Session, p: &Value, cmd: &str) -> Result<GradientPreset> {
    if let Some(name) = str_param(p, "preset") {
        let preset = super::find_param_loc(&s.presets().gradients, name, p)
            .map(|loc| loc.item(&s.presets().gradients))
            .ok_or_else(|| bad(cmd, format!("no gradient preset \"{name}\" (see gradient.presets.list)")))?;
        return Ok(preset.clone());
    }
    if p.get("stops").is_some() {
        return GradientPreset::from_params(str_param(p, "name").unwrap_or("Custom"), p, cmd);
    }
    Ok(s.presets().gradient.clone())
}

fn list(s: &mut Session, _: &Value) -> Result<Value> {
    fn group_json(g: &Group<GradientPreset>) -> Value {
        json!({
            "name": g.name,
            "presets": g.items.iter().map(GradientPreset::to_json).collect::<Vec<_>>(),
            "subgroups": g.subgroups.iter().map(|sg| json!({"name": sg.name, "presets": sg.items.iter().map(GradientPreset::to_json).collect::<Vec<_>>()})).collect::<Vec<_>>(),
        })
    }
    let groups: Vec<Value> = s.presets().gradients.iter().map(group_json).collect();
    Ok(json!({"groups": groups, "current": s.presets().gradient.to_json()}))
}

/// What a click on a gradient preset does to the active layer (#17722).
enum Click {
    /// Only the Gradient tool's gradient changes.
    ToolOnly,
    /// A new clipped Gradient Fill layer above the active pixel layer or group.
    NewFill(photocraft_doc::LayerId),
    /// The active Gradient Fill layer takes the gradient.
    Replace(photocraft_doc::LayerId),
}

/// The click's effect by the active layer. A Background, shape, type or fully locked layer takes
/// nothing; an adjustment, smart object or other fill keeps the tool-only behaviour.
fn click_target(s: &Session) -> Click {
    let Some(d) = s.active() else { return Click::ToolOnly };
    let Some(id) = d.active_layer else { return Click::ToolOnly };
    let Some(layer) = d.doc.layer(id) else { return Click::ToolOnly };
    if d.doc.is_background(id) || d.doc.effective_locks(id).all {
        return Click::ToolOnly;
    }
    match &layer.content {
        LayerContent::Raster(_) | LayerContent::Group(_) => Click::NewFill(id),
        LayerContent::Fill(Fill::Gradient { .. }) => Click::Replace(id),
        _ => Click::ToolOnly,
    }
}

/// Whether the active document's format is one the click was specified for (#17722): not 32-bit,
/// Lab or Indexed. Those keep the behaviour from before (see [`select_unmeasured`]).
fn click_measured(s: &Session) -> bool {
    use photocraft_doc::{ColorMode, SampleType};
    s.active().is_none_or(|d| d.doc.depth != SampleType::F32 && !matches!(d.doc.mode, ColorMode::Lab | ColorMode::Indexed))
}

fn active_gradient_fill(s: &Session) -> Option<photocraft_doc::LayerId> {
    let d = s.active()?;
    let id = d.active_layer?;
    matches!(d.doc.layer(id)?.content, LayerContent::Fill(Fill::Gradient { .. })).then_some(id)
}

/// A preset applied to a Gradient Fill obeys its pixel lock before the tool preset can change.
/// Lock All keeps the existing tool-only behaviour; `applyToLayer: false` never checks the layer.
fn gradient_fill_target(s: &Session, apply: bool) -> Result<Option<photocraft_doc::LayerId>> {
    if !apply {
        return Ok(None);
    }
    let Some(id) = active_gradient_fill(s) else { return Ok(None) };
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    if doc.effective_locks(id).all {
        return Ok(None);
    }
    crate::commands::check_pixels_unlocked(doc, id)?;
    Ok(Some(id))
}

fn active_shape(s: &Session) -> Option<photocraft_doc::LayerId> {
    let d = s.active()?;
    let id = d.active_layer?;
    matches!(d.doc.layer(id)?.content, LayerContent::Shape(_)).then_some(id)
}

/// A click in a document format the issue did not measure: as before, a selected shape takes the
/// gradient, a selected Gradient Fill layer is changed, and any other layer leaves only the tool.
fn select_unmeasured(s: &mut Session, g: GradientPreset, row: Option<Row>, apply: bool, gradient_fill: Option<photocraft_doc::LayerId>) -> Result<Value> {
    let shape = active_shape(s).filter(|_| apply);
    // A locked shape refuses before anything changes, the Gradient tool's gradient included.
    if let (Some(id), Some(d)) = (shape, s.active()) {
        let locks = d.doc.effective_locks(id);
        if locks.all || locks.pixels {
            return Err(bad(CMD_SELECT, "the selected shape layer is locked"));
        }
    }
    s.presets_mut().gradient = g.clone();
    note_tool_row(s, &g, row.clone());
    presets_changed(s);
    let mut out = json!({"current": g.to_json()});
    // A gradient fill keeps its angle, style, scale and reverse (#5568).
    if let Some(id) = shape {
        apply_shape_preset(s, id, &g, "Edit Shape")?;
        out["layer"] = json!(id.0);
        return Ok(out);
    }
    if apply && let Some(id) = gradient_fill {
        let (stops_new, opacity_new) = g.fill_stops(s.tools.foreground, s.tools.background);
        let stops_new = crate::gradient_fill_cmds::DocTones::of(s).stops(stops_new);
        s.edit("Change Gradient Fill", |doc, _| {
            let mode = doc.mode;
            if let Some(l) = doc.layer_mut(id)
                && let LayerContent::Fill(Fill::Gradient { stops, opacity_stops, midpoints, interpolation, .. }) = &mut l.content
            {
                *stops = stops_new.into_iter().map(|(t, c)| (t, c.in_mode(mode))).collect();
                *opacity_stops = opacity_new;
                midpoints.clear();
                // A preset replaces the gradient, Photoshop's interpolation with it (#13557).
                *interpolation = None;
            }
            Ok(())
        })?;
        note_given(s, id, &g, row);
        out["layer"] = json!(id.0);
    }
    Ok(out)
}

fn select(s: &mut Session, p: &Value) -> Result<Value> {
    let g = preset_param(s, p, CMD_SELECT)?;
    let row = preset_row(s, p);
    let apply = p.get("applyToLayer").and_then(Value::as_bool).unwrap_or(true);
    let gradient_fill = gradient_fill_target(s, apply)?;
    if !click_measured(s) {
        return select_unmeasured(s, g, row, apply, gradient_fill);
    }
    let click = if apply { click_target(s) } else { Click::ToolOnly };
    s.presets_mut().gradient = g.clone();
    note_tool_row(s, &g, row.clone());
    presets_changed(s);
    let mut out = json!({"current": g.to_json()});
    let (stops_new, opacity_new) = g.fill_stops(s.tools.foreground, s.tools.background);
    let stops_new = crate::gradient_fill_cmds::DocTones::of(s).stops(stops_new);
    match click {
        Click::ToolOnly => {}
        // A click with a pixel layer or group active adds a clipped Gradient Fill layer above it.
        Click::NewFill(anchor) => {
            let default_mask = crate::commands::layer_panel_option(s, "useDefaultMasksOnFillLayers", true);
            let id = s.edit("New Gradient Fill Layer", |doc, active| {
                let fill = Fill::Gradient {
                    aspect_ratio: 1.0,
                    stops: stops_new,
                    angle: 90.0,
                    scale: 1.0,
                    style: photocraft_doc::GradientStyle::Linear,
                    reverse: false,
                    opacity_stops: opacity_new,
                    midpoints: Vec::new(),
                    offset: (0.0, 0.0),
                    dither: true,
                    align: false,
                    interpolation: None,
                };
                let fill = crate::gradient_fill_cmds::default_method_in_mode(fill, doc);
                let mut layer = Layer::new(doc.next_layer_name("Gradient Fill"), LayerContent::Fill(fill));
                layer.clipped = true;
                crate::commands::mask_new_layer(doc, &mut layer, &json!({}), CMD_SELECT, default_mask)?;
                let id = crate::layer_place::insert_new(doc, Some(anchor), layer, crate::layer_place::Place::Above);
                *active = Some(id);
                Ok(id)
            })?;
            note_given(s, id, &g, row);
            out["layer"] = json!(id.0);
        }
        // A click with a Gradient Fill layer active changes that layer.
        Click::Replace(id) => {
            s.edit("Change gradient preset", |doc, _| {
                let mode = doc.mode;
                if let Some(l) = doc.layer_mut(id)
                    && let LayerContent::Fill(Fill::Gradient { stops, opacity_stops, midpoints, interpolation, .. }) = &mut l.content
                {
                    *stops = stops_new.into_iter().map(|(t, c)| (t, c.in_mode(mode))).collect();
                    *opacity_stops = opacity_new;
                    midpoints.clear();
                    // A preset replaces the gradient, Photoshop's interpolation with it (#13557).
                    *interpolation = None;
                }
                Ok(())
            })?;
            note_given(s, id, &g, row);
            out["layer"] = json!(id.0);
        }
    }
    Ok(out)
}

fn apply_shape_preset(s: &mut Session, id: LayerId, preset: &GradientPreset, history: &str) -> Result<()> {
    let (stops, opacity) = preset.fill_stops(s.tools.foreground, s.tools.background);
    crate::vector_cmds::with_shape(s, id, history, |shape, _| {
        let (angle, scale, style, reverse, ratio) = match &shape.fill {
            Some(Fill::Gradient { angle, scale, style, reverse, aspect_ratio, .. }) => (*angle, *scale, *style, *reverse, *aspect_ratio),
            _ => (90.0, 1.0, photocraft_doc::GradientStyle::Linear, false, 1.0),
        };
        let mut fill = Fill::gradient(stops, angle, scale, style, reverse);
        if let Fill::Gradient { opacity_stops, aspect_ratio, .. } = &mut fill {
            *opacity_stops = opacity;
            *aspect_ratio = ratio;
        }
        shape.fill = Some(fill);
        Ok(())
    })
}

fn replace_gradient_fill_preset(s: &mut Session, id: LayerId, preset: &GradientPreset, history: &str, row: Option<Row>) -> Result<()> {
    let (stops_new, opacity_new) = preset.fill_stops(s.tools.foreground, s.tools.background);
    let stops_new = crate::gradient_fill_cmds::DocTones::of(s).stops(stops_new);
    s.edit(history, |doc, _| {
        let mode = doc.mode;
        if let Some(layer) = doc.layer_mut(id)
            && let LayerContent::Fill(Fill::Gradient { stops, opacity_stops, midpoints, interpolation, .. }) = &mut layer.content
        {
            *stops = stops_new.into_iter().map(|(t, c)| (t, c.in_mode(mode))).collect();
            *opacity_stops = opacity_new;
            midpoints.clear();
            *interpolation = None;
        }
        Ok(())
    })?;
    note_given(s, id, preset, row);
    Ok(())
}

/// Which preset each Gradient Fill layer got, and at which history state. Presets can resolve to the same stops
/// ("Foreground to Background" and "Black, White" with the default colours) and a layer keeps the colours it was made
/// with, so its stops alone do not say which preset it has.
#[derive(Default)]
pub(crate) struct GivenPresets(Vec<GivenPreset>);

impl GivenPresets {
    /// A closed document's id can come back with the next open of its file.
    pub(crate) fn forget_doc(&mut self, doc: DocId) {
        self.0.retain(|given| given.doc != doc);
    }
}

struct GivenPreset {
    doc: DocId,
    layer: LayerId,
    /// The id of the history state the layer got the preset in, so an undo brings back the one before.
    state: u64,
    /// The preset the layer got; `None` for a note that says it is not known any more: a state that replaced the whole
    /// document (a snapshot, Revert) holds layers whose presets the earlier notes cannot tell.
    preset: Option<GradientPreset>,
    /// Its row in the library when known: tells equal presets in two groups apart.
    row: Option<Row>,
    /// The stops as the layer got them.
    stops: FillStops,
}

/// The most entries [`GivenPresets`] keeps; the oldest go first.
const MAX_GIVEN: usize = 1024;

/// The stops the gradient editor shows for a Gradient Fill layer, all-opaque transparency left out as in
/// [`GradientPreset::fill_stops`].
fn held_stops(doc: &Document, id: LayerId) -> Option<FillStops> {
    let LayerContent::Fill(fill) = &doc.layer(id)?.content else { return None };
    let Fill::Gradient { stops, mut opacity_stops, .. } = crate::gradient_fill_cmds::source_view(fill) else { return None };
    if opacity_stops.iter().all(|o| (o.1 - 1.0).abs() < 1e-6) {
        opacity_stops.clear();
    }
    Some((stops, opacity_stops))
}

/// Notes that the edit just made gave Gradient Fill layer `id` this preset.
pub(crate) fn note_given(s: &mut Session, id: LayerId, preset: &GradientPreset, row: Option<Row>) {
    let Some(d) = s.active() else { return };
    let Some(stops) = held_stops(&d.doc, id) else { return };
    let given = GivenPreset { doc: d.doc.id, layer: id, state: d.history.current_id(), preset: Some(preset.clone()), row, stops };
    push_given(s, given);
}

fn push_given(s: &mut Session, given: GivenPreset) {
    let list = &mut s.slot_or_default_mut::<GivenPresets>().0;
    if list.len() >= MAX_GIVEN {
        list.remove(0);
    }
    list.push(given);
}

/// Notes that the edit just made gave Gradient Fill layer `id` the preset `p` names (`preset`, with `group` or
/// `presetPath`), for an edit that set the preset's stops through another command (the task bar's picker). A call
/// without `preset` or `stops`, or one that names no preset, notes nothing.
pub(crate) fn note_given_by_params(s: &mut Session, id: LayerId, p: &Value) {
    if p.get("stops").is_none() {
        return;
    }
    let groups = &s.presets().gradients;
    let Some(target) = str_param(p, "preset").and_then(|name| super::find_param_loc(groups, name, p)).map(|loc| loc.item(groups)) else { return };
    let (preset, row) = (target.clone(), row_of(groups, target));
    note_given(s, id, &preset, row);
}

/// Notes that the edit just made replaced the whole active document (a snapshot, Revert): its Gradient Fill layers hold
/// what that document had, which no earlier note describes. Each layer's preset is not known until a step or a click gives
/// it one, and the step then finds it by its stops; an undo brings back the notes of the state before.
pub(crate) fn note_document_replaced(s: &mut Session) {
    let Some(d) = s.active() else { return };
    let (doc, state) = (d.doc.id, d.history.current_id());
    let notes: Vec<GivenPreset> = d
        .doc
        .walk()
        .into_iter()
        .filter_map(|(.., layer)| held_stops(&d.doc, layer.id).map(|stops| GivenPreset { doc, layer: layer.id, state, preset: None, row: None, stops }))
        .collect();
    notes.into_iter().for_each(|given| push_given(s, given));
}

/// The history states of document `doc`'s notes, for [`carry_given`].
pub(crate) fn given_states(s: &Session, doc: DocId) -> Vec<u64> {
    s.slot_or_default::<GivenPresets>().0.iter().filter(|given| given.doc == doc).map(|given| given.state).collect()
}

/// Moves the notes of document `doc` made at the history states `from` to the state `to`: an Action's steps fold into
/// one state, which then holds what they gave their layers.
pub(crate) fn carry_given(s: &mut Session, doc: DocId, from: &[u64], to: u64) {
    for given in s.slot_or_default_mut::<GivenPresets>().0.iter_mut().filter(|given| given.doc == doc && from.contains(&given.state)) {
        given.state = to;
    }
}

/// The preset layer `id` got last on the way to the current history state, while it still has those stops. A note
/// counts while the current state was made from its state (`History::derives_from`), whether or not History still
/// holds that state: the layer keeps what it got when History trims the state. A state an undo left behind does not
/// count after a new step discarded it, or moved it before the new step in non-linear history. A note that says the
/// preset is not known ([`note_document_replaced`]) is the newest one then, and gives none.
fn given_preset<'a>(s: &'a Session, id: LayerId, held: &FillStops) -> Option<(&'a GradientPreset, Option<&'a Row>)> {
    let d = s.active()?;
    let given = s.slot_or_default::<GivenPresets>().0.iter().rev().find(|g| (g.doc, g.layer) == (d.doc.id, id) && d.history.derives_from(g.state))?;
    same_ramp(&given.stops, held).then_some(())?;
    Some((given.preset.as_ref()?, given.row.as_ref()))
}

/// Whether two gradients have the same stops, within the rounding of a saved file.
fn same_ramp(a: &FillStops, b: &FillStops) -> bool {
    let near = |x: f32, y: f32| (x - y).abs() < 2e-3;
    a.0.len() == b.0.len()
        && a.1.len() == b.1.len()
        && a.0
            .iter()
            .zip(&b.0)
            .all(|((t, c), (u, d))| near(*t, *u) && c.mode == d.mode && near(c.alpha, d.alpha) && c.c.iter().zip(&d.c).all(|(x, y)| near(*x, *y)))
        && a.1.iter().zip(&b.1).all(|((t, x), (u, y))| near(*t, *u) && near(*x, *y))
}

/// The presets of `group` and its subgroups in the Gradients panel's row order: the subgroups first, then the group's
/// own presets under the folders of their paths (the panel sorts them by path, keeping the file order within one).
fn panel_order(group: &Group<GradientPreset>) -> Vec<&GradientPreset> {
    let mut out: Vec<&GradientPreset> = group.subgroups.iter().flat_map(panel_order).collect();
    let mut own: Vec<&GradientPreset> = group.items.iter().collect();
    own.sort_by(|a, b| a.folder.cmp(&b.folder));
    out.extend(own);
    out
}

/// The names of `group`'s presets in [`panel_order`], for tests.
#[cfg(test)]
pub(crate) fn panel_names(group: &Group<GradientPreset>) -> Vec<String> {
    panel_order(group).into_iter().map(|g| g.name.clone()).collect()
}

/// Every preset of `groups` as the Gradients panel draws them: its top-level folders in `first` (library positions,
/// the panel's folder order the user dragged them into) then the others in library order, as the panel completes a
/// stored order; a repeated or out of range position is skipped. Each folder's presets are in [`panel_order`].
fn shown_order<'a>(groups: &'a [Group<GradientPreset>], first: &[usize]) -> Vec<&'a GradientPreset> {
    let mut seen = vec![false; groups.len()];
    let mut out = Vec::new();
    for at in first.iter().copied().chain(0..groups.len()) {
        let Some(group) = groups.get(at) else { continue };
        if seen.get_mut(at).map(|done| std::mem::replace(done, true)) == Some(false) {
            out.extend(panel_order(group));
        }
    }
    out
}

/// The `groupOrder` of a call: the library positions of the top-level groups in the order the Gradients panel draws
/// them. Without it the groups stand in library order.
fn group_order_param(p: &Value) -> Vec<usize> {
    p.get("groupOrder").and_then(Value::as_array).into_iter().flatten().filter_map(|v| v.as_u64().and_then(|v| usize::try_from(v).ok())).collect()
}

/// Where a preset stands in the library, by name: the names of its groups from the top, its own name and the folders
/// of its path, and which of the presets with those names it is (`occurrence`, counted in library order: two groups
/// can have the same name, as when the Legacy Gradients are appended twice). Unlike a position it does not move when
/// the user deletes, adds or moves another group, so a note can keep telling equal presets in two groups apart (the
/// Basics "Black, White" and its Legacy copy). An edit that renames or moves the preset, or renames its group, takes
/// the rows noted for it along ([`carry_rows`]); one that deletes it drops them, so a preset made later with the same
/// names does not take its place.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Row {
    groups: Vec<String>,
    name: String,
    folder: Vec<String>,
    occurrence: usize,
}

impl Row {
    /// Whether `other` has the same names, whichever of the presets with them it is.
    fn same_names(&self, other: &Row) -> bool {
        self.groups == other.groups && self.name == other.name && self.folder == other.folder
    }
}

/// Every preset of `groups` with its row, in a fixed order that renaming a group or a preset does not change.
fn rows_with(groups: &[Group<GradientPreset>]) -> Vec<(Row, &GradientPreset)> {
    fn walk<'a>(group: &'a Group<GradientPreset>, path: &mut Vec<String>, out: &mut Vec<(Row, &'a GradientPreset)>) {
        path.push(group.name.clone());
        out.extend(group.items.iter().map(|g| (Row { groups: path.clone(), name: g.name.clone(), folder: g.folder.clone(), occurrence: 0 }, g)));
        for sub in &group.subgroups {
            walk(sub, path, out);
        }
        path.pop();
    }
    let mut out = Vec::new();
    for group in groups {
        walk(group, &mut Vec::new(), &mut out);
    }
    let mut seen: std::collections::HashMap<Row, usize> = std::collections::HashMap::new();
    for (row, _) in &mut out {
        let count = seen.entry(row.clone()).or_default();
        row.occurrence = *count;
        *count += 1;
    }
    out
}

/// The row of every preset of `groups`, in the order of [`rows_with`].
fn rows_of(groups: &[Group<GradientPreset>]) -> Vec<Row> {
    rows_with(groups).into_iter().map(|(row, _)| row).collect()
}

/// For a library edit, where each preset of `before` stands in `after` (both from [`rows_of`]), `None` for a preset the
/// edit deleted: a rename of a preset or a group keeps every place; a move of one preset puts it where it went and
/// shifts the ones between; one preset added or deleted shifts the ones after it. `None` as a whole when the edit
/// changed the presets in another way (deleting a group, say): it pairs none.
fn places_after(before: &[Row], after: &[Row]) -> Option<Vec<Option<usize>>> {
    let same = |i: usize, j: usize| before[i].same_names(&after[j]);
    if before.len() != after.len() {
        // One preset more or fewer, the rest as they were. The first row that differs is the one added or deleted.
        let at = (0..before.len().min(after.len())).find(|&i| !same(i, i)).unwrap_or(before.len().min(after.len()));
        return if before.len() == after.len() + 1 && (at + 1..before.len()).all(|i| same(i, i - 1)) {
            Some(
                (0..before.len())
                    .map(|i| match i.cmp(&at) {
                        std::cmp::Ordering::Less => Some(i),
                        std::cmp::Ordering::Equal => None,
                        std::cmp::Ordering::Greater => Some(i - 1),
                    })
                    .collect(),
            )
        } else if after.len() == before.len() + 1 && (at..before.len()).all(|i| same(i, i + 1)) {
            Some((0..before.len()).map(|i| Some(if i < at { i } else { i + 1 })).collect())
        } else {
            None
        };
    }
    // The preset a move took to another group has the same name and folder, not the same groups.
    let same_preset = |i: usize, j: usize| before[i].name == after[j].name && before[i].folder == after[j].folder;
    let changed: Vec<usize> = (0..before.len()).filter(|&i| !same(i, i)).collect();
    let (Some(&lo), Some(&hi)) = (changed.first(), changed.last()) else { return Some((0..before.len()).map(Some).collect()) };
    let mut places: Vec<usize> = (0..before.len()).collect();
    // The preset at `lo` went to `hi`, the ones after it one place back.
    if lo < hi && same_preset(lo, hi) && (lo..hi).all(|i| same(i + 1, i)) {
        places[lo] = hi;
        (lo + 1..=hi).for_each(|i| places[i] = i - 1);
    // The preset at `hi` went to `lo`, the ones before it one place on.
    } else if lo < hi && same_preset(hi, lo) && (lo..hi).all(|i| same(i, i + 1)) {
        places[hi] = lo;
        (lo..hi).for_each(|i| places[i] = i + 1);
    }
    Some(places.into_iter().map(Some).collect())
}

/// After a library edit: the rows noted before it (`before`, from [`rows_of`]) that the edit renamed or moved are
/// the ones now in their place ([`places_after`]). A row of a preset the edit deleted is dropped, so a preset made
/// later with the same names is not taken for it; for an edit that changed the presets in another way, so is a row
/// no preset of the library has the names of any more.
fn carry_rows(s: &mut Session, before: &[Row]) {
    let after = rows_of(&s.presets().gradients);
    let places = places_after(before, &after);
    let at: std::collections::HashMap<&Row, usize> = before.iter().enumerate().map(|(i, row)| (row, i)).collect();
    let named: std::collections::HashSet<(&[String], &str, &[String])> = after.iter().map(|row| (&row.groups[..], &row.name[..], &row.folder[..])).collect();
    // The row now, `None` for one with no preset.
    let carried = |row: &Row| -> Option<Row> {
        match &places {
            Some(places) => match at.get(row) {
                Some(i) => places.get(*i).copied().flatten().and_then(|j| after.get(j)).cloned(),
                None => Some(row.clone()),
            },
            None => named.contains(&(&row.groups[..], &row.name[..], &row.folder[..])).then(|| row.clone()),
        }
    };
    for given in s.slot_or_default_mut::<GivenPresets>().0.iter_mut() {
        given.row = given.row.as_ref().and_then(carried);
    }
    let tool = &mut s.slot_or_default_mut::<ToolRow>().0;
    *tool = tool.take().and_then(|(preset, row)| carried(&row).map(|row| (preset, row)));
}

/// Whether two presets are the same gradient, whatever they are called.
fn same_gradient(a: &GradientPreset, b: &GradientPreset) -> bool {
    a.stops == b.stops && a.opacity == b.opacity && a.color_midpoints == b.color_midpoints && a.opacity_midpoints == b.opacity_midpoints
}

/// The row of `target`, a preset of `groups` (the same object, not an equal one).
fn row_of(groups: &[Group<GradientPreset>], target: &GradientPreset) -> Option<Row> {
    rows_with(groups).into_iter().find(|(_, g)| std::ptr::eq(*g, target)).map(|(row, _)| row)
}

/// The preset at `row` in `groups` now: the one with its occurrence among those with the same names, or the last of
/// them when there are fewer now. `None` once the library has none there (a row [`carry_rows`] keeps only while some
/// preset has its names).
fn row_preset<'a>(groups: &'a [Group<GradientPreset>], row: &Row) -> Option<&'a GradientPreset> {
    let mut last = None;
    for (found, preset) in rows_with(groups) {
        if found.same_names(row) {
            if found.occurrence == row.occurrence {
                return Some(preset);
            }
            last = Some(preset);
        }
    }
    last
}

/// The row of the preset a call names (`preset`, with `group` or `presetPath`), which tells equal presets in two
/// groups apart. A call with neither `preset` nor `stops` uses the tool's gradient, so it keeps the row the tool's
/// gradient was selected from ([`tool_row`]); explicit stops have none.
fn preset_row(s: &Session, p: &Value) -> Option<Row> {
    let groups = &s.presets().gradients;
    let Some(name) = str_param(p, "preset") else {
        return if p.get("stops").is_none() { tool_row(s, &s.presets().gradient) } else { None };
    };
    let target = super::find_param_loc(groups, name, p)?.item(groups);
    row_of(groups, target)
}

/// Whether presets `a` and `b` give the same gradient to a layer made now: the same colour and transparency stops, for
/// the current foreground and background colours.
pub(crate) fn same_layer_ramp(s: &Session, a: &GradientPreset, b: &GradientPreset) -> bool {
    same_ramp(&a.fill_stops(s.tools.foreground, s.tools.background), &b.fill_stops(s.tools.foreground, s.tools.background))
}

/// The row the Gradient tool's gradient was selected from, and the gradient it was.
#[derive(Default)]
pub(crate) struct ToolRow(Option<(GradientPreset, Row)>);

/// Notes that `preset` became the tool's gradient from `row` (`None`: from no preset's row, such as explicit stops).
fn note_tool_row(s: &mut Session, preset: &GradientPreset, row: Option<Row>) {
    s.slot_or_default_mut::<ToolRow>().0 = row.map(|row| (preset.clone(), row));
}

/// The row of the tool's gradient `preset`, while the tool still holds the gradient that selection made: a drawn
/// layer takes it as its preset's row, so a Legacy copy of a Basics preset is not mistaken for the Basics one.
pub(crate) fn tool_row(s: &Session, preset: &GradientPreset) -> Option<Row> {
    s.slot_or_default::<ToolRow>().0.as_ref().filter(|(tool, _)| tool == preset).map(|(_, row)| row.clone())
}

/// The id of the command that gives a Gradient Fill layer the next preset.
pub(crate) const NEXT_PRESET: &str = "gradient.fill.nextPreset";

/// What [`NEXT_PRESET`] does now: the layer, the preset it gets and the preset's row.
#[derive(Clone)]
struct NextStep {
    layer: LayerId,
    preset: GradientPreset,
    row: Option<Row>,
}

/// The step [`NEXT_PRESET`] takes, without taking it: `None` when nothing changes (no Gradient Fill layer or a fully
/// locked one, the last preset); a pixel lock is an error.
fn plan_next_preset(s: &Session, p: &Value) -> Result<Option<NextStep>> {
    let Some(id) = gradient_fill_target(s, true)? else { return Ok(None) };
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let Some(held) = held_stops(doc, id) else { return Ok(None) };
    let (fg, bg) = (s.tools.foreground, s.tools.background);
    let in_mode = |stops: Vec<(f32, Color)>| -> Vec<(f32, Color)> { stops.into_iter().map(|(t, c)| (t, c.in_mode(doc.mode))).collect() };
    // A layer holds the stops its preset gave it in one of three forms: as they are (a drawn Smooth gradient keeps its
    // source stops in RGB), converted to the document's mode (a click or a step), or with the transparency merged into
    // the colours' alpha (a drop on the canvas). Each form is compared in the document's tones
    // ([`DocTones`](crate::gradient_fill_cmds::DocTones), #32936) and also without them, as a Grayscale layer made
    // before those tones holds its preset's colours.
    let tones = crate::gradient_fill_cmds::DocTones::of(s);
    let looks_held = |g: &GradientPreset| {
        let (stops, opacity) = g.fill_stops(fg, bg);
        let toned = tones.stops(stops.clone());
        [stops, toned].into_iter().any(|stops| {
            let converted = (in_mode(stops.clone()), opacity.clone());
            let merged = (in_mode(merged_stops(stops.clone(), &opacity)), Vec::new());
            same_ramp(&(stops, opacity.clone()), &held) || same_ramp(&converted, &held) || same_ramp(&merged, &held)
        })
    };
    let presets = s.presets();
    let order = shown_order(&presets.gradients, &group_order_param(p));
    // Where `preset` stands in the panel's order: at its `row` while the library still has it there, else the first
    // preset that looks the same.
    let place = |preset: &GradientPreset, row: Option<&Row>| {
        let at_row = row.and_then(|row| row_preset(&presets.gradients, row)).filter(|found| same_gradient(found, preset));
        at_row.and_then(|found| order.iter().position(|g| std::ptr::eq(*g, found))).or_else(|| order.iter().position(|g| *g == preset))
    };
    let tool = &presets.gradient;
    let tool_place = || place(tool, tool_row(s, tool).as_ref());
    let current = given_preset(s, id, &held)
        .and_then(|(preset, row)| place(preset, row))
        .or_else(|| tool_place().filter(|_| looks_held(tool)))
        .or_else(|| order.iter().position(|g| looks_held(g)))
        .or_else(tool_place);
    let next = order.get(current.map_or(0, |i| i + 1)).copied();
    Ok(next.map(|next| NextStep { layer: id, preset: next.clone(), row: row_of(&presets.gradients, next) }))
}

/// The step the dispatcher planned for a [`NEXT_PRESET`] call that drops a floating selection first, and the document it
/// is for. The drop is a History state of its own and the notes the step starts from follow History's chain of states,
/// which the state can cut short: planning again after it could find no step, with the piece dropped and the layer
/// unchanged. The call takes this plan instead ([`next_preset`]).
#[derive(Default)]
pub(crate) struct PlannedStep(Option<(DocId, NextStep)>);

/// What the dispatcher asks before it runs [`NEXT_PRESET`]: whether the call would edit the document, a call that changes
/// nothing leaving a floating selection floating, and a pixel lock refusing before the drop. `drops`: a floating
/// selection drops before the call runs; its plan is kept for the call. A plan an earlier call left is forgotten.
pub(crate) fn plan_next_preset_before_drop(s: &mut Session, p: &Value, drops: bool) -> Result<bool> {
    s.slot_or_default_mut::<PlannedStep>().0 = None;
    if !drops {
        return Ok(true);
    }
    let plan = plan_next_preset(s, p)?;
    let edits = plan.is_some();
    let doc = s.active().map(|d| d.doc.id);
    s.slot_or_default_mut::<PlannedStep>().0 = plan.zip(doc).map(|(step, doc)| (doc, step));
    Ok(edits)
}

/// Gives the active Gradient Fill layer the preset after its own, in the Gradients panel's order (its folders as the
/// call's `groupOrder` puts them), and leaves the
/// Gradient tool's gradient alone (#32956). A layer whose gradient is no preset steps from the tool's, or gets the first
/// preset when that is none either. Nothing changes on the last preset, without a gradient layer or on a fully locked one.
fn next_preset(s: &mut Session, p: &Value) -> Result<Value> {
    // The plan the dispatcher made before it dropped a floating selection, while the layer is still the one it is for.
    let planned =
        s.slot_or_default_mut::<PlannedStep>().0.take().filter(|(doc, step)| {
            s.active().is_some_and(|d| d.doc.id == *doc && held_stops(&d.doc, step.layer).is_some() && d.active_layer == Some(step.layer))
        });
    let step = match planned {
        Some((_, step)) => step,
        None => match plan_next_preset(s, p)? {
            Some(step) => step,
            None => return Ok(json!({"unchanged": true})),
        },
    };
    replace_gradient_fill_preset(s, step.layer, &step.preset, "Change gradient preset", step.row)?;
    Ok(json!({"layer": step.layer.0, "preset": step.preset.name}))
}

/// A preset stop colour: `"#rrggbb"`, `"foreground"` or `"background"`.
fn stop_color_param(v: &Value, cmd: &str) -> Result<StopColor> {
    let s = v.as_str().ok_or_else(|| bad(cmd, "a stop colour is \"#rrggbb\", \"foreground\" or \"background\""))?;
    match s {
        "foreground" => Ok(StopColor::Foreground),
        "background" => Ok(StopColor::Background),
        h if h.trim_start_matches('#').len() == 6 && h.trim_start_matches('#').chars().all(|c| c.is_ascii_hexdigit()) => Ok(StopColor::Rgb(hex(h))),
        o => Err(bad(cmd, format!("bad stop colour `{o}`"))),
    }
}

fn same_stop_locations<T>(before: &[(f32, T)], after: &[(f32, T)]) -> bool {
    before.iter().map(|stop| stop.0.to_bits()).eq(after.iter().map(|stop| stop.0.to_bits()))
}

/// Applies a `gradient.presets.stop` edit to the Gradient tool's current gradient: the
/// `gradient.fill.stop` grammar (add|move|delete|color and the opacity kind) without a `layer`.
/// The editor centres midpoints and cannot edit them. Preserve imported values while their stop
/// positions stay the same. Pure, so the editor previews exactly what the command commits.
pub fn apply_preset_stop(g: &GradientPreset, p: &Value, fg: [f32; 4], bg: [f32; 4], cmd: &str) -> Result<GradientPreset> {
    let mut out = g.clone();
    let action = p.get("action").and_then(Value::as_str).ok_or_else(|| bad(cmd, "missing `action` (add|move|delete|color|set|opacity)"))?;
    if action == "set" {
        // The whole gradient at once (an editor commit): the stops and transparency stops replace
        // the current ones; the preset keeps its name.
        if p.get("stops").and_then(Value::as_array).is_some_and(|a| a.len() > 1024) {
            return Err(bad(cmd, "too many colour stops (max 1024)"));
        }
        let mut replacement = GradientPreset::from_params(&g.name, p, cmd)?;
        if same_stop_locations(&g.stops, &replacement.stops) {
            replacement.color_midpoints.clone_from(&g.color_midpoints);
        }
        if same_stop_locations(&g.opacity, &replacement.opacity) {
            replacement.opacity_midpoints.clone_from(&g.opacity_midpoints);
        }
        return Ok(replacement);
    }
    if action == "midpoint" {
        return Err(bad(cmd, "preset gradients keep midpoints at the centre (edit a Gradient Fill layer to move them)"));
    }
    let opacity_kind = match p.get("kind").and_then(Value::as_str).unwrap_or("color") {
        "color" => false,
        "opacity" => true,
        o => return Err(bad(cmd, format!("unknown kind `{o}` (color|opacity)"))),
    };
    let index = || -> Result<usize> {
        p.get("index").and_then(Value::as_u64).and_then(|v| usize::try_from(v).ok()).ok_or_else(|| bad(cmd, "missing `index` (a stop number from 0)"))
    };
    let location = || {
        p.get("location")
            .and_then(Value::as_f64)
            .map(|v| v as f32)
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 1.0))
            .ok_or_else(|| bad(cmd, "missing `location` (0..1)"))
    };
    let ramp = g.resolve(fg, bg);
    if opacity_kind {
        // Opacity stops: an empty list means "opaque" (two 100 % stops when first edited).
        let mut os = if out.opacity.is_empty() { vec![(0.0, 1.0), (1.0, 1.0)] } else { out.opacity.clone() };
        os.sort_by(|a, b| a.0.total_cmp(&b.0));
        let opacity =
            || p.get("opacity").and_then(Value::as_f64).map(|v| (v as f32 / 100.0).clamp(0.0, 1.0)).ok_or_else(|| bad(cmd, "missing `opacity` (0..100)"));
        let topology_changed = match action {
            "add" => {
                let t = location()?;
                let a = match p.get("opacity") {
                    Some(_) => opacity()?,
                    None => sample(&ramp, t, lerp4).map_or(1.0, |c| c[3]),
                };
                os.push((t, a));
                true
            }
            "move" => {
                let (i, t) = (index()?, location()?);
                let slot = os.get_mut(i).ok_or_else(|| bad(cmd, format!("no opacity stop {i}")))?;
                let moved = !slot.0.total_cmp(&t).is_eq();
                slot.0 = t;
                moved
            }
            "delete" => {
                let i = index()?;
                if i >= os.len() {
                    return Err(bad(cmd, format!("no opacity stop {i}")));
                }
                if os.len() <= 2 {
                    return Err(bad(cmd, "a gradient keeps at least 2 opacity stops"));
                }
                os.remove(i);
                true
            }
            "opacity" => {
                let (i, a) = (index()?, opacity()?);
                os.get_mut(i).ok_or_else(|| bad(cmd, format!("no opacity stop {i}")))?.1 = a;
                false
            }
            o => return Err(bad(cmd, format!("unknown action `{o}` for opacity stops (add|move|delete|opacity)"))),
        };
        os.sort_by(|a, b| a.0.total_cmp(&b.0));
        if os.len() > 1024 {
            return Err(bad(cmd, "too many opacity stops (max 1024)"));
        }
        // Fully opaque stops normally collapse to an empty list. Keep explicit imported stops
        // and their midpoints while the stop positions stay the same.
        let keeps_imported_stops = !topology_changed && !out.opacity.is_empty() && !out.opacity_midpoints.is_empty();
        if !keeps_imported_stops && os.iter().all(|o| (o.1 - 1.0).abs() < 1e-6) {
            os.clear();
        }
        if topology_changed || os.is_empty() {
            out.opacity_midpoints.clear();
        }
        out.opacity = os;
        return Ok(out);
    }
    let mut stops = out.stops.clone();
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    let topology_changed = match action {
        "add" => {
            let t = location()?;
            // A new stop takes the colour the gradient has there (Photoshop), unless given.
            let c = match p.get("color") {
                Some(v) => stop_color_param(v, cmd)?,
                None => sample(&ramp, t, lerp4).map_or(StopColor::Rgb([0.0, 0.0, 0.0]), |c| StopColor::Rgb([c[0], c[1], c[2]])),
            };
            stops.push((t, c));
            if stops.len() > 1024 {
                return Err(bad(cmd, "too many colour stops (max 1024)"));
            }
            true
        }
        "move" => {
            let (i, t) = (index()?, location()?);
            let slot = stops.get_mut(i).ok_or_else(|| bad(cmd, format!("no colour stop {i}")))?;
            let moved = !slot.0.total_cmp(&t).is_eq();
            slot.0 = t;
            moved
        }
        "delete" => {
            let i = index()?;
            if i >= stops.len() {
                return Err(bad(cmd, format!("no colour stop {i}")));
            }
            if stops.len() <= 2 {
                return Err(bad(cmd, "a gradient keeps at least 2 colour stops"));
            }
            stops.remove(i);
            true
        }
        "color" => {
            let (i, c) = (index()?, p.get("color").ok_or_else(|| bad(cmd, "missing `color`")).and_then(|v| stop_color_param(v, cmd))?);
            stops.get_mut(i).ok_or_else(|| bad(cmd, format!("no colour stop {i}")))?.1 = c;
            false
        }
        o => return Err(bad(cmd, format!("unknown action `{o}` (add|move|delete|color)"))),
    };
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    if topology_changed {
        out.color_midpoints.clear();
    }
    out.stops = stops;
    Ok(out)
}

fn stop(s: &mut Session, p: &Value) -> Result<Value> {
    let g = apply_preset_stop(&s.presets().gradient, p, s.tools.foreground, s.tools.background, STOP)?;
    s.presets_mut().gradient = g;
    presets_changed(s);
    Ok(json!({"current": s.presets().gradient.to_json()}))
}

/// Colour stops with the transparency stops merged into their alpha, as a drop on the canvas gives a layer.
fn merged_stops(colors: Vec<(f32, Color)>, opacity: &[(f32, f32)]) -> Vec<(f32, Color)> {
    let rgba: Stops = colors
        .into_iter()
        .map(|(t, c)| {
            let [r, g, b] = c.to_rgb();
            (t, [r, g, b, c.alpha])
        })
        .collect();
    apply_opacity(rgba, opacity).into_iter().map(|(t, c)| (t, Color::rgba(c[0], c[1], c[2], c[3]))).collect()
}

fn apply(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "gradient.presets.apply";
    let g = preset_param(s, p, CMD)?;
    let row = preset_row(s, p);
    let target = match (p.get("layer"), p.get("at")) {
        (Some(_), Some(_)) => return Err(bad(CMD, "use either layer or at for a canvas drop")),
        (Some(value), None) => Some(value.as_u64().map(LayerId).ok_or_else(|| bad(CMD, "layer must be a layer ID"))?),
        (None, Some(at)) => {
            let point = at.as_array().filter(|xy| xy.len() == 2).ok_or_else(|| bad(CMD, "at must be [x, y]"))?;
            let pixel =
                |coord: &Value| coord.as_i64().and_then(|n| i32::try_from(n).ok()).ok_or_else(|| bad(CMD, "at must contain integer document coordinates"));
            let (x, y) = (pixel(&point[0])?, pixel(&point[1])?);
            let doc = &s.active().ok_or(crate::EngineError::NoDocument)?.doc;
            if !doc.bounds().contains(x, y) {
                return Ok(json!({"layer": null}));
            }
            drop_target(doc, x, y)
        }
        (None, None) => None,
    };
    let mut drop_raster = None;
    if let Some(id) = target {
        let doc = &s.active().ok_or(crate::EngineError::NoDocument)?.doc;
        let layer = doc.layer(id).ok_or(crate::EngineError::NoLayer(id))?;
        match &layer.content {
            LayerContent::Shape(_) => {
                let locks = doc.effective_locks(id);
                if locks.all || locks.pixels {
                    return Err(bad(CMD, "the drop target shape is locked"));
                }
                apply_shape_preset(s, id, &g, "Set Shape Layer Fill")?;
                return Ok(json!({"layer": id.0, "preset": g.name}));
            }
            LayerContent::Fill(fill) => {
                if doc.effective_locks(id).all {
                    return Err(bad(CMD, "the drop target fill is locked"));
                }
                if matches!(fill, Fill::Gradient { .. }) {
                    replace_gradient_fill_preset(s, id, &g, "Change gradient preset", row)?;
                } else {
                    let (stops, opacity) = g.fill_stops(s.tools.foreground, s.tools.background);
                    let stops = crate::gradient_fill_cmds::DocTones::of(s).stops(stops);
                    s.edit("Change gradient preset", |doc, _| {
                        let mut fill = Fill::gradient(stops, 90.0, 1.0, photocraft_doc::GradientStyle::Linear, false).in_mode(doc.mode);
                        if let Fill::Gradient { opacity_stops, .. } = &mut fill {
                            *opacity_stops = opacity;
                        }
                        let layer = doc.layer_mut(id).ok_or(crate::EngineError::NoLayer(id))?;
                        layer.content = LayerContent::Fill(fill);
                        Ok(())
                    })?;
                    note_given(s, id, &g, row);
                }
                return Ok(json!({"layer": id.0, "preset": g.name}));
            }
            LayerContent::Text(_) => {
                if doc.effective_locks(id).all {
                    return Err(bad(CMD, "the drop target text layer is locked"));
                }
                apply_text_overlay(s, id, &g)?;
                return Ok(json!({"layer": id.0, "preset": g.name}));
            }
            LayerContent::Raster(_) => drop_raster = Some((id, !doc.is_background(id) && !doc.effective_locks(id).all)),
            _ => {}
        }
    }
    // The colours take the document's tones before the transparency stops are merged in, so a fade changes the
    // opacity only, not the colour ramp.
    let (colors, opacity) = g.fill_stops(s.tools.foreground, s.tools.background);
    let colors = crate::gradient_fill_cmds::DocTones::of(s).stops(colors);
    let stops = merged_stops(colors, &opacity);
    let angle = crate::gradient_fill_cmds::angle_param(CMD, p, 90.0)?;
    let scale = crate::gradient_fill_cmds::clamp_scale(p.get("scale").and_then(Value::as_f64).unwrap_or(100.0) as f32 / 100.0);
    let style = crate::layer_style::gradient_style(p.get("style").and_then(Value::as_str).unwrap_or("linear"));
    let reverse = p.get("reverse").and_then(Value::as_bool).unwrap_or(false);
    let id = s.edit("New Gradient Fill Layer", |doc, active| {
        let fill = Fill::gradient(stops, angle, scale, style, reverse).in_mode(doc.mode);
        let layer = Layer::new(doc.next_layer_name("Gradient Fill"), LayerContent::Fill(fill));
        let (anchor, place) = if let Some((target, clipped)) = drop_raster {
            let anchor = if clipped { target } else { unclipped_drop_anchor(doc, target, &layer) };
            (Some(anchor), crate::layer_place::Place::Above)
        } else {
            (*active, crate::layer_place::Place::Auto)
        };
        let id = crate::layer_place::insert_new(doc, anchor, layer, place);
        if let Some((_, clipped)) = drop_raster
            && let Some(layer) = doc.layer_mut(id)
        {
            layer.clipped = clipped;
        }
        *active = Some(id);
        Ok(id)
    })?;
    note_given(s, id, &g, row);
    Ok(json!({"layer": id.0, "preset": g.name}))
}

/// An unclipped insert must go past the clipped rows above its slot to preserve their base.
pub(crate) fn unclipped_drop_anchor(doc: &Document, target: LayerId, layer: &Layer) -> LayerId {
    let (parent, slot) = crate::layer_place::insertion_point(doc, Some(target), layer, crate::layer_place::Place::Above);
    let siblings = if parent.is_empty() { doc.layers.as_slice() } else { doc.layer_at(&parent).and_then(Layer::children).unwrap_or_default() };
    siblings.iter().skip(slot).take_while(|above| above.clipped).last().map_or(target, |above| above.id)
}

/// Find the uppermost visible content at the drop point, including the interior of type bounds.
pub(crate) fn drop_target(doc: &photocraft_doc::Document, x: i32, y: i32) -> Option<LayerId> {
    let canvas = doc.bounds();
    let at = photocraft_geom::Rect::from_xywh(x, y, 1, 1);
    let rendered_alpha = |layer: &Layer| photocraft_compose::render_layer_in(doc, layer, at).get(x, y)[3];
    let mask_covers = |layer: &Layer| {
        photocraft_compose::masks::combined_mask(layer, canvas)
            .map_or_else(|| layer.mask.as_ref().is_none_or(|mask| mask.value(x, y) > 0.0), |mask| mask.sample_channel(x, y, 0) > 0.0)
    };
    // Whether `layer` is clipped to a base that has no alpha at the point, so that it shows nothing there. An
    // adjustment base has no alpha of its own (it renders against the backdrop, so rendered alone it is empty): the
    // layers clipped to it show where it takes effect, by its opacity and mask, as the compositor draws them.
    let clipped_out = |layer: &Layer| {
        if layer.clipped
            && let Some((siblings, index, _)) = photocraft_compose::siblings_of(doc, layer.id)
            && let Some(base) = siblings[..index].iter().rev().find(|sibling| !sibling.clipped)
        {
            if matches!(base.content, LayerContent::Adjustment(_)) {
                return !(base.opacity * base.fill_opacity > 0.0 && mask_covers(base));
            }
            return rendered_alpha(base) <= 0.0;
        }
        false
    };
    doc.walk().into_iter().rev().find_map(|(path, _, layer)| {
        if !(1..=path.len())
            .all(|depth| doc.layer_at(&path[..depth]).is_some_and(|ancestor| ancestor.visible && ancestor.opacity > 0.0 && mask_covers(ancestor)))
        {
            return None;
        }
        let board = path.first().and_then(|i| doc.layers.get(*i)).and_then(|top| top.artboard());
        if board.is_some_and(|board| !board.rect.contains(x, y)) {
            return None;
        }
        if layer.artboard().is_some() {
            return Some(layer.id);
        }
        let hit = match &layer.content {
            LayerContent::Group(_) => false,
            // Not measured (#17723): an adjustment under the pointer stops the search, so `apply`
            // keeps the earlier insert above the active layer instead of editing a layer below.
            LayerContent::Adjustment(_) => true,
            LayerContent::Text(text) => text.cache.as_ref().is_some_and(|surface| photocraft_compose::bounds::content_bounds(surface).contains(x, y)),
            LayerContent::Fill(fill @ Fill::Gradient { .. }) => {
                let frame = photocraft_compose::fill_frame(layer, canvas);
                photocraft_compose::gradient_fill::render(fill, at, frame).first().is_some_and(|rgba| rgba[3] > 0.0)
            }
            // A shape with Fill 0 % shows only through its effects, so its drawing alone does not tell.
            LayerContent::Fill(_) | LayerContent::Shape(_) => rendered_alpha(layer) > 0.0,
            // Effects can still paint at the drop point when Normal raster pixels have zero Fill.
            LayerContent::Raster(_) if layer.fill_opacity <= 0.0 && layer.blend == BlendMode::Normal && layer.advanced.knockout == Knockout::None => {
                photocraft_compose::effects::has_effects(layer) && rendered_alpha(layer) > 0.0
            }
            _ => layer.surface().is_some_and(|surface| {
                let mut pixel = [[0.0; 4]; 1];
                surface.read_rgba_into(at, &mut pixel);
                pixel[0][3] > 0.0
            }),
        };
        if !hit {
            return None;
        }
        // A clipped group shows its contents only where its base has alpha, so a layer inside one is hidden elsewhere.
        if clipped_out(layer) || (1..path.len()).any(|depth| doc.layer_at(&path[..depth]).is_some_and(clipped_out)) {
            return None;
        }
        Some(layer.id)
    })
}

fn apply_text_overlay(s: &mut Session, id: LayerId, preset: &GradientPreset) -> Result<()> {
    let (stops, opacity) = preset.fill_stops(s.tools.foreground, s.tools.background);
    s.edit("Gradient Overlay", |doc, _| {
        let mode = doc.mode;
        let stops = stops.into_iter().map(|(t, color)| (t, color.in_mode(mode))).collect();
        let mut source = GradientInterpolation::new("smooth", 100.0, stops);
        source.opacity_stops = opacity;
        let gradient = Gradient {
            stops: photocraft_io::gradient_bake::bake_interpolation(&source),
            opacity_stops: photocraft_io::gradient_bake::bake_interpolation_opacity(&source).unwrap_or_default(),
            ..Gradient::default()
        };
        let target = doc.layer_mut(id).ok_or(crate::EngineError::NoLayer(id))?;
        target.effects.enabled = true;
        let overlay = Effect::GradientOverlay {
            common: photocraft_doc::FxCommon::new(photocraft_color::BlendMode::Normal, 1.0),
            gradient,
            dither: false,
            interpolation: Some(source),
        };
        let items = &mut target.effects.items;
        if let Some(existing) = items.iter_mut().find(|effect| matches!(effect, Effect::GradientOverlay { .. })) {
            *existing = overlay;
        } else {
            items.push(overlay);
        }
        Ok(())
    })
}

fn new_preset(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "gradient.presets.new";
    let mut g = if p.get("stops").is_some() { GradientPreset::from_params("", p, CMD)? } else { s.presets().gradient.clone() };
    g.name = unique_name(&s.presets().gradients, str_param(p, "name").unwrap_or("Custom"));
    g.folder.clear();
    let gi = group_index(&mut s.presets_mut().gradients, str_param(p, "group"));
    s.presets_mut().gradients[gi].items.push(g.clone());
    let group = s.presets().gradients[gi].name.clone();
    presets_changed(s);
    Ok(json!({"name": g.name, "group": group}))
}

fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    let action = req_str(p, "action", "gradient.presets.edit")?.to_string();
    let rows = rows_of(&s.presets().gradients);
    let r = edit_groups(&mut s.presets_mut().gradients, &action, p, "gradient.presets.edit")?;
    carry_rows(s, &rows);
    presets_changed(s);
    Ok(r)
}

fn reset(s: &mut Session, p: &Value) -> Result<Value> {
    let append = p.get("append").and_then(Value::as_bool).unwrap_or(false);
    let mut b = builtin();
    if append {
        for g in &mut b {
            g.name = unique_group(&s.presets().gradients, &g.name);
        }
        s.presets_mut().gradients.extend(b);
    } else {
        s.presets_mut().gradients = b;
    }
    presets_changed(s);
    Ok(json!({"groups": s.presets().gradients.len()}))
}

pub(crate) fn unique_group<T>(groups: &[Group<T>], base: &str) -> String {
    let taken = |n: &str| groups.iter().any(|g| g.name == n);
    if !taken(base) { base.to_string() } else { (1..).map(|i| format!("{base} {i}")).find(|n| !taken(n)).unwrap_or_default() }
}

pub fn specs() -> Vec<CommandSpec> {
    let stops = r##""stops":[[t 0..1,"#rrggbb"|"foreground"|"background"],…],"transparency":[[t,opacity 0..100],…]?"##;
    let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
    vec![
        CommandSpec {
            id: "gradient.presets.list",
            label: "Gradient Presets",
            menu: &[],
            shortcut: None,
            params: "{} → {groups:[{name,presets:[{name,stops,transparency}]}],current}",
            enabled: always,
            run: list,
            journal: false,
        },
        CommandSpec {
            id: CMD_SELECT,
            label: "Select Gradient",
            menu: &[],
            shortcut: None,
            params: leak(format!(
                r##"{{"preset":name?,"group":name? (qualifies the preset),"presetPath":[names]? (exact row path),{stops},"name":string?=Custom (for explicit stops),"applyToLayer":bool=true (also adds a clipped Gradient Fill layer above a selected pixel layer or group, or recolours a selected Gradient Fill layer)}} (preset wins over explicit stops; omitting both uses the current gradient; stops may also be evenly spaced colour strings) → {{current,layer?}}"##
            )),
            enabled: always,
            run: select,
            journal: true,
        },
        CommandSpec {
            id: STOP,
            label: "Edit Gradient Stop",
            menu: &[],
            shortcut: None,
            params: leak(format!(
                r##"{{"action":"add|move|delete|color|opacity|set","kind":"color|opacity"="color","index":stop number,"location":0..1,"color":"#rrggbb"|"foreground"|"background" (add: default the colour there),"opacity":0..100,{stops}}} → {{"current"}}. Edits the Gradient tool's current gradient (no layer, midpoints stay centred; set replaces every stop, 2..=1024 colour stops)."##
            )),
            enabled: always,
            run: stop,
            journal: true,
        },
        CommandSpec {
            id: "gradient.presets.apply",
            label: "New Gradient Fill Layer from Preset",
            menu: &[],
            shortcut: None,
            params: r##"{"preset":name?=current,"group":name?,"presetPath":[names]? (exact row path),"name":name? (inline gradient name),"stops":[[t,color],…]?,"transparency":[[t,opacity 0..100],…]?,"angle":deg=90,"style":"linear|radial|angle|reflected|diamond"="linear","scale":1..1000=100,"reverse":bool,"layer":id?,"at":[x,y]? (canvas drop)} → {layer}"##,
            enabled: super::has_doc,
            run: apply,
            journal: true,
        },
        CommandSpec {
            id: NEXT_PRESET,
            label: "Next Gradient Preset",
            menu: &[],
            shortcut: None,
            params: r##"{"groupOrder":[int]? (library positions of the top-level groups in the order the Gradients panel draws them; default library order)} → {"layer","preset"} or {"unchanged":true} (the active Gradient Fill layer takes the preset after its own; the Gradient tool's gradient stays)"##,
            enabled: super::has_doc,
            run: next_preset,
            journal: true,
        },
        CommandSpec {
            id: "gradient.presets.new",
            label: "New Gradient Preset",
            menu: &[],
            shortcut: None,
            params: leak(format!(r##"{{"name":str="Custom","group":name?=first,{stops} (default: the current gradient)}}"##)),
            enabled: always,
            run: new_preset,
            journal: true,
        },
        CommandSpec {
            id: "gradient.presets.edit",
            label: "Edit Gradient Presets",
            menu: &[],
            shortcut: None,
            params: super::GROUP_EDIT_PARAMS,
            enabled: always,
            run: edit,
            journal: true,
        },
        CommandSpec {
            id: "gradient.presets.reset",
            label: "Restore Default Gradients",
            menu: &[],
            shortcut: None,
            params: r##"{"append":bool=false}"##,
            enabled: always,
            run: reset,
            journal: true,
        },
        CommandSpec {
            id: "gradient.presets.appendLegacy",
            label: "Append Legacy Gradients",
            menu: &[],
            shortcut: None,
            params: r##"{} → {"group","groups","presets"}"##,
            enabled: always,
            run: append_legacy,
            journal: true,
        },
    ]
}

#[cfg(test)]
#[path = "gradient_default_groups_tests.rs"]
mod gradient_default_groups_tests;

#[cfg(test)]
#[path = "gradient_panel_click_tests.rs"]
mod gradient_panel_click_tests;

#[cfg(test)]
#[path = "gradient_panel_drop_tests.rs"]
mod gradient_panel_drop_tests;

#[cfg(test)]
#[path = "gradient_legacy_tests.rs"]
mod gradient_legacy_tests;
