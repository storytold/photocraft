//! PSD type layers: the `TySh` block (transform + text descriptor with `EngineData` + warp) ⇄ the
//! typed [`TextLayer`] model.
//!
//! Units: EngineData sizes are in text-space units, which the `TySh` transform maps to document
//! pixels; Photoshop shows them as points at the document resolution, so
//! `size_pt = FontSize × 72 / dpi` (and likewise leading, tracking-independent lengths, indents).
//! Box bounds stay in text-space pixels.
//!
//! Writing starts from the layer's original `TySh` (when present) and patches only the text, runs,
//! paragraphs, fonts, shape and transform, so Photoshop-only settings survive an edit.

use craft_psd::descriptor::{Descriptor, Id, UnicodeString, Value as D};
use craft_psd::text::envelope;
use photocraft_color::{Color, ColorMode};
use photocraft_doc::TextLayer;
use photocraft_doc::text::{
    AntiAlias, Caps, CharStyle, FontBaseline, Kerning, Orientation, ParagraphRun, ParagraphStyle, TextAlign, TextRun, TextShape, TextWarp,
};
use photocraft_geom::{Affine, Point};

use crate::engine_data::{self as ed, Value as E};
use crate::fonts::guess_from_postscript;

// A real face name can also carry explicit overrides, e.g. when a TN 5902 name
// would exceed 127 bytes. Keep those coordinates per run, independent of the FontSet index.
pub(crate) const VARIATION_OVERRIDES: &str = "PhotoCraftVariations";

mod build;
mod edit;
mod import;
mod line_sets;
pub use line_sets::{has_unreadable_set_name, kinsoku_name_reads_back, mojikumi_name_reads_back};
mod spacing;

#[cfg(test)]
mod dynamic_text_keys_tests;

#[cfg(test)]
pub(crate) use build::font_entry;
pub use build::{
    MAX_TEXT_INDEX, Txt2Counts, Txt2Error, build_engine_data, build_txt2, build_txt2_at, build_txt2_counting, build_txt2_full, build_tysh, keep_txt2,
    keep_txt2_counting, keep_txt2_full, needs_txt2, rebuild_tysh,
};
pub(crate) use build::{font_set, paragraph_properties, style_sheet_data};
pub use edit::{set_text_index, text_index, txt2_object_count};
#[cfg(test)]
use import::MAX_ENGINE_RUNS;
pub use import::{
    OPENTYPE_KEYS, TXT2_FEATURES, TXT2_STYLISTIC_SETS, apply_txt2, apply_txt2_frame, apply_txt2_path, parse_txt2, refine_legacy_point_origin,
    restore_dynamic_text, text_layer_from_tysh,
};
pub(crate) use import::{arr_f, char_style, para_style, postscript_for, round_stored_pt, utf16_to_byte_lengths};
pub(crate) use line_sets::LineSets;

/// Parsed `TySh` contents.
#[derive(Clone, Debug, PartialEq)]
pub struct TySh {
    pub transform: Affine,
    pub text: Descriptor,
    pub warp: Option<Descriptor>,
    /// The four trailing big-endian f32 values (left, top, right, bottom) after the warp
    /// descriptor. Photoshop writes zeros for unwarped type and the text-space bounds (the
    /// `bounds` descriptor's rectangle) for warped type.
    pub bounds: [f32; 4],
}

/// Whether a type transform can reach rendering or egui. Pixel coordinates use i32 throughout
/// the document, so non-finite and unrepresentable affine terms are rejected (#4758).
pub fn transform_is_safe(t: &Affine) -> bool {
    envelope::transform_is_safe(&t.m)
}

// The `TySh` binary envelope (versions, transform, text and warp descriptors, trailing bounds) is
// PSD format code: it lives in craft-psd (#778). Only the `Affine` ⇄ `[f64; 6]` mapping is ours.
impl From<envelope::TySh> for TySh {
    fn from(t: envelope::TySh) -> Self {
        TySh { transform: Affine { m: t.transform }, text: t.text, warp: t.warp, bounds: t.bounds }
    }
}

/// Parses a `TySh` block: `None` when it is truncated before the text descriptor ends, its
/// transform is unsafe ([`transform_is_safe`]) or its bounds are not finite.
pub fn parse_tysh(data: &[u8]) -> Option<TySh> {
    envelope::parse_tysh(data).map(TySh::from)
}

/// `tysh` transformed by `a` (document space to document space): its transform becomes `a`
/// times the one it holds. The text, its styles, the warp and the trailing bounds (all in text
/// space) stay byte for byte, so a type layer transformed as pixels (its font missing) keeps the
/// boxes the file measured with the real font, and a `Txt2` frame import folded into the layer's
/// transform still lines up with the record. `None` when the block is too short or too large, or
/// the result is not a safe transform ([`transform_is_safe`]).
pub fn transform_tysh(tysh: &[u8], a: &Affine) -> Option<Vec<u8>> {
    // The same limits as [`translate_tysh`]: no oversized block, and no transform that can't reach rendering.
    if tysh.len() > envelope::MAX_BYTES {
        return None;
    }
    let mut out = tysh.to_vec();
    // Version (2 bytes), then xx, xy, yx, yy, tx, ty as big-endian f64.
    let (bytes, _) = out.get_mut(2..50)?.as_chunks_mut::<8>();
    let mut m = [0.0; 6];
    for (v, b) in m.iter_mut().zip(bytes.iter()) {
        *v = f64::from_be_bytes(*b);
    }
    let moved = a.mul(&Affine { m });
    if !transform_is_safe(&moved) {
        return None;
    }
    for (v, b) in moved.m.iter().zip(bytes.iter_mut()) {
        *b = v.to_be_bytes();
    }
    Some(out)
}

/// `tysh` moved by (`dx`, `dy`): only the transform's translation changes. The text, its styles,
/// the warp and the trailing bounds (which are in text space) stay byte for byte, so a moved
/// Photoshop type layer keeps everything Photoshop wrote. `None` when the block is too short or
/// the moved transform would be unsafe.
pub fn translate_tysh(tysh: &[u8], dx: f64, dy: f64) -> Option<Vec<u8>> {
    envelope::translate_tysh(tysh, dx, dy)
}

/// Serializes a `TySh` block (a default unwarped warp when `warp` is `None`). `None` when the
/// transform is unsafe, the bounds are not finite or the block would exceed craft-psd's limit.
pub fn write_tysh(t: &TySh) -> Option<Vec<u8>> {
    envelope::write_tysh(&envelope::TySh { transform: t.transform.m, text: t.text.clone(), warp: t.warp.clone(), bounds: t.bounds }).ok()
}

fn enumv(t: &str, v: &str) -> D {
    D::Enumerated { type_id: Id::new(t), value: Id::new(v) }
}

fn enum_value(d: &Descriptor, key: &str) -> Option<String> {
    match d.get(key) {
        Some(D::Enumerated { value, .. }) => Some(String::from_utf8_lossy(value.as_bytes()).into_owned()),
        _ => None,
    }
}

fn dnum(v: Option<&D>) -> Option<f64> {
    match v {
        Some(D::Double(x)) if x.is_finite() => Some(*x),
        Some(D::UnitFloat { value, .. }) if value.is_finite() => Some(*value),
        Some(D::Integer(i)) => Some(f64::from(*i)),
        _ => None,
    }
}

/// The EngineData of a text descriptor.
pub fn engine_data(text: &Descriptor) -> Option<E> {
    match text.get("EngineData") {
        Some(D::RawData(b)) => ed::parse(b).ok(),
        _ => None,
    }
}

/// Whether the text engine of a `TySh` block has nothing to draw: its EngineData text
/// (`EngineDict/Editor/Text`, what Photoshop lays out) is present and only whitespace. Some
/// Photoshop layers carry their characters only in the descriptor's `Txt ` and render nothing.
pub fn engine_text_is_blank(tysh: &[u8]) -> bool {
    parse_tysh(tysh)
        .and_then(|t| engine_data(&t.text))
        .and_then(|e| e.path(&["EngineDict", "Editor", "Text"]).and_then(E::as_str).map(|s| s.trim().is_empty()))
        .unwrap_or(false)
}

#[cfg(test)]
mod run_length_safety_tests {
    use super::*;

    #[test]
    fn utf16_lengths_stop_after_text_is_consumed() {
        assert_eq!(utf16_to_byte_lengths("é😀", &[1.0, 2.0, 1.0, 1.0e300]), [2, 4]);
        assert_eq!(utf16_to_byte_lengths("", &[1.0, 1.0e300]), [0]);
        assert_eq!(utf16_to_byte_lengths("abc", &[0.0, 1.0, 0.0, 1.0, 1.0, 1.0e300]), [0, 1, 0, 1, 1]);
        let zero_runs = vec![0.0; MAX_ENGINE_RUNS + 1];
        assert_eq!(utf16_to_byte_lengths("a", &zero_runs).len(), MAX_ENGINE_RUNS);
    }

    #[test]
    fn engine_run_length_array_conversion_is_bounded() {
        let values = E::Array(vec![E::Real(0.0); MAX_ENGINE_RUNS + 1]);
        assert_eq!(arr_f(Some(&values)).len(), MAX_ENGINE_RUNS);
    }
}

#[cfg(test)]
mod transform_safety_tests {
    use super::*;

    #[test]
    fn unsafe_affine_terms_are_not_editable_type() {
        let mut t = TySh { transform: Affine::IDENTITY, text: Descriptor::new("TxLr"), warp: None, bounds: [0.0; 4] };
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1.315776645269349e62, 1.4759871577491642e307] {
            for i in 0..6 {
                t.transform = Affine::IDENTITY;
                let mut block = write_tysh(&t).unwrap();
                t.transform.m[i] = bad;
                assert!(write_tysh(&t).is_none(), "term {i}: {bad} is not written");
                // A file's block with the term is not read as editable type either.
                block[2 + i * 8..10 + i * 8].copy_from_slice(&bad.to_be_bytes());
                assert!(parse_tysh(&block).is_none(), "term {i}: {bad}");
            }
        }
        t.transform = Affine { m: [0.0, -2.01242653341062, 2.286521576443544, 0.0, 586.63, 2452.60] };
        assert_eq!(parse_tysh(&write_tysh(&t).unwrap()).unwrap().transform, t.transform);
    }
}

#[cfg(test)]
mod nonfinite_tests {
    use super::*;
    use crate::engine_data::parse;

    #[test]
    fn non_finite_style_numbers_fall_back_to_defaults() {
        let d = parse(b"<< /FontSize 1e999 /Tracking nan /HorizontalScale inf /Kerning -inf /FillColor << /Values [1.0 nan 0.0 0.0] >> >>").unwrap();
        let s = char_style(&[], &d, &[], 1.0);
        let dflt = CharStyle::default();
        assert_eq!(s.size_pt, dflt.size_pt);
        assert_eq!((s.tracking, s.horizontal_scale, s.kern), (0.0, 1.0, 0.0));
        assert_eq!(s.color, Color::BLACK);
        // A finite f64 too big for f32 is dropped as well.
        let d = parse(b"<< /FontSize 1e300 /StartIndent inf >> ").unwrap();
        assert_eq!(char_style(&[], &d, &[], 1.0).size_pt, dflt.size_pt);
        assert_eq!(para_style(&[], &d, &LineSets::default(), 1.0).start_indent_pt, 0.0);
        let d = parse(b"<< /FontSize 24.0 >>").unwrap();
        assert_eq!(char_style(&[], &d, &[], 1.0).size_pt, 24.0);
    }

    #[test]
    fn only_scaled_stored_values_are_rounded() {
        let d = parse(b"<< /FontSize 45.83333 /HorizontalScale 0.33333 /VerticalScale 1.23456 /AutoLeading 1.23456 /SpaceAfter 27.08333 >>").unwrap();
        let s = char_style(&[], &d, &[], 0.24);
        assert_eq!(s.size_pt, 11.0);
        assert_eq!(s.horizontal_scale, 0.33333_f32);
        assert_eq!(s.vertical_scale, 1.23456_f32);
        let p = para_style(&[], &d, &LineSets::default(), 0.24);
        assert_eq!(p.space_after_pt, 6.5);
        assert_eq!(p.auto_leading, 1.23456_f32);
        // At 72 ppi (k = 1) four-decimal values are not rounded at all.
        let d = parse(b"<< /FontSize 512.0004 /HorizontalScale 512.0004 >>").unwrap();
        let s = char_style(&[], &d, &[], 1.0);
        assert_eq!(s.size_pt, 512.0004_f32);
        assert_eq!(s.horizontal_scale, 512.0004_f32);
    }

    #[test]
    fn real_face_names_keep_per_run_axes_when_a_custom_name_cannot_be_used() {
        use photocraft_doc::text::FontVariation;
        let name = "SplitVariable-Roman".to_string();
        for width in [72.5, 81.0] {
            let s = CharStyle {
                postscript_name: Some(name.clone()),
                variations: vec![FontVariation { axis: "wdth".into(), value: width }, FontVariation { axis: "wght".into(), value: 512.0 }],
                weight: 512,
                ..Default::default()
            };
            let encoded = style_sheet_data(&s, 0, 1.0);
            let back = char_style(&[], &encoded, std::slice::from_ref(&name), 1.0);
            assert_eq!(back.variations, s.variations);
            assert_eq!(back.weight, 512);
            assert_eq!(back.postscript_name, s.postscript_name);
        }
    }

    #[test]
    fn variation_overrides_win_over_stale_custom_postscript_and_follow_font_sheet() {
        use photocraft_doc::text::FontVariation;
        let stale_ps = "SplitVariable_512wght_72.5wdth".to_string();
        let s = CharStyle {
            postscript_name: Some(stale_ps.clone()),
            variations: vec![FontVariation { axis: "wdth".into(), value: 81.0 }],
            weight: 512,
            ..Default::default()
        };
        let encoded = style_sheet_data(&s, 0, 1.0);
        assert!(encoded.get(VARIATION_OVERRIDES).is_some(), "non-empty variations serialize even when postscript_name parses");
        let back = char_style(&[], &encoded, std::slice::from_ref(&stale_ps), 1.0);
        assert_eq!(back.variations, vec![FontVariation { axis: "wght".into(), value: 512.0 }, FontVariation { axis: "wdth".into(), value: 81.0 }]);

        // Inherited `Font` reads `PhotoCraftVariations` from the base sheet that supplied `Font`,
        // while a run naming a different `Font` does not inherit the base font's overrides.
        let fonts = vec!["SplitVariable-Roman".to_string(), "OtherFont-Regular".to_string()];
        let base_sheet = style_sheet_data(
            &CharStyle {
                postscript_name: Some(fonts[0].clone()),
                variations: vec![FontVariation { axis: "wdth".into(), value: 84.0 }, FontVariation { axis: "wght".into(), value: 620.0 }],
                weight: 620,
                ..Default::default()
            },
            0,
            1.0,
        );
        let inherited_run = parse(b"<< /FontSize 18.0 >>").unwrap();
        let inherited = char_style(&[Some(&base_sheet)], &inherited_run, &fonts, 1.0);
        assert_eq!(inherited.postscript_name.as_deref(), Some("SplitVariable-Roman"));
        assert_eq!(inherited.weight, 620);
        assert_eq!(inherited.variations, vec![FontVariation { axis: "wdth".into(), value: 84.0 }, FontVariation { axis: "wght".into(), value: 620.0 }]);

        let other_font_run = parse(b"<< /Font 1 /FontSize 18.0 >>").unwrap();
        let other = char_style(&[Some(&base_sheet)], &other_font_run, &fonts, 1.0);
        assert_eq!(other.postscript_name.as_deref(), Some("OtherFont-Regular"));
        assert!(other.variations.is_empty(), "base font overrides must not leak onto a run naming a different font: {:?}", other.variations);

        // A run or named sheet without `Font` still applies its own `PhotoCraftVariations`
        // on top of the inherited `Font`.
        let axes_only_run = parse(b"<< /PhotoCraftVariations [ [ (wdth) 79.0 ] ] >>").unwrap();
        let overridden = char_style(&[Some(&base_sheet)], &axes_only_run, &fonts, 1.0);
        assert_eq!(overridden.postscript_name.as_deref(), Some("SplitVariable-Roman"));
        assert_eq!(overridden.variations, vec![FontVariation { axis: "wdth".into(), value: 79.0 }]);
    }

    /// Major 3 Security: sharing a large `PhotoCraftVariations` sheet across many runs must stay
    /// bounded by `MAX_LAYER_VARIATIONS` across the whole layer rather than multiplying per run.
    #[test]
    fn shared_variation_sheet_across_many_runs_obeys_layer_wide_budget() {
        let mut axes_entries = Vec::new();
        for i in 0..256usize {
            let tag = format!("a{i:03}");
            axes_entries.push(E::Array(vec![E::String(tag), E::Real(100.0 + i as f64)]));
        }
        let normal_sheet = E::Dict(vec![
            ("Name".into(), E::String("Normal".into())),
            (
                "StyleSheetData".into(),
                E::Dict(vec![("Font".into(), E::Int(0)), ("FontSize".into(), E::Real(24.0)), (VARIATION_OVERRIDES.into(), E::Array(axes_entries))]),
            ),
        ]);
        let run_count = 200usize;
        let text: String = "x".repeat(run_count);
        let run_array: Vec<E> = (0..run_count)
            .map(|i| E::Dict(vec![("StyleSheet".into(), E::Dict(vec![("StyleSheetData".into(), E::Dict(vec![("Tracking".into(), E::Int(i as i64))]))]))]))
            .collect();
        let run_lengths: Vec<E> = vec![E::Int(1); run_count];
        let ed = E::Dict(vec![
            (
                "EngineDict".into(),
                E::Dict(vec![
                    ("Editor".into(), E::Dict(vec![("Text".into(), E::String(format!("{text}\r")))])),
                    ("StyleRun".into(), E::Dict(vec![("RunArray".into(), E::Array(run_array)), ("RunLengthArray".into(), E::Array(run_lengths))])),
                ]),
            ),
            (
                "ResourceDict".into(),
                E::Dict(vec![
                    ("FontSet".into(), E::Array(vec![E::Dict(vec![("Name".into(), E::String("SharedVar-Regular".into()))])])),
                    ("StyleSheetSet".into(), E::Array(vec![normal_sheet])),
                    ("TheNormalStyleSheet".into(), E::Int(0)),
                ]),
            ),
        ]);
        let raw = crate::engine_data::write(&ed);
        let tx = Descriptor::new("TxLr").with("EngineData", D::RawData(raw));
        let tysh = write_tysh(&TySh { transform: Affine::IDENTITY, text: tx, warp: None, bounds: [0.0; 4] }).unwrap();
        let layer = text_layer_from_tysh(&tysh, 72.0).expect("layer parses");
        let total_stored: usize = layer.char_runs().iter().map(|r| r.style.variations.len()).sum();
        assert!(total_stored <= import::MAX_LAYER_VARIATIONS, "total stored variations {total_stored} exceeded cap {}", import::MAX_LAYER_VARIATIONS);
        assert!(total_stored > 0, "early runs still receive overrides up to the cap");
    }

    /// #9470: `BaselineDirection` sets vertical type's roman text upright (1, what Photoshop's
    /// Vertical Type tool writes in the run) or rotated (2); a run without one takes the style
    /// sheet's (Photoshop's default sheet says 2). It is written back.
    #[test]
    fn baseline_direction_round_trips() {
        let sheet = parse(b"<< /BaselineDirection 2 >>").unwrap();
        let upright = parse(b"<< /BaselineDirection 1 >>").unwrap();
        assert!(!char_style(&[Some(&sheet)], &upright, &[], 1.0).rotate_roman, "the run's own value wins");
        let plain = parse(b"<< /FontSize 24.0 >>").unwrap();
        assert!(char_style(&[Some(&sheet)], &plain, &[], 1.0).rotate_roman, "else the sheet's");
        assert!(!char_style(&[], &plain, &[], 1.0).rotate_roman, "none at all: upright");
        for rotate in [false, true] {
            let s = CharStyle { rotate_roman: rotate, ..Default::default() };
            let data = style_sheet_data(&s, 0, 1.0);
            assert_eq!(data.get("BaselineDirection").and_then(E::as_i64), Some(if rotate { 2 } else { 1 }));
            assert_eq!(char_style(&[Some(&sheet)], &data, &[], 1.0).rotate_roman, rotate);
        }
    }

    /// #32330: tsume is saved, a run's own 0 wins over its sheet's value, and a value outside 0 to 1 is brought inside.
    #[test]
    fn tsume_round_trips() {
        let sheet = parse(b"<< /Tsume .5 >>").unwrap();
        for tsume in [0.0, 0.6] {
            let data = style_sheet_data(&CharStyle { tsume, ..Default::default() }, 0, 1.0);
            assert_eq!(char_style(&[Some(&sheet)], &data, &[], 1.0).tsume, tsume);
        }
        for (hostile, read) in [("7", 1.0), ("-3", 0.0), ("nan", 0.0)] {
            let d = parse(format!("<< /Tsume {hostile} >>").as_bytes()).unwrap();
            assert_eq!(char_style(&[], &d, &[], 1.0).tsume, read, "{hostile}");
        }
    }

    /// #5645: `FontBaseline` (1 superscript, 2 subscript) is read and written back.
    #[test]
    fn font_baseline_round_trips() {
        use photocraft_doc::text::FontBaseline;
        let d = parse(b"<< /FontBaseline 2 >>").unwrap();
        assert_eq!(char_style(&[], &d, &[], 1.0).baseline, FontBaseline::Subscript);
        let d = parse(b"<< /FontBaseline 1 >>").unwrap();
        assert_eq!(char_style(&[], &d, &[], 1.0).baseline, FontBaseline::Superscript);
        let s = CharStyle { baseline: FontBaseline::Subscript, ..Default::default() };
        let back = char_style(&[], &style_sheet_data(&s, 0, 1.0), &[], 1.0);
        assert_eq!(back.baseline, FontBaseline::Subscript);
    }

    #[test]
    fn area_path_that_is_not_finite_saves_as_point_text() {
        let path = photocraft_doc::vector::Path::new(vec![photocraft_doc::vector::Subpath::polygon(&[(0.0, 0.0), (f64::NAN, 0.0), (10.0, f64::INFINITY)])]);
        let layer = TextLayer {
            text: "x".into(),
            runs: vec![TextRun { len: 1, style: CharStyle { size_pt: 12.0, ..Default::default() } }],
            shape: TextShape::Area { path },
            ..Default::default()
        };
        let out = String::from_utf8_lossy(&crate::engine_data::write(&build_engine_data(&layer, None, 72.0))).into_owned();
        assert!(out.contains("/PointBase") && !out.contains("/BoxBounds"), "{out}");
        assert!(!out.to_ascii_lowercase().contains("nan") && !out.to_ascii_lowercase().contains("inf"), "{out}");
        let t = parse_tysh(&build_tysh(&layer, 72.0, None).unwrap()).unwrap();
        for key in ["bounds", "boundingBox"] {
            let Some(D::Descriptor(d)) = t.text.get(key) else { panic!("no {key}") };
            for side in ["Left", "Top ", "Rght", "Btom"] {
                assert!(matches!(d.get(side), Some(D::UnitFloat { value, .. }) if value.is_finite()), "{key} {side}: {:?}", d.get(side));
            }
        }
    }

    #[test]
    fn warp_values_beyond_f32_clamp_to_the_warp_range() {
        let warp = Descriptor::new("warp")
            .with("warpStyle", enumv("warpStyle", "warpArc"))
            .with("warpValue", D::Double(1e39))
            .with("warpPerspective", D::Double(-1e39))
            .with("warpPerspectiveOther", D::Double(250.0))
            .with("warpRotate", enumv("Ornt", "Hrzn"));
        let tysh = write_tysh(&TySh { transform: Affine::IDENTITY, text: Descriptor::new("TxLr"), warp: Some(warp), bounds: [0.0; 4] }).unwrap();
        let w = text_layer_from_tysh(&tysh, 72.0).and_then(|l| l.warp).unwrap();
        assert_eq!((w.value, w.horizontal_distortion, w.vertical_distortion), (100.0, -100.0, 100.0));
    }

    #[test]
    fn infinite_dpi_does_not_write_a_zero_size() {
        let layer =
            TextLayer { text: "x".into(), runs: vec![TextRun { len: 1, style: CharStyle { size_pt: 12.0, ..Default::default() } }], ..Default::default() };
        let out = String::from_utf8_lossy(&crate::engine_data::write(&build_engine_data(&layer, None, f32::INFINITY))).into_owned();
        assert!(out.contains("/FontSize 12.0"), "{out}");
    }
}
