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

mod build;
mod edit;
mod import;

#[cfg(test)]
pub(crate) use build::font_entry;
pub use build::{MAX_TEXT_INDEX, Txt2Error, build_engine_data, build_txt2, build_txt2_at, build_tysh, needs_txt2};
pub(crate) use build::{font_set, paragraph_properties, style_sheet_data};
pub use edit::{set_text_index, text_index, txt2_object_count};
#[cfg(test)]
use import::MAX_ENGINE_RUNS;
pub use import::{
    OPENTYPE_KEYS, TXT2_FEATURES, TXT2_STYLISTIC_SETS, apply_txt2, apply_txt2_frame, apply_txt2_path, parse_txt2, refine_legacy_point_origin,
    text_layer_from_tysh,
};
pub(crate) use import::{arr_f, char_style, para_style, postscript_for, utf16_to_byte_lengths};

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
        assert_eq!(para_style(&[], &d, 1.0).start_indent_pt, 0.0);
        let d = parse(b"<< /FontSize 24.0 >>").unwrap();
        assert_eq!(char_style(&[], &d, &[], 1.0).size_pt, 24.0);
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

#[cfg(test)]
mod paragraph_run_tests {
    use super::*;

    fn layer(text: &str, shape: TextShape) -> TextLayer {
        TextLayer {
            text: text.into(),
            runs: vec![TextRun { len: text.len(), style: CharStyle { size_pt: 12.0, ..Default::default() } }],
            paragraphs: vec![ParagraphRun { len: text.len(), style: ParagraphStyle { align: TextAlign::Center, ..Default::default() } }],
            shape,
            ..Default::default()
        }
    }

    fn paragraph_runs(layer: &TextLayer) -> (Vec<i64>, Vec<E>) {
        let e = build_engine_data(layer, None, 72.0);
        let lens = e.path(&["EngineDict", "ParagraphRun", "RunLengthArray"]).and_then(E::as_array).unwrap().iter().map(|n| n.as_i64().unwrap()).collect();
        let sheets = e.path(&["EngineDict", "ParagraphRun", "RunArray"]).and_then(E::as_array).unwrap().to_vec();
        (lens, sheets)
    }

    fn para(len: usize, align: TextAlign) -> ParagraphRun {
        ParagraphRun { len, style: ParagraphStyle { align, ..Default::default() } }
    }

    /// The written lengths, after checking they cover the text and its terminal `\r` in UTF-16
    /// units with no empty run, and that the text reads back unchanged.
    fn checked_runs(l: &TextLayer) -> Vec<i64> {
        let (lens, sheets) = paragraph_runs(l);
        assert_eq!(lens.len(), sheets.len());
        assert!(lens.iter().all(|&n| n > 0), "{lens:?}");
        assert_eq!(lens.iter().sum::<i64>(), l.text.encode_utf16().count() as i64 + 1);
        let back = text_layer_from_tysh(&build_tysh(l, 72.0, None).unwrap(), 72.0).unwrap();
        assert_eq!(back.text.replace('\r', "\n"), l.text.replace('\r', "\n"));
        lens
    }

    /// Each paragraph's alignment: the paragraph run at its start, as layout picks it.
    fn model_aligns(l: &TextLayer) -> Vec<TextAlign> {
        let runs = l.paragraph_runs();
        let starts = std::iter::once(0).chain(l.text.match_indices(['\n', '\r']).map(|(i, _)| i + 1));
        starts
            .map(|s| {
                let mut at = 0;
                runs.iter().find(|r| {
                    at += r.len;
                    s < at
                })
            })
            .map(|r| r.or(runs.last()).unwrap().style.align)
            .collect()
    }

    fn read_back_aligns(l: &TextLayer) -> Vec<TextAlign> {
        model_aligns(&text_layer_from_tysh(&build_tysh(l, 72.0, None).unwrap(), 72.0).unwrap())
    }

    /// #12420: a run spanning several paragraphs is written as one paragraph run per paragraph,
    /// as Photoshop writes it, or Photoshop joins the lines when the text is edited.
    #[test]
    fn multi_paragraph_text_writes_one_paragraph_run_per_paragraph() {
        let boxed = TextShape::Box { x: 0.0, y: 0.0, width: 200.0, height: 100.0 };
        for text in ["Line one\nLine two\nLine three", "Line one\rLine two\rLine three"] {
            for shape in [TextShape::Point, boxed.clone()] {
                let l = layer(text, shape);
                let (lens, sheets) = paragraph_runs(&l);
                assert_eq!(lens, [9, 9, 11]);
                assert_eq!(sheets.len(), 3);
                assert!(sheets.iter().all(|s| s.get("ParagraphSheet").is_some() && *s == sheets[0]), "{sheets:?}");
                // Read back: same text, every paragraph keeps its style.
                let back = text_layer_from_tysh(&build_tysh(&l, 72.0, None).unwrap(), 72.0).unwrap();
                assert_eq!(back.text.replace('\r', "\n"), text.replace('\r', "\n"));
                assert_eq!(back.paragraphs.len(), 3);
                assert!(back.paragraphs.iter().all(|p| p.style.align == TextAlign::Center));
            }
        }
    }

    /// Past the importer's run limit, one run per paragraph would drop later styles on reopen;
    /// the model's runs are written as they are instead.
    #[test]
    fn paragraph_runs_over_the_import_limit_keep_every_style() {
        let first = "x\n".repeat(MAX_ENGINE_RUNS);
        let mut l = layer(&format!("{first}last"), TextShape::Point);
        l.paragraphs = vec![para(first.len(), TextAlign::Center), para(4, TextAlign::Right)];
        let (lens, sheets) = paragraph_runs(&l);
        assert_eq!(lens, [2 * MAX_ENGINE_RUNS as i64, 5]);
        assert_eq!(sheets.len(), 2);
        let back = text_layer_from_tysh(&build_tysh(&l, 72.0, None).unwrap(), 72.0).unwrap();
        assert_eq!(back.paragraphs.len(), 2);
        assert_eq!(back.paragraphs.first().map(|p| p.style.align), Some(TextAlign::Center));
        assert_eq!(back.paragraphs.last().map(|p| p.style.align), Some(TextAlign::Right));
    }

    /// Every paragraph's own run, each with its sheet, can take the block past its size cap well
    /// before the run limit: just under the cap every paragraph still gets its own run; past it
    /// the model's runs are written instead, so the layer is still written as type.
    #[test]
    fn paragraph_runs_past_the_size_cap_keep_the_layer_writable() {
        let multi = |n: usize| {
            let first = "x\n".repeat(n);
            let mut l = layer(&format!("{first}last"), TextShape::Point);
            l.paragraphs = vec![para(first.len(), TextAlign::Center), para(4, TextAlign::Right)];
            l
        };
        let under = multi(24_000);
        let bytes = build_tysh(&under, 72.0, None).expect("under the cap");
        assert!(bytes.len() > envelope::MAX_BYTES / 10 * 9, "{} bytes is not near the cap", bytes.len());
        let back = text_layer_from_tysh(&bytes, 72.0).unwrap();
        assert_eq!(back.paragraphs.len(), 24_001);
        assert_eq!(back.paragraphs.first().map(|p| p.style.align), Some(TextAlign::Center));
        assert_eq!(back.paragraphs.last().map(|p| p.style.align), Some(TextAlign::Right));

        let over = multi(30_000);
        assert!(ed::write(&build_engine_data(&over, None, 72.0)).len() > envelope::MAX_BYTES);
        let back = text_layer_from_tysh(&build_tysh(&over, 72.0, None).expect("falls back under the cap"), 72.0).unwrap();
        assert_eq!(back.text.replace('\r', "\n"), over.text);
        assert_eq!(back.paragraphs.len(), 2);
        assert_eq!(back.paragraphs.first().map(|p| p.style.align), Some(TextAlign::Center));
        assert_eq!(back.paragraphs.last().map(|p| p.style.align), Some(TextAlign::Right));
    }

    #[test]
    fn single_paragraph_text_writes_one_paragraph_run() {
        let l = layer("Line one", TextShape::Point);
        assert_eq!(checked_runs(&l), [9]);
        assert_eq!(paragraph_runs(&l).1.len(), 1);
    }

    #[test]
    fn trailing_break_writes_a_final_empty_paragraph_run() {
        let l = layer("Line one\n", TextShape::Point);
        assert_eq!(checked_runs(&l), [9, 1]);
        assert_eq!(paragraph_runs(&l).1.len(), 2);
    }

    #[test]
    fn breaks_and_empty_text_write_no_empty_runs() {
        assert_eq!(checked_runs(&layer("a\n\nb", TextShape::Point)), [2, 1, 2]);
        assert_eq!(checked_runs(&layer("a\nb\rc", TextShape::Point)), [2, 2, 2]);
        assert_eq!(checked_runs(&layer("", TextShape::Point)), [1]);
    }

    /// Two model paragraphs, each spanning two lines: sheets follow them in order.
    #[test]
    fn differently_aligned_paragraphs_keep_their_order() {
        let mut l = layer("a\nb\nc\nd", TextShape::Point);
        l.paragraphs = vec![para(4, TextAlign::Center), para(3, TextAlign::Right)];
        assert_eq!(checked_runs(&l), [2, 2, 2, 2]);
        let (_, sheets) = paragraph_runs(&l);
        assert!(sheets[0] == sheets[1] && sheets[2] == sheets[3] && sheets[1] != sheets[2], "{sheets:?}");
        assert_eq!(read_back_aligns(&l), [TextAlign::Center, TextAlign::Center, TextAlign::Right, TextAlign::Right]);
    }

    /// A model run starting mid-line: the rest of that line stays with the run the line started
    /// in (whose style it shows), so no written run spans a break.
    #[test]
    fn paragraph_starting_mid_line_writes_no_run_across_a_break() {
        let mut l = layer("one\ntwo\nthree\nfour", TextShape::Point);
        // "one\nt" | "wo\nthree\nfour"
        l.paragraphs = vec![para(5, TextAlign::Center), para(13, TextAlign::Right)];
        assert_eq!(checked_runs(&l), [4, 4, 6, 5]);
        let (_, sheets) = paragraph_runs(&l);
        assert!(sheets[0] == sheets[1] && sheets[2] == sheets[3] && sheets[1] != sheets[2], "{sheets:?}");
        let aligns = [TextAlign::Center, TextAlign::Center, TextAlign::Right, TextAlign::Right];
        assert_eq!(model_aligns(&l), aligns);
        assert_eq!(read_back_aligns(&l), aligns);
    }

    /// Lengths are UTF-16 units, not bytes.
    #[test]
    fn multibyte_paragraphs_write_utf16_lengths() {
        let first = "héllo 😀\nwörld\n";
        let mut l = layer(&format!("{first}日本語"), TextShape::Point);
        l.paragraphs = vec![para(first.len(), TextAlign::Center), para("日本語".len(), TextAlign::Right)];
        assert_eq!(checked_runs(&l), [9, 6, 4]);
        assert_eq!(read_back_aligns(&l), [TextAlign::Center, TextAlign::Center, TextAlign::Right]);
        // Mid-line inside multibyte text too: "héllo 😀\nwö" | "rld\n日本語".
        l.paragraphs = vec![para(first.len() - 4, TextAlign::Center), para(4 + "日本語".len(), TextAlign::Right)];
        assert_eq!(checked_runs(&l), [9, 6, 4]);
        assert_eq!(read_back_aligns(&l), [TextAlign::Center, TextAlign::Center, TextAlign::Right]);
    }
}
