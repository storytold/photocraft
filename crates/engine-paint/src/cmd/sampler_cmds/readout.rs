//! A Color Sampler's reading in the mode and range it is set to (#11735).
//!
//! The range applies to RGB and Grayscale, where it was measured; the other modes read the same in every range.

use photocraft_color::{ColorMode, SampleType, convert};
use photocraft_doc::Document;
use photocraft_engine_core::sampler_readout::{SamplerMode, SamplerRange, SamplerReadout};
use serde_json::{Value, json};

use super::{Reader, Sample};

/// The mode a sampler on Actual Color reads in: the document's own. An Indexed document reads RGB, a Bitmap one K.
/// Duotone and Multichannel were not measured and read RGB, as before.
fn own_mode(doc: &Document) -> SamplerMode {
    match doc.mode {
        ColorMode::Cmyk => SamplerMode::Cmyk,
        ColorMode::Grayscale | ColorMode::Bitmap => SamplerMode::Gray,
        ColorMode::Lab => SamplerMode::Lab,
        _ => SamplerMode::Rgb,
    }
}

fn unit(v: f32) -> f32 {
    if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) }
}

fn percent(v: f32) -> i32 {
    (unit(v) * 100.0).round() as i32
}

/// `v` (0..1) as a level of 255 or 32768, or with three decimals.
fn in_range(v: f32, range: SamplerRange) -> Value {
    match range {
        SamplerRange::Bits8 => json!((unit(v) * 255.0).round() as i32),
        SamplerRange::Bits16 => json!((unit(v) * 32768.0).round() as i32),
        // A 32-bit document's values above 1 stay visible in this range. The added 0.0 turns -0.0 into 0.0.
        SamplerRange::Bits32 => json!(if v.is_finite() { (f64::from(v) * 1000.0).round() / 1000.0 + 0.0 } else { 0.0 }),
    }
}

/// A 32-bit RGB document reads linear values: 220 of 255 reads 182. The encoded value is taken in steps of 1/32768
/// first, which is what makes that 182 and not 183. The sRGB curve, also for a document with another profile (not measured).
fn linear(v: f32) -> f32 {
    convert::srgb_to_linear((v * 32768.0).round() / 32768.0)
}

/// Hue, saturation and lightness of `rgb`: degrees and percent.
fn hsl(rgb: [f32; 3]) -> [i32; 3] {
    let (max, min) = (rgb[0].max(rgb[1]).max(rgb[2]), rgb[0].min(rgb[1]).min(rgb[2]));
    let (lightness, chroma) = ((max + min) / 2.0, max - min);
    let saturation = if chroma <= 0.0 { 0.0 } else { chroma / (1.0 - (2.0 * lightness - 1.0).abs()).max(f32::EPSILON) };
    [hue(rgb), percent(saturation), percent(lightness)]
}

fn hue(rgb: [f32; 3]) -> i32 {
    (convert::rgb_to_hsb(rgb)[0].round() as i32).rem_euclid(360)
}

/// L, a and b at `pos`: a Lab document's stored values; else the composite `rgb` through its `profile`, or the sRGB maths
/// when that has no transform.
fn lab(doc: &Document, pos: [f64; 2], reader: &Reader, rgb: [f32; 3]) -> [f32; 3] {
    use crate::sample_cmds::{SampleLayers, sample_lab_at};
    if let Some(stored) = sample_lab_at(doc, None, pos[0], pos[1], reader.size, None, SampleLayers::All) {
        return stored;
    }
    let mut out = [0.0f32; 3];
    let converted = reader
        .profile
        .as_ref()
        .and_then(|profile| craft_cms::cached(profile, craft_cms::Builtin::LabD50.profile(), craft_cms::TransformOptions::default()).ok())
        .and_then(|transform| transform.eval(&rgb, &mut out).ok());
    match converted {
        Some(_) => [out[0] * 100.0, out[1] * 255.0 - 128.0, out[2] * 255.0 - 128.0],
        None => convert::srgb_to_lab(rgb),
    }
}

/// `{space, values}`: the colour space the values are in, which names their channels, and the values as the Info panel
/// shows them. K, C, M, Y, S, B, HSL's L and Total Ink are percent, H is degrees, Web Color's are two hex digits.
pub(super) fn reading(doc: &Document, pos: [f64; 2], sample: &Sample, reader: &Reader, readout: SamplerReadout) -> Value {
    let rgb = [0, 1, 2].map(|i| unit(sample.rgba[i]));
    let mode = if readout.mode == SamplerMode::Actual { own_mode(doc) } else { readout.mode };
    let (space, values) = match mode {
        SamplerMode::Actual | SamplerMode::Rgb => {
            let linear_light = doc.depth == SampleType::F32 && doc.mode == ColorMode::Rgb;
            let value = |v: f32| in_range(if linear_light { linear(v) } else { v }, readout.range);
            ("rgb", json!([value(sample.rgba[0]), value(sample.rgba[1]), value(sample.rgba[2])]))
        }
        SamplerMode::Gray => {
            // The 32-bit range keeps a 32-bit document's values above 1, so its gray is taken from the unclipped channels.
            let gray = if readout.range == SamplerRange::Bits32 {
                convert::rgb_to_gray([0, 1, 2].map(|i| if sample.rgba[i].is_finite() { sample.rgba[i] } else { 0.0 }))
            } else {
                convert::rgb_to_gray(rgb)
            };
            // An 8-bit document's gray is one of its 256 levels: the red 220, 30, 30 is level 87, which is 11180 of 32768.
            let gray = if doc.depth == SampleType::U8 { (gray * 255.0).round() / 255.0 } else { gray };
            // Ink in the 8-bit range, but the gray value itself in the others.
            ("gray", json!([if readout.range == SamplerRange::Bits8 { json!(percent(1.0 - gray)) } else { in_range(gray, readout.range) }]))
        }
        SamplerMode::Web => ("web", json!(rgb.map(|v| format!("{:02X}", (v * 255.0).round() as u8)))),
        SamplerMode::Hsb => {
            let [_, saturation, brightness] = convert::rgb_to_hsb(rgb);
            ("hsb", json!([hue(rgb), percent(saturation), percent(brightness)]))
        }
        SamplerMode::Hsl => ("hsl", json!(hsl(rgb))),
        // Proof Color reads the CMYK, as measured with the default proof setup; a changed one was not measured.
        SamplerMode::Cmyk | SamplerMode::Proof => ("cmyk", json!(sample.cmyk)),
        SamplerMode::Lab => ("lab", json!(lab(doc, pos, reader, rgb).map(|v| v.round() as i32))),
        SamplerMode::TotalInk => ("totalInk", json!([sample.cmyk.iter().sum::<i32>()])),
    };
    json!({"space": space, "values": values})
}
