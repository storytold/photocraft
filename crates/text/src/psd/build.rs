use super::edit::{
    EditObjectError, ParaPlan, ParaRefitSpan, RefitError, TEMPLATE_NODES, all_copies_fit, compact, copies_fit_plus, edited_object_with_paras, fits, is_stub,
    names_one_frame, new_object, pad_frames, refit_selected_para_runs, td_edited_object, with_modes,
};
use super::import::{
    DYNAMIC_LAYOUTS, DYNAMIC_POSITIONS, DYNAMIC_PREFIX, OPENTYPE_KEYS, TXT2_FEATURES, TXT2_STYLISTIC_SETS, TXT2_TSUME, dynamic_text, kern_units, manual,
    object_frame, pair_runs, parse_txt2, postscript_for, real, round_stored_pt,
};
use super::line_sets::{self, LineSets, Txt2Sets};
use super::{
    AntiAlias, Caps, CharStyle, Color, ColorMode, D, Descriptor, E, FontBaseline, Id, Kerning, Orientation, ParagraphStyle, TextAlign, TextLayer, TextShape,
    TySh, UnicodeString, dnum, ed, engine_data, enum_value, enumv, parse_tysh, write_tysh,
};
use photocraft_doc::text::{DynamicLayout, DynamicText};

/// A fill colour as EngineData and `Txt2` store it: the colour type (0 gray, 1 RGB, 2 CMYK) and
/// its values, alpha first.
fn fill_color(c: &Color) -> (i64, Vec<E>) {
    match c.mode {
        ColorMode::Cmyk => (2, vec![real(c.alpha), real(c.c[0]), real(c.c[1]), real(c.c[2]), real(c.c[3])]),
        ColorMode::Grayscale => (0, vec![real(c.alpha), real(c.c[0])]),
        _ => {
            let [r, g, b] = c.to_rgb();
            (1, vec![real(c.alpha), real(r), real(g), real(b)])
        }
    }
}

/// `tag` as Photoshop's on/off flag for it: the style's first entry for the tag, on at value 1 (the
/// first alternate). A character's own alternate (`import::txt2_alternate`), which Photoshop keeps
/// apart from the flags, follows that entry, so it never decides the flag. `None` when the style
/// doesn't set the feature. `calt` is drawn, so on, at any value but 0.
fn flag_feature(s: &CharStyle, tag: &str) -> Option<bool> {
    s.features.iter().find(|f| f.tag == tag).map(|f| f.value == 1 || (tag == "calt" && f.value > 0))
}

fn scaled(v: f32, k: f32) -> E {
    if k == 1.0 { real(v) } else { E::Real(round_stored_pt(f64::from(v)) / f64::from(k)) }
}

pub(crate) fn style_sheet_data(s: &CharStyle, font: usize, k: f32) -> E {
    let (color_type, values) = fill_color(&s.color);
    let mut opentype: Vec<(String, E)> =
        OPENTYPE_KEYS.iter().filter(|(_, tag)| flag_feature(s, tag) == Some(true)).map(|(key, _)| (key.to_string(), E::Bool(true))).collect();
    let mut dict = vec![
        ("Font".into(), E::Int(font as i64)),
        ("FontSize".into(), scaled(s.size_pt, k)),
        ("FauxBold".into(), E::Bool(s.faux_bold)),
        ("FauxItalic".into(), E::Bool(s.faux_italic)),
        ("AutoLeading".into(), E::Bool(s.leading_pt.is_none())),
        ("Leading".into(), scaled(s.leading_pt.unwrap_or(0.0), k)),
        ("HorizontalScale".into(), real(s.horizontal_scale)),
        ("VerticalScale".into(), real(s.vertical_scale)),
        ("Tracking".into(), E::Int(s.tracking.round() as i64)),
        ("Tsume".into(), real(s.tsume)),
        ("AutoKerning".into(), E::Bool(s.kerning != Kerning::Off)),
        ("Kerning".into(), E::Int(kern_units(s.kern))),
        ("BaselineShift".into(), scaled(s.baseline_shift_pt, k)),
        (
            "FontCaps".into(),
            E::Int(match s.caps {
                Caps::Normal => 0,
                Caps::SmallCaps => 1,
                Caps::AllCaps => 2,
            }),
        ),
        (
            "FontBaseline".into(),
            E::Int(match s.baseline {
                FontBaseline::Normal => 0,
                FontBaseline::Superscript => 1,
                FontBaseline::Subscript => 2,
            }),
        ),
        ("BaselineDirection".into(), E::Int(if s.rotate_roman { 2 } else { 1 })),
        ("Underline".into(), E::Bool(s.underline)),
        ("Strikethrough".into(), E::Bool(s.strikethrough)),
        ("Ligatures".into(), E::Bool(s.ligatures)),
        ("DLigatures".into(), E::Bool(s.discretionary_ligatures)),
        // Photopea lays out edited text without painting it unless its fill is enabled.
        ("FillFlag".into(), E::Bool(true)),
        ("FillColor".into(), E::Dict(vec![("Type".into(), E::Int(color_type)), ("Values".into(), E::Array(values))])),
    ];
    dict.append(&mut opentype);
    E::Dict(dict)
}

fn paragraph_justification(align: TextAlign) -> i64 {
    match align {
        TextAlign::Left => 0,
        TextAlign::Right => 1,
        TextAlign::Center => 2,
        TextAlign::JustifyLeft => 3,
        TextAlign::JustifyRight => 4,
        TextAlign::JustifyCenter => 5,
        TextAlign::JustifyAll => 6,
    }
}

pub(crate) fn paragraph_properties(p: &ParagraphStyle, k: f32) -> E {
    let mut items = vec![
        ("Justification".into(), E::Int(paragraph_justification(p.align))),
        ("FirstLineIndent".into(), scaled(p.first_line_indent_pt, k)),
        ("StartIndent".into(), scaled(p.start_indent_pt, k)),
        ("EndIndent".into(), scaled(p.end_indent_pt, k)),
        ("SpaceBefore".into(), scaled(p.space_before_pt, k)),
        ("SpaceAfter".into(), scaled(p.space_after_pt, k)),
        ("AutoHyphenate".into(), E::Bool(p.hyphenate)),
        ("HyphenatedWordSize".into(), E::Int(i64::from(p.hyphenate_word_size))),
        ("PreHyphen".into(), E::Int(i64::from(p.hyphenate_after_first))),
        ("PostHyphen".into(), E::Int(i64::from(p.hyphenate_before_last))),
        ("ConsecutiveHyphens".into(), E::Int(i64::from(p.hyphenate_limit))),
        ("Zone".into(), real(p.hyphenation_zone)),
        ("AutoLeading".into(), real(p.auto_leading)),
        ("LeadingType".into(), E::Int(0)),
        ("Hanging".into(), E::Bool(p.hanging_punctuation)),
    ];
    items.extend(super::spacing::engine_items(p));
    E::Dict(items)
}

/// EngineData's default paragraph adjustments (`Axis` + `XY`), as Photoshop writes on every
/// `ParagraphRun` entry and in `ParagraphRun /DefaultRunData`.
fn default_paragraph_adjustments() -> E {
    E::Dict(vec![("Axis".into(), E::Array(vec![real(1.0), real(0.0), real(1.0)])), ("XY".into(), E::Array(vec![real(0.0), real(0.0)]))])
}

pub(super) fn utf16_len(s: &str) -> i64 {
    s.encode_utf16().count() as i64
}

pub(crate) fn font_entry(name: &str) -> E {
    E::Dict(vec![("Name".into(), E::String(name.into())), ("Script".into(), E::Int(0)), ("FontType".into(), E::Int(1)), ("Synthetic".into(), E::Int(0))])
}

/// Keep imported font metadata while retaining the requested font indices. New fonts use
/// the normal defaults; duplicate records are consumed once before reusing the first match.
pub(crate) fn font_set(names: &[String], original: Option<&E>) -> E {
    let entries = original.and_then(E::as_array).unwrap_or_default();
    // Keep a queue per name so differently ordered ResourceDict/DocumentResources do not
    // collapse distinct duplicate metadata. Each index leaves its queue at most once.
    let mut by_name = std::collections::HashMap::new();
    for (i, entry) in entries.iter().enumerate() {
        if let Some(name) = entry.get("Name").and_then(E::as_str) {
            let (_, available) = by_name.entry(name).or_insert_with(|| (i, std::collections::VecDeque::new()));
            available.push_back(i);
        }
    }
    let mut used = vec![false; entries.len()];
    E::Array(
        names
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let matches = |entry: &&E| entry.get("Name").and_then(E::as_str) == Some(name.as_str());
                let positional = entries.get(i).filter(matches).filter(|_| used.get(i) == Some(&false)).map(|_| i);
                let selected = positional.or_else(|| {
                    let (_, available) = by_name.get_mut(name.as_str())?;
                    while let Some(index) = available.pop_front() {
                        if used.get(index) == Some(&false) {
                            return Some(index);
                        }
                    }
                    None
                });
                if let Some(index) = selected
                    && let Some(used) = used.get_mut(index)
                {
                    *used = true;
                }
                selected
                    .or_else(|| by_name.get(name.as_str()).map(|(first, _)| *first))
                    .and_then(|index| entries.get(index))
                    .cloned()
                    .unwrap_or_else(|| font_entry(name))
            })
            .collect(),
    )
}

/// The `Txt2` auto-kern mode of a style: 0 manual, 1 metrics, 2 optical — the values
/// [`apply_txt2`] maps back to [`Kerning`]. EngineData's `AutoKerning` can't say Metrics from
/// Optical, so the mode only lives in `Txt2`.
fn txt2_mode(s: &CharStyle) -> i64 {
    if manual(s) {
        0
    } else if s.kerning == Kerning::Optical {
        2
    } else {
        1
    }
}

/// `Txt2` style runs for `layer`: `(mode, UTF-16 length)` over the engine text (`\r` breaks and
/// the trailing `\r`, which takes the last run's mode), split where the auto-kern mode changes.
fn txt2_mode_runs(layer: &TextLayer) -> Vec<(i64, usize)> {
    let runs = layer.char_runs();
    let ed_text = format!("{}\r", layer.text.replace('\n', "\r"));
    let mut out: Vec<(i64, usize)> = Vec::new();
    let (mut ri, mut run_end) = (0usize, runs.first().map_or(0, |r| r.len));
    for (b, ch) in ed_text.char_indices() {
        while b >= run_end && ri + 1 < runs.len() {
            ri += 1;
            run_end = run_end.saturating_add(runs.get(ri).map_or(0, |r| r.len));
        }
        let mode = runs.get(ri).map_or(1, |r| txt2_mode(&r.style));
        match out.last_mut() {
            Some(last) if last.0 == mode => last.1 += ch.len_utf16(),
            _ => out.push((mode, ch.len_utf16())),
        }
    }
    out
}

/// The engine text of `layer` (`\r` breaks and the trailing `\r`) as `(character run, UTF-16
/// length)` spans: one per run that has text.
fn char_spans(layer: &TextLayer) -> Vec<(usize, i64)> {
    let runs = layer.char_runs();
    let ed_text = format!("{}\r", layer.text.replace('\n', "\r"));
    let mut spans: Vec<(usize, i64)> = Vec::new();
    let (mut ri, mut run_end) = (0usize, runs.first().map_or(0, |r| r.len));
    for (b, ch) in ed_text.char_indices() {
        while b >= run_end && ri + 1 < runs.len() {
            ri += 1;
            run_end = run_end.saturating_add(runs.get(ri).map_or(0, |r| r.len));
        }
        let n = ch.len_utf16() as i64;
        match spans.last_mut() {
            Some(last) if last.0 == ri => last.1 += n,
            _ => spans.push((ri, n)),
        }
    }
    spans
}

/// `Txt2` style runs for `layer`, one per character run: `base` (one of the file's style runs,
/// `<< /0 << /0 << /6 style >> >> /1 length >>`, every key Photoshop wrote) with its style set
/// from the run's own: font (`/0`, an index into `fonts`, the block's `/0 /1 /0` font list, which
/// a missing font is appended to), size (`/1`), faux bold and italic, leading, scales and tracking
/// (`/2`–`/8`, EngineData's order), tsume (`/36`), fill colour (`/53`), the OpenType keys and the auto-kern mode
/// (`/11`). Photoshop reads the character style from here rather than from EngineData, and quit
/// on a run holding only the auto-kern mode. `None` when `base` has no style dictionary or is
/// larger than a template may be (it is copied once per run).
fn txt2_style_runs(layer: &TextLayer, base: &E, fonts: &mut Vec<E>, dpi: f32, seed_empty: bool) -> Result<Option<Vec<E>>, Txt2Error> {
    if !matches!(base.path(&["0", "0", "6"]), Some(E::Dict(_))) || !fits(base, &mut { TEMPLATE_NODES }) {
        return Ok(None);
    }
    let k = if dpi.is_finite() && dpi > 0.0 { dpi / 72.0 } else { 1.0 };
    let runs = layer.char_runs();
    let spans = char_spans(layer);
    // A template too large to copy once per run is compacted rather than given up on: falling
    // back would keep the file's old style runs, so the edit would not reach the saved file.
    let compacted;
    // Each run can gain up to TXT2_ADDED_KEYS keys the template may lack (size, leading, features...).
    const TXT2_ADDED_KEYS: usize = 19;
    const TXT2_ADDED_KEY_BYTES: usize = 32;
    let base = if copies_fit_plus(base, spans.len(), TXT2_ADDED_KEYS, TXT2_ADDED_KEY_BYTES) {
        base
    } else {
        let Some(c) = compact(base, &["0", "0", "6"]).filter(|c| copies_fit_plus(c, spans.len(), TXT2_ADDED_KEYS, TXT2_ADDED_KEY_BYTES)) else {
            return Ok(None);
        };
        // The fill colour is written into the style's paint dictionary (`/53`): compacting must not
        // drop it, or the saved run would have no colour at all.
        let paint = ["0", "0", "6", "53"];
        if base.path(&paint).is_some() && c.path(&paint).is_none() {
            return Err(Txt2Error::FillColourDropped);
        }
        compacted = c;
        &compacted
    };
    let default = CharStyle::default();
    let mut out = Vec::with_capacity(spans.len());
    let mut looked_up = std::collections::HashMap::new();
    for (ri, n) in spans {
        let s = runs.get(ri).map_or(&default, |r| &r.style);
        let font = *looked_up.entry(postscript_for(s)).or_insert_with_key(|name| txt2_font(fonts, name, seed_empty));
        let mut run = base.clone();
        let Some(style) = run.get_mut("0").and_then(|r| r.get_mut("0")).and_then(|r| r.get_mut("6")) else { return Ok(None) };
        if let Some(font) = font {
            style.set("0", E::Int(font));
        }
        style.set("1", real(s.size_pt * k));
        style.set("2", E::Bool(s.faux_bold));
        style.set("3", E::Bool(s.faux_italic));
        style.set("4", E::Bool(s.leading_pt.is_none()));
        style.set("5", real(s.leading_pt.unwrap_or(0.0) * k));
        style.set("6", real(s.horizontal_scale));
        style.set("7", real(s.vertical_scale));
        style.set("8", E::Int(s.tracking.round() as i64));
        style.set(TXT2_TSUME, real(s.tsume));
        if let Some(paint @ E::Dict(_)) = style.get_mut("53").and_then(|p| p.get_mut("0")) {
            let (kind, values) = fill_color(&s.color);
            paint.set("0", E::Int(kind));
            paint.set("1", E::Array(values));
        }
        let feature = |tag: &str| flag_feature(s, tag);
        for (key, tag) in TXT2_FEATURES {
            style.set(key, E::Bool(feature(tag).unwrap_or(tag == "calt")));
        }
        let sets = (0..20).filter(|n| feature(&format!("ss{:02}", n + 1)) == Some(true)).fold(0i64, |m, n| m | 1 << n);
        style.set(TXT2_STYLISTIC_SETS, E::Int(sets));
        style.set("11", E::Int(txt2_mode(s)));
        run.set("1", E::Int(n));
        out.push(run);
    }
    Ok(Some(out))
}

/// Why [`build_txt2_at`] refused to write a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Txt2Error {
    /// A text style's fill-colour dictionary is too large to copy into each style run; writing the
    /// runs without it would lose the requested colour.
    FillColourDropped,
    /// Paragraph runs could not be refitted within the copy budget without discarding preserved
    /// paragraph data (such as list styles or unmodeled keys).
    ParagraphRunsNotRefitted,
    /// A paragraph run of the block is too large to copy once for each paragraph whose hyphenation
    /// settings differ inside it, or the runs would be more than the import reads; one paragraph's
    /// settings written over the whole run would be read back for the others.
    ParagraphRunTooLarge,
}

impl std::fmt::Display for Txt2Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::FillColourDropped => f.write_str("a text style's fill colour is too large to rewrite, so its style cannot be restyled"),
            Self::ParagraphRunsNotRefitted => f.write_str("paragraph runs are too large or malformed to refit without discarding preserved paragraph data"),
            Self::ParagraphRunTooLarge => f.write_str("the paragraph runs are too large or too many to split where the hyphenation settings change"),
        }
    }
}

impl std::error::Error for Txt2Error {}

/// One `(ParagraphStyle, UTF-16 length)` per `\r`-terminated paragraph of `layer`'s engine text.
fn txt2_paragraph_spans(layer: &TextLayer) -> Vec<(ParagraphStyle, i64)> {
    let paras = layer.paragraph_runs();
    let default = ParagraphStyle::default();
    let ed_text = format!("{}\r", layer.text.replace('\n', "\r"));
    let mut out = Vec::new();
    let mut byte_at = 0usize;
    let (mut pi, mut p_end) = (0usize, paras.first().map_or(0, |r| r.len));
    for para in ed_text.split_inclusive('\r') {
        while byte_at >= p_end && pi + 1 < paras.len() {
            pi += 1;
            p_end = p_end.saturating_add(paras.get(pi).map_or(0, |r| r.len));
        }
        let style = paras.get(pi).map_or_else(|| default.clone(), |r| r.style.clone());
        out.push((style, utf16_len(para)));
        byte_at = byte_at.saturating_add(para.len());
    }
    out
}

/// Parent paragraph sheet index (`/0 /0 /6`) for a fresh `Txt2` paragraph run: only emitted when
/// `prev` carries a non-empty `/0 /6 /0` `ParagraphSheetSet`, preferring the template's own sheet
/// index when in bounds and otherwise clamping to `1.min(len - 1)` so native or 1-sheet blocks
/// never write a dangling or out-of-bounds reference (#23731).
fn fresh_para_sheet_ref(prev: Option<&E>, template: Option<&E>) -> Option<i64> {
    let sheet_count = prev.and_then(|p| p.path(&["0", "6", "0"])).and_then(E::as_array).map(<[E]>::len).unwrap_or(0);
    if sheet_count == 0 {
        return None;
    }
    let from_template = template
        .and_then(|o| o.path(&["0", "5", "0"]).and_then(E::as_array))
        .and_then(<[E]>::first)
        .and_then(|r| r.path(&["0", "0", "6"]).and_then(E::as_i64))
        .filter(|&i| i >= 0 && usize::try_from(i).is_ok_and(|u| u < sheet_count));
    Some(from_template.unwrap_or_else(|| i64::try_from(1.min(sheet_count - 1)).unwrap_or(0)))
}

/// Clean `Txt2` paragraph runs (`/0 /5 /0`) built solely from `layer`'s paragraph styles, with
/// `/36 /nil` and `/37 0` so a new or duplicated layer never inherits a template object's list
/// style (`BulletSequenceGenerator`) or alignment (#23731).
fn fresh_txt2_para_runs(layer: &TextLayer, dpi: f32, para_sheet_ref: Option<i64>) -> Vec<E> {
    let k = if dpi.is_finite() && dpi > 0.0 { dpi / 72.0 } else { 1.0 };
    txt2_paragraph_spans(layer)
        .into_iter()
        .map(|(p, len)| {
            let props = E::Dict(vec![
                ("0".into(), E::Int(paragraph_justification(p.align))),
                ("1".into(), real(p.first_line_indent_pt * k)),
                ("2".into(), real(p.start_indent_pt * k)),
                ("3".into(), real(p.end_indent_pt * k)),
                ("4".into(), real(p.space_before_pt * k)),
                ("5".into(), real(p.space_after_pt * k)),
                ("7".into(), real(p.auto_leading)),
                ("8".into(), E::Int(0)),
                ("9".into(), E::Bool(p.hyphenate)),
                ("24".into(), E::Int(1)),
                ("29".into(), E::Bool(true)),
                ("36".into(), E::Name("nil".into())),
                ("37".into(), E::Int(0)),
            ]);
            let mut sheet = vec![("0".into(), E::String(String::new())), ("5".into(), props)];
            if let Some(sheet_ref) = para_sheet_ref {
                sheet.push(("6".into(), E::Int(sheet_ref)));
            }
            E::Dict(vec![("0".into(), E::Dict(vec![("0".into(), E::Dict(sheet))])), ("1".into(), E::Int(len))])
        })
        .collect()
}

/// Maps each pre-edit paragraph of `old_text` (`\r`-separated) to the index of the run in
/// `file_runs` (whose lengths live under `len_key`) covering that paragraph's starting UTF-16
/// offset. When `old_text` is absent, falls back to 1:1 run indices `(0..file_runs.len())`.
fn old_para_run_indices(old_text: Option<&str>, file_runs: &[E], len_key: &str) -> Vec<Option<usize>> {
    if file_runs.is_empty() {
        return Vec::new();
    }
    let Some(old_text) = old_text else {
        return (0..file_runs.len()).map(Some).collect();
    };
    let run_len = |i: usize| file_runs.get(i).and_then(|r| r.get(len_key)).and_then(E::as_i64).unwrap_or(0).max(0);
    let (mut fi, mut left) = (0usize, run_len(0));
    let mut srcs = Vec::new();
    for para in old_text.split_inclusive('\r') {
        while left == 0 && fi + 1 < file_runs.len() {
            fi += 1;
            left = run_len(fi);
        }
        srcs.push((left > 0).then_some(fi));
        let mut advance = utf16_len(para);
        while advance > 0 {
            if left == 0 {
                if fi + 1 < file_runs.len() {
                    fi += 1;
                    left = run_len(fi);
                } else {
                    break;
                }
            }
            let take = advance.min(left);
            advance -= take;
            left -= take;
        }
    }
    srcs
}

/// Groups consecutive `(ParagraphStyle, UTF-16 length)` spans that share both their
/// [`ParagraphStyle`] and the pre-edit source file run index covering their paragraph position in
/// `old_text` (or 1:1 when `old_text` is absent). Uniform merged runs stay merged instead of
/// exploding into one cloned run per paragraph while distinct file runs keep their own unmodeled
/// keys even when earlier paragraphs shrink or grow.
fn group_para_spans_for(
    old_text: Option<&str>,
    spans: Vec<(ParagraphStyle, i64)>,
    file_runs: &[E],
    len_key: &str,
) -> Vec<(ParagraphStyle, Option<usize>, i64)> {
    if file_runs.is_empty() {
        return spans.into_iter().map(|(style, len)| (style, None, len)).collect();
    }
    let old_srcs = old_para_run_indices(old_text, file_runs, len_key);
    let mut grouped: Vec<(ParagraphStyle, Option<usize>, i64)> = Vec::new();
    for (i, (style, len)) in spans.into_iter().enumerate() {
        // Existing paragraphs inherit the file run covering their original paragraph in `old_text`;
        // newly appended paragraphs (`i >= old_srcs.len()`) stay unmerged (`None` -> `runs.last()`).
        let src = old_srcs.get(i).copied().flatten();
        match grouped.last_mut() {
            Some((last_style, last_src, last_len)) if src.is_some() && *last_src == src && *last_style == style => {
                if let Some(sum) = last_len.checked_add(len) {
                    *last_len = sum;
                } else {
                    grouped.push((style, src, len));
                }
            }
            _ => grouped.push((style, src, len)),
        }
    }
    grouped
}

/// Converts grouped paragraph spans into `(source_run_index, utf16_len)` entries for
/// [`refit_selected_para_runs`], returning [`Txt2Error::ParagraphRunsNotRefitted`] on `usize`
/// overflow.
fn para_refit_plan(grouped: &[(ParagraphStyle, Option<usize>, i64)]) -> Result<Vec<ParaRefitSpan>, Txt2Error> {
    let mut plan = Vec::with_capacity(grouped.len());
    for &(_, src, n) in grouped {
        let len = usize::try_from(n).map_err(|_| Txt2Error::ParagraphRunsNotRefitted)?;
        plan.push((src, len));
    }
    Ok(plan)
}

/// Grouped `(source_run_index, utf16_len)` refit plan for `file_runs` (with lengths under
/// `len_key`) against `old_text` and `layer`'s paragraph styles. `Ok(None)` when `file_runs` is
/// absent or empty; returns [`Txt2Error::ParagraphRunsNotRefitted`] if a grouped length overflows
/// `usize`.
fn grouped_para_plan(old_text: Option<&str>, file_runs: Option<&[E]>, layer: &TextLayer, len_key: &str) -> Result<Option<Vec<ParaRefitSpan>>, Txt2Error> {
    let Some(runs) = file_runs.filter(|r| !r.is_empty()) else {
        return Ok(None);
    };
    let grouped = group_para_spans_for(old_text, txt2_paragraph_spans(layer), runs, len_key);
    Ok(Some(para_refit_plan(&grouped)?))
}

/// How [`sync_txt2_para_runs`] updates a `Txt2` object's `/5 /0` paragraph runs.
enum ParaSync {
    /// Repairing a viewless stub that already owned `/5` runs; keep and update those runs in place.
    StubRuns { runs: Vec<E>, old_text: Option<String>, drop_alternates: bool },
    /// Write clean defaults (`fresh_txt2_para_runs`), dropping template `/9` glyph alternates only
    /// when `drop_alternates` is set.
    Fresh { para_sheet_ref: Option<i64>, drop_alternates: bool },
    /// Existing edited object: update modeled paragraph properties in place.
    Edited,
    /// Unedited kept object: leave `/5` untouched.
    Keep,
}

impl ParaSync {
    fn choose(
        model: &E,
        stub_para: Option<(Vec<E>, Option<String>)>,
        is_fresh: bool,
        td_para_failed: bool,
        is_edited: bool,
        para_sheet_ref: Option<i64>,
    ) -> Self {
        if let Some((runs, old_text)) = stub_para {
            return Self::StubRuns { runs, old_text, drop_alternates: is_fresh };
        }
        let placeholder_para = td_para_failed && !is_fresh && model.path(&["5", "0"]).and_then(E::as_array).is_none_or(<[E]>::is_empty);
        if is_fresh || placeholder_para {
            Self::Fresh { para_sheet_ref, drop_alternates: is_fresh }
        } else if is_edited {
            Self::Edited
        } else {
            Self::Keep
        }
    }
}

/// Synchronizes a `Txt2` object's `/5 /0` paragraph runs with `layer` according to `mode` (#23731).
fn sync_txt2_para_runs(model: &mut E, layer: &TextLayer, dpi: f32, mode: ParaSync) -> Result<(), Txt2Error> {
    match mode {
        ParaSync::StubRuns { runs, old_text, drop_alternates } => {
            model.set("5", E::Dict(vec![("0".into(), E::Array(runs))]));
            if drop_alternates && let E::Dict(entries) = model {
                entries.retain(|(k, _)| k != "9");
            }
            update_txt2_para_runs(model, layer, dpi, old_text.as_deref())?;
        }
        ParaSync::Fresh { para_sheet_ref, drop_alternates } => {
            model.set("5", E::Dict(vec![("0".into(), E::Array(fresh_txt2_para_runs(layer, dpi, para_sheet_ref)))]));
            if drop_alternates && let E::Dict(entries) = model {
                entries.retain(|(k, _)| k != "9");
            }
        }
        ParaSync::Edited => {
            let old_text = model.get("0").and_then(E::as_str).map(str::to_owned);
            update_txt2_para_runs(model, layer, dpi, old_text.as_deref())?;
        }
        ParaSync::Keep => {}
    }
    Ok(())
}

/// Updates the modeled paragraph properties in an edited `Txt2` object's `/5 /0` runs while
/// keeping that object's own unmodeled keys. Consecutive paragraphs sharing `(ParagraphStyle,
/// pre_edit_source_run)` stay merged so uniform merged runs do not exceed the refit budget; if
/// refitting still fails, returns [`Txt2Error::ParagraphRunsNotRefitted`] rather than overwriting
/// existing paragraph data with clean defaults.
fn update_txt2_para_runs(model: &mut E, layer: &TextLayer, dpi: f32, old_text: Option<&str>) -> Result<(), Txt2Error> {
    let spans = txt2_paragraph_spans(layer);
    let Some(E::Array(runs)) = model.get_mut("5").and_then(|p| p.get_mut("0")) else { return Ok(()) };
    let grouped = group_para_spans_for(old_text, spans, runs, "1");
    let already_fits = runs.len() == grouped.len()
        && runs
            .iter()
            .enumerate()
            .zip(&grouped)
            .all(|((i, r), &(_, src, len))| matches!(r, E::Dict(_)) && src == Some(i) && r.get("1").and_then(E::as_i64) == Some(len));
    if !already_fits {
        let plan = para_refit_plan(&grouped)?;
        *runs = refit_selected_para_runs(runs, &plan, "1", |_| true).map_err(|_| Txt2Error::ParagraphRunsNotRefitted)?;
    }
    let k = if dpi.is_finite() && dpi > 0.0 { dpi / 72.0 } else { 1.0 };
    for (run, (p, _, _)) in runs.iter_mut().zip(grouped) {
        if !matches!(run.get("0"), Some(E::Dict(_))) {
            run.set("0", E::dict());
        }
        let Some(outer @ E::Dict(_)) = run.get_mut("0") else { continue };
        if !matches!(outer.get("0"), Some(E::Dict(_))) {
            outer.set("0", E::Dict(vec![("0".into(), E::String(String::new()))]));
        }
        let Some(sheet @ E::Dict(_)) = outer.get_mut("0") else { continue };
        if !matches!(sheet.get("5"), Some(E::Dict(_))) {
            sheet.set("5", E::dict());
        }
        let Some(props @ E::Dict(_)) = sheet.get_mut("5") else { continue };
        props.set("0", E::Int(paragraph_justification(p.align)));
        props.set("1", real(p.first_line_indent_pt * k));
        props.set("2", real(p.start_indent_pt * k));
        props.set("3", real(p.end_indent_pt * k));
        props.set("4", real(p.space_before_pt * k));
        props.set("5", real(p.space_after_pt * k));
        props.set("7", real(p.auto_leading));
        props.set("9", E::Bool(p.hyphenate));
    }
    Ok(())
}

/// Resolves paragraph property `key` on `sheet`, falling back through its `parent_key` chain in
/// `para_sheets` (entries optionally wrapped under `wrap_key`) and finally sheet `0` (Normal) if
/// not yet visited. Guarded against cycles and deep chains.
fn para_sheet_prop<'a>(sheet: Option<&'a E>, para_sheets: &'a [E], wrap_key: &str, props_key: &str, parent_key: &str, key: &str) -> Option<&'a E> {
    if let Some(v) = sheet.and_then(|s| s.get(props_key)).and_then(|p| p.get(key)) {
        return Some(v);
    }
    if para_sheets.is_empty() {
        return None;
    }
    const MAX_CHAIN: usize = 16;
    let mut visited = Vec::with_capacity(MAX_CHAIN + 1);
    let parent_idx = |s: &E| s.get(parent_key).and_then(E::as_i64).and_then(|i| usize::try_from(i).ok()).filter(|&i| i < para_sheets.len());
    let mut next = sheet.and_then(parent_idx);
    let mut tried_normal = false;
    loop {
        let idx = match next {
            Some(idx) if visited.len() < MAX_CHAIN && !visited.contains(&idx) => idx,
            _ => {
                if tried_normal || visited.contains(&0) {
                    return None;
                }
                tried_normal = true;
                0
            }
        };
        visited.push(idx);
        let entry = para_sheets.get(idx)?;
        let s = match entry.get(wrap_key) {
            Some(inner @ E::Dict(_)) => inner,
            _ if matches!(entry, E::Dict(_)) => entry,
            _ => return None,
        };
        if let Some(v) = s.get(props_key).and_then(|p| p.get(key)) {
            return Some(v);
        }
        next = parent_idx(s);
    }
}

/// Float tolerance for paragraph metrics: absorbs `f32` / DPI round-trip noise without swallowing
/// intentional sub-point edits (e.g. 0.1 pt at large indents such as 144 pt).
fn para_close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-4_f64.max(1e-6 * a.abs().max(b.abs()))
}

/// Whether one `Txt2` paragraph run agrees with `p` after resolving omitted properties through its
/// parent sheet chain in `para_sheets` (`/0 /6 /0`) and falling back to [`ParagraphStyle::default`].
/// This keeps unedited sparse runs (including ones inheriting non-default values from a paragraph
/// sheet) byte-identical while ensuring edits to any modeled key — including `auto_leading` (`/7`)
/// or `hyphenate` (`/9`) alone — invalidate the kept path and drop stale `/21` pen positions.
fn txt2_para_agrees(p: &ParagraphStyle, run: &E, para_sheets: &[E], k: f32) -> bool {
    let default = ParagraphStyle::default();
    let prop = |key: &str| para_sheet_prop(run.path(&["0", "0"]), para_sheets, "0", "5", "6", key);
    let num = |key: &str, fallback: f64| prop(key).and_then(E::as_f64).unwrap_or(fallback);
    let just = prop("0").and_then(E::as_i64).unwrap_or(0);
    let hyphenate = prop("9").and_then(E::as_bool).unwrap_or(default.hyphenate);
    just == paragraph_justification(p.align)
        && para_close(num("1", 0.0), f64::from(p.first_line_indent_pt * k))
        && para_close(num("2", 0.0), f64::from(p.start_indent_pt * k))
        && para_close(num("3", 0.0), f64::from(p.end_indent_pt * k))
        && para_close(num("4", 0.0), f64::from(p.space_before_pt * k))
        && para_close(num("5", 0.0), f64::from(p.space_after_pt * k))
        && para_close(num("7", f64::from(default.auto_leading)), f64::from(p.auto_leading))
        && hyphenate == p.hyphenate
}

/// Whether one legacy `Model /ParagraphRun` entry agrees with `p` after resolving omitted
/// properties through `DocumentResources /ParagraphSheetSet /Resources` (`para_sheets`) and
/// falling back to [`ParagraphStyle::default`].
fn td_para_agrees(p: &ParagraphStyle, run: &E, para_sheets: &[E], k: f32) -> bool {
    let default = ParagraphStyle::default();
    let prop = |key: &str| para_sheet_prop(run.path(&["RunData", "ParagraphSheet"]), para_sheets, "Resource", "Features", "Parent", key);
    let num = |key: &str, fallback: f64| prop(key).and_then(E::as_f64).unwrap_or(fallback);
    let just = prop("Justification").and_then(E::as_i64).unwrap_or(0);
    let hyphenate = prop("AutoHyphenate").and_then(E::as_bool).unwrap_or(default.hyphenate);
    just == paragraph_justification(p.align)
        && para_close(num("FirstLineIndent", 0.0), f64::from(p.first_line_indent_pt * k))
        && para_close(num("StartIndent", 0.0), f64::from(p.start_indent_pt * k))
        && para_close(num("EndIndent", 0.0), f64::from(p.end_indent_pt * k))
        && para_close(num("SpaceBefore", 0.0), f64::from(p.space_before_pt * k))
        && para_close(num("SpaceAfter", 0.0), f64::from(p.space_after_pt * k))
        && para_close(num("AutoLeading", f64::from(default.auto_leading)), f64::from(p.auto_leading))
        && hyphenate == p.hyphenate
}

/// Whether paragraph runs `file_runs` (with UTF-16 lengths under `len_key`) agree with `layer`'s
/// paragraph styles by `agrees`.
fn para_runs_match(layer: &TextLayer, file_runs: &[E], len_key: &str, agrees: impl Fn(&ParagraphStyle, &E) -> bool) -> bool {
    if file_runs.is_empty() {
        return true;
    }
    let spans = txt2_paragraph_spans(layer);
    let run_len = |i: usize| file_runs.get(i).and_then(|r| r.get(len_key)).and_then(E::as_i64).unwrap_or(0);
    let (mut fi, mut left) = (0usize, run_len(0));
    for (p, mut need) in spans {
        while need > 0 {
            while left <= 0 && fi + 1 < file_runs.len() {
                fi += 1;
                left = run_len(fi);
            }
            if let Some(run) = file_runs.get(fi)
                && !agrees(&p, run)
            {
                return false;
            }
            if left <= 0 {
                break;
            }
            let take = need.min(left);
            need -= take;
            left -= take;
        }
    }
    true
}

/// Whether the paragraph runs of a `Txt2` text model (`/5 /0`) agree with `layer`'s paragraph
/// styles.
fn txt2_para_matches(layer: &TextLayer, model: &E, para_sheets: &[E], dpi: f32) -> bool {
    let Some(file_runs) = model.path(&["5", "0"]).and_then(E::as_array) else { return true };
    let k = if dpi.is_finite() && dpi > 0.0 { dpi / 72.0 } else { 1.0 };
    para_runs_match(layer, file_runs, "1", |p, run| txt2_para_agrees(p, run, para_sheets, k))
}

/// [`txt2_para_matches`] for the older Photoshop's object at `/DocumentObjects /TextObjects`
/// (`entry`): its `Model /ParagraphRun /RunArray` runs hold named keys under `RunData
/// /ParagraphSheet /Features`, with the run length under `Length`.
fn td_para_matches(layer: &TextLayer, entry: &E, para_sheets: &[E], dpi: f32) -> bool {
    let Some(file_runs) = entry.path(&["Model", "ParagraphRun", "RunArray"]).and_then(E::as_array) else { return true };
    let k = if dpi.is_finite() && dpi > 0.0 { dpi / 72.0 } else { 1.0 };
    para_runs_match(layer, file_runs, "Length", |p, run| td_para_agrees(p, run, para_sheets, k))
}

/// `entry` (an object at `/DocumentObjects /TextObjects`) with its `Model /ParagraphRun` runs
/// updated from `layer`'s paragraph styles while keeping each run's unmodeled keys. `Ok(None)`
/// when the entry lacks an editable `RunData /ParagraphSheet` dictionary; returns
/// [`Txt2Error::ParagraphRunsNotRefitted`] when refitting editable runs exceeds the copy budget.
fn td_restyled_para(entry: &E, layer: &TextLayer, dpi: f32) -> Result<Option<E>, Txt2Error> {
    let Some(file_runs) = entry.path(&["Model", "ParagraphRun", "RunArray"]).and_then(E::as_array) else {
        return Ok(None);
    };
    if file_runs.is_empty() {
        return Ok(None);
    }
    let old_text = entry.path(&["Model", "Text"]).and_then(E::as_str);
    let grouped = group_para_spans_for(old_text, txt2_paragraph_spans(layer), file_runs, "Length");
    let td_editable =
        |run: &E| run.path(&["RunData", "ParagraphSheet"]).is_some_and(|s| matches!(s, E::Dict(_)) && matches!(s.get("Features"), None | Some(E::Dict(_))));
    let already_fits = file_runs.len() == grouped.len()
        && file_runs.iter().enumerate().zip(&grouped).all(|((i, r), &(_, src, len))| src == Some(i) && r.get("Length").and_then(E::as_i64) == Some(len));
    let mut out = if already_fits {
        file_runs.to_vec()
    } else {
        let plan = para_refit_plan(&grouped)?;
        match refit_selected_para_runs(file_runs, &plan, "Length", td_editable) {
            Ok(refitted) => refitted,
            Err(RefitError::BudgetExceeded) => return Err(Txt2Error::ParagraphRunsNotRefitted),
            Err(RefitError::Malformed) => return Ok(None),
        }
    };
    let k = if dpi.is_finite() && dpi > 0.0 { dpi / 72.0 } else { 1.0 };
    for (run, (p, _, _)) in out.iter_mut().zip(grouped) {
        let Some(sheet) = run.get_mut("RunData").and_then(|d| d.get_mut("ParagraphSheet")).filter(|s| matches!(s, E::Dict(_))) else {
            return Ok(None);
        };
        match sheet.get("Features") {
            Some(E::Dict(_)) => {}
            None => sheet.set("Features", E::dict()),
            Some(_) => return Ok(None),
        }
        let Some(features) = sheet.get_mut("Features") else { return Ok(None) };
        features.set("Justification", E::Int(paragraph_justification(p.align)));
        features.set("FirstLineIndent", real(p.first_line_indent_pt * k));
        features.set("StartIndent", real(p.start_indent_pt * k));
        features.set("EndIndent", real(p.end_indent_pt * k));
        features.set("SpaceBefore", real(p.space_before_pt * k));
        features.set("SpaceAfter", real(p.space_after_pt * k));
        features.set("AutoLeading", real(p.auto_leading));
        features.set("AutoHyphenate", E::Bool(p.hyphenate));
    }
    let mut entry = entry.clone();
    let Some(para_run) = entry.get_mut("Model").and_then(|m| m.get_mut("ParagraphRun")) else {
        return Ok(None);
    };
    para_run.set("RunArray", E::Array(out));
    Ok(Some(entry))
}

/// Whether the style runs of a `Txt2` text model (`/6 /0`) agree with `layer`'s character runs
/// on every key [`txt2_style_runs`] writes, the auto-kern mode aside ([`with_modes`] refits that
/// on its own): font (by name, through `fonts`, the block's font list), size, faux bold and
/// italic, leading, scales, tracking, fill colour and the OpenType keys. A key the file's run
/// lacks, or holds as another type, is no evidence of an edit and is skipped, so an unedited
/// save still gets the file's block back byte for byte (#2374); a key that disagrees means the
/// layer's style was edited since the file was written (#8415). The one absence that counts is the
/// Contextual Alternates flag `/20` of a layer with it off: a run without it reads back as on.
fn txt2_style_matches(layer: &TextLayer, model: &E, fonts: &[E], dpi: f32) -> bool {
    let Some(file_runs) = model.path(&["6", "0"]).and_then(E::as_array) else { return true };
    let k = if dpi.is_finite() && dpi > 0.0 { dpi / 72.0 } else { 1.0 };
    style_runs_match(layer, file_runs, "1", &["0", "0", "6"], |s, style| txt2_style_agrees(s, style, fonts, k))
}

/// [`txt2_style_matches`] for the older Photoshop's object at `/DocumentObjects /TextObjects`
/// (`entry`): its `Model /StyleRun /RunArray` runs hold the style under `RunData /StyleSheet
/// /Features`, named keys, with the run length under `Length`. `fonts` is the block's
/// `DocumentResources /FontSet /Resources`.
fn td_style_matches(layer: &TextLayer, entry: &E, fonts: &[E], dpi: f32) -> bool {
    let Some(file_runs) = entry.path(&["Model", "StyleRun", "RunArray"]).and_then(E::as_array) else { return true };
    let k = if dpi.is_finite() && dpi > 0.0 { dpi / 72.0 } else { 1.0 };
    style_runs_match(layer, file_runs, "Length", &["RunData", "StyleSheet", "Features"], |s, style| td_style_agrees(s, style, fonts, k))
}

/// Whether `file_runs` (a run array whose runs hold their length under `len_key` and their style
/// at `style_path`) agree, run for run over the layer's engine text, with the layer's character
/// runs by `agrees`. A run without a style dictionary says nothing.
fn style_runs_match(layer: &TextLayer, file_runs: &[E], len_key: &str, style_path: &[&str], agrees: impl Fn(&CharStyle, &E) -> bool) -> bool {
    let run_len = |i: usize| file_runs.get(i).and_then(|r| r.get(len_key)).and_then(E::as_i64).unwrap_or(0);
    let runs = layer.char_runs();
    let default = CharStyle::default();
    let ed_text = format!("{}\r", layer.text.replace('\n', "\r"));
    let (mut ri, mut run_end) = (0usize, runs.first().map_or(0, |r| r.len));
    let (mut fi, mut left) = (0usize, run_len(0));
    // Each (layer run, file run) pair is compared once, however long it is.
    let mut compared = None;
    for (b, ch) in ed_text.char_indices() {
        while b >= run_end && ri + 1 < runs.len() {
            ri += 1;
            run_end = run_end.saturating_add(runs.get(ri).map_or(0, |r| r.len));
        }
        while left <= 0 && fi + 1 < file_runs.len() {
            fi += 1;
            left = run_len(fi);
        }
        if compared != Some((ri, fi)) {
            let s = runs.get(ri).map_or(&default, |r| &r.style);
            if let Some(style) = file_runs.get(fi).and_then(|r| r.path(style_path))
                && !agrees(s, style)
            {
                return false;
            }
            compared = Some((ri, fi));
        }
        left = left.saturating_sub(ch.len_utf16() as i64);
    }
    true
}

/// Whether one `Txt2` style dictionary agrees with `s` (see [`txt2_style_matches`]); `k` is the
/// document's points per PostScript point, as in [`txt2_style_runs`].
fn txt2_style_agrees(s: &CharStyle, style: &E, fonts: &[E], k: f32) -> bool {
    let close = |a: f64, b: f64| (a - b).abs() <= 1e-3 * a.abs().max(b.abs()).max(1.0);
    let number = |key: &str, want: f32| style.get(key).and_then(E::as_f64).is_none_or(|v| close(v, f64::from(want)));
    let flag = |key: &str, want: bool| style.get(key).and_then(E::as_bool).is_none_or(|v| v == want);
    let font = style.get("0").and_then(E::as_i64).and_then(|i| usize::try_from(i).ok()).and_then(|i| fonts.get(i)).and_then(|f| f.path(&["0", "0", "0"]));
    if font.and_then(E::as_str).is_some_and(|name| name != postscript_for(s)) {
        return false;
    }
    let auto_leading = s.leading_pt.is_none();
    if !(number("1", s.size_pt * k) && flag("2", s.faux_bold) && flag("3", s.faux_italic) && flag("4", auto_leading)) {
        return false;
    }
    // An automatic leading's value is Photoshop's own; only a set one is ours to compare.
    if style.get("4").and_then(E::as_bool) == Some(false) && !auto_leading && !number("5", s.leading_pt.unwrap_or(0.0) * k) {
        return false;
    }
    if !(number("6", s.horizontal_scale) && number("7", s.vertical_scale) && number("8", s.tracking.round())) {
        return false;
    }
    // A run without the key has none.
    if !same_tsume(style.get(TXT2_TSUME), s) {
        return false;
    }
    if let Some(paint) = style.get("53").and_then(|p| p.get("0")) {
        let (kind, values) = fill_color(&s.color);
        if paint.get("0").and_then(E::as_i64).is_some_and(|v| v != kind) {
            return false;
        }
        if let Some(have) = paint.get("1").and_then(E::as_array) {
            let same =
                have.len() == values.len() && have.iter().zip(&values).all(|(a, b)| matches!((a.as_f64(), b.as_f64()), (Some(a), Some(b)) if close(a, b)));
            if !same {
                return false;
            }
        }
    }
    let feature = |tag: &str| flag_feature(s, tag);
    // A run without the `/20` flag reads back as Contextual Alternates on (`add_txt2_features` only restores an off it
    // finds), so an off style cannot keep that run: it is written again with its flag (#32338).
    let calt_off_unwritten = feature("calt") == Some(false) && style.get("20").and_then(E::as_bool).is_none();
    if calt_off_unwritten || !TXT2_FEATURES.iter().all(|&(key, tag)| flag(key, feature(tag).unwrap_or(tag == "calt"))) {
        return false;
    }
    // A mask beyond the 20 sets is ignored on import (`add_txt2_features`), so here too.
    // Missing or invalid key 85 counts as 0 (the reader's default), not "any mask agrees".
    let sets = (0..20).filter(|n| feature(&format!("ss{:02}", n + 1)) == Some(true)).fold(0i64, |m, n| m | 1 << n);
    style.get(TXT2_STYLISTIC_SETS).and_then(E::as_i64).filter(|m| (0..1 << 20).contains(m)).unwrap_or(0) == sets
}

/// EngineData's `FontCaps` code of a style: 0 normal, 1 small caps, 2 all caps.
fn caps_code(s: &CharStyle) -> i64 {
    match s.caps {
        Caps::Normal => 0,
        Caps::SmallCaps => 1,
        Caps::AllCaps => 2,
    }
}

/// EngineData's `FontBaseline` code of a style: 0 normal, 1 superscript, 2 subscript.
fn baseline_code(s: &CharStyle) -> i64 {
    match s.baseline {
        FontBaseline::Normal => 0,
        FontBaseline::Superscript => 1,
        FontBaseline::Subscript => 2,
    }
}

/// The OpenType flags of a legacy style (`Features`), by key, and the feature each turns on: the
/// named keys of [`TXT2_FEATURES`].
const TD_FEATURES: [(&str, &str); 7] = [
    ("ContextualLigatures", "calt"),
    ("Fractions", "frac"),
    ("Ordinals", "ordn"),
    ("Swash", "swsh"),
    ("Titling", "titl"),
    ("StylisticAlternates", "salt"),
    ("Ornaments", "ornm"),
];

/// The legacy key of the Stylistic Sets bit mask, as [`TXT2_STYLISTIC_SETS`] is for `Txt2`'s own.
const TD_STYLISTIC_SETS: &str = "StylisticSets";

/// The PostScript name of font `index` in a legacy font list (`DocumentResources /FontSet
/// /Resources`: `<< /Resource << /StreamTag /CoolTypeFont /Identifier << /Name (name) /Type n >> >> >>`).
fn td_font_name(fonts: &[E], index: i64) -> Option<&str> {
    fonts.get(usize::try_from(index).ok()?)?.path(&["Resource", "Identifier", "Name"])?.as_str()
}

/// Whether the file's tsume, brought inside 0 to 1 and to `f32` as opening does, is that of `s`. Exactly, without the
/// other numbers' tolerance: a share is far smaller than they are, and one the tolerance let pass would stay in the
/// file over the edited value, which opening reads over EngineData's.
fn same_tsume(value: Option<&E>, s: &CharStyle) -> bool {
    value.and_then(E::as_f64).unwrap_or(0.0).clamp(0.0, 1.0) as f32 == s.tsume
}

/// The tsume all of `layer`'s characters have, `None` when it differs along the text: a block's style runs are not the
/// layer's, so only a value that holds everywhere can stand in them.
fn uniform_tsume(layer: &TextLayer) -> Option<f32> {
    let runs = layer.char_runs();
    runs.first().map(|r| r.style.tsume).filter(|v| runs.iter().all(|r| r.style.tsume == *v))
}

/// Gives the `Txt2` style runs `runs` the layer's tsume `tsume` (`/36`), or takes it out of them (`None`) so that
/// EngineData's, which holds it for every character, is read. The old one would win over the edited one on opening.
fn put_txt2_tsume(runs: &mut [E], tsume: Option<f32>) {
    for run in runs {
        let Some(style) = run.get_mut("0").and_then(|r| r.get_mut("0")).and_then(|r| r.get_mut("6")) else { continue };
        match (tsume, style) {
            (Some(tsume), style) => style.set(TXT2_TSUME, real(tsume)),
            (None, E::Dict(style)) => style.retain(|(key, _)| key != TXT2_TSUME),
            _ => {}
        }
    }
}

/// Whether one legacy `Features` dictionary agrees with `s`: [`txt2_style_agrees`] for the named
/// keys. A key the file's run lacks, or holds as another type, is no evidence of an edit. Only a missing `Tsume` counts, as 0:
/// some files lack the key, and tsume set in one has to reach it.
fn td_style_agrees(s: &CharStyle, style: &E, fonts: &[E], k: f32) -> bool {
    let close = |a: f64, b: f64| (a - b).abs() <= 1e-3 * a.abs().max(b.abs()).max(1.0);
    let number = |key: &str, want: f32| style.get(key).and_then(E::as_f64).is_none_or(|v| close(v, f64::from(want)));
    let flag = |key: &str, want: bool| style.get(key).and_then(E::as_bool).is_none_or(|v| v == want);
    if style.get("Font").and_then(E::as_i64).and_then(|i| td_font_name(fonts, i)).is_some_and(|name| name != postscript_for(s)) {
        return false;
    }
    let auto_leading = s.leading_pt.is_none();
    if !(number("FontSize", s.size_pt * k) && flag("FauxBold", s.faux_bold) && flag("FauxItalic", s.faux_italic) && flag("AutoLeading", auto_leading)) {
        return false;
    }
    if style.get("AutoLeading").and_then(E::as_bool) == Some(false) && !auto_leading && !number("Leading", s.leading_pt.unwrap_or(0.0) * k) {
        return false;
    }
    if !(number("HorizontalScale", s.horizontal_scale) && number("VerticalScale", s.vertical_scale) && number("Tracking", s.tracking.round())) {
        return false;
    }
    if !same_tsume(style.get("Tsume"), s) {
        return false;
    }
    // Per run, like the rest: a baseline shift, the case and baseline position, the underline and
    // strikethrough (a non-zero position is on, whichever position the file chose), the ligatures
    // and the auto-kern mode.
    let whole = |key: &str, want: i64| style.get(key).and_then(E::as_i64).is_none_or(|v| v == want);
    let on = |key: &str, want: bool| style.get(key).and_then(E::as_i64).is_none_or(|v| (v != 0) == want);
    if !(number("BaselineShift", s.baseline_shift_pt * k)
        && whole("FontCaps", caps_code(s))
        && whole("FontBaseline", baseline_code(s))
        && on("UnderlinePosition", s.underline)
        && on("StrikethroughPosition", s.strikethrough)
        && flag("Ligatures", s.ligatures)
        && flag("DiscretionaryLigatures", s.discretionary_ligatures)
        && whole("AutoKern", txt2_mode(s)))
    {
        return false;
    }
    if let Some(paint) = style.get("FillColor").and_then(|p| p.get("Color")) {
        let (kind, values) = fill_color(&s.color);
        if paint.get("Type").and_then(E::as_i64).is_some_and(|v| v != kind) {
            return false;
        }
        if let Some(have) = paint.get("Values").and_then(E::as_array) {
            let same =
                have.len() == values.len() && have.iter().zip(&values).all(|(a, b)| matches!((a.as_f64(), b.as_f64()), (Some(a), Some(b)) if close(a, b)));
            if !same {
                return false;
            }
        }
    }
    let feature = |tag: &str| flag_feature(s, tag);
    if !TD_FEATURES.iter().all(|&(key, tag)| flag(key, feature(tag).unwrap_or(tag == "calt"))) {
        return false;
    }
    let sets = (0..20).filter(|n| feature(&format!("ss{:02}", n + 1)) == Some(true)).fold(0i64, |m, n| m | 1 << n);
    style.get(TD_STYLISTIC_SETS).and_then(E::as_i64).filter(|m| (0..1 << 20).contains(m)).is_none_or(|m| m == sets)
}

/// The index of the PostScript font `name` in a legacy font list, appending it (shaped like the
/// list's first entry, with its font type) when missing. `None` for an empty list.
fn td_font(fonts: &mut Vec<E>, name: &str) -> Option<i64> {
    if let Some(i) = fonts.iter().position(|f| f.path(&["Resource", "Identifier", "Name"]).and_then(E::as_str) == Some(name)) {
        return i64::try_from(i).ok();
    }
    let mut entry = fonts.first()?.clone();
    entry.get_mut("Resource")?.get_mut("Identifier")?.set("Name", E::String(name.to_string()));
    fonts.push(entry);
    i64::try_from(fonts.len() - 1).ok()
}

/// `entry` (an object at `/DocumentObjects /TextObjects`) with its `Model /StyleRun` runs remade
/// from the layer's character runs: the entry's first style run with its `Features` set from each
/// run's own, every other key Photoshop wrote kept, as [`txt2_style_runs`] does for the numbered
/// objects. Photoshop re-renders a type layer from this copy when the file has one, so a
/// style-only edit left here showed the old style on reopen. `None` when the first run has no
/// `Features` dictionary, or is larger than a template may be: the entry is then left as the file
/// has it.
fn td_restyled(entry: &E, layer: &TextLayer, fonts: &mut Vec<E>, dpi: f32) -> Option<E> {
    let base = entry.path(&["Model", "StyleRun", "RunArray"])?.as_array()?.first()?;
    if !matches!(base.path(&["RunData", "StyleSheet", "Features"]), Some(E::Dict(_))) || !fits(base, &mut { TEMPLATE_NODES }) {
        return None;
    }
    let k = if dpi.is_finite() && dpi > 0.0 { dpi / 72.0 } else { 1.0 };
    let runs = layer.char_runs();
    let spans = char_spans(layer);
    // As in `txt2_style_runs`: compact a template too large to copy per run, so the edit still
    // reaches this copy instead of the entry keeping its old style.
    let compacted;
    // Each run can gain the `Features` keys set below (18 + 7 option flags + the style-set mask), the run
    // `Length`, and the paint `Type`/`Values`; a bound on their nodes and key bytes (longest key 21 bytes).
    const TD_ADDED_KEYS: usize = 40;
    const TD_ADDED_KEY_BYTES: usize = 1024;
    let base = if copies_fit_plus(base, spans.len(), TD_ADDED_KEYS, TD_ADDED_KEY_BYTES) {
        base
    } else {
        compacted = compact(base, &["RunData", "StyleSheet", "Features"]).filter(|c| copies_fit_plus(c, spans.len(), TD_ADDED_KEYS, TD_ADDED_KEY_BYTES))?;
        // As for the Txt2 runs: a restyle that would drop the fill colour dictionary is not made, so
        // the entry keeps the colour the file has rather than none.
        let paint = ["RunData", "StyleSheet", "Features", "FillColor"];
        if base.path(&paint).is_some() && compacted.path(&paint).is_none() {
            return None;
        }
        &compacted
    };
    let default = CharStyle::default();
    let mut out = Vec::new();
    for (ri, n) in spans {
        let s = runs.get(ri).map_or(&default, |r| &r.style);
        let mut run = base.clone();
        let features = run.get_mut("RunData")?.get_mut("StyleSheet")?.get_mut("Features")?;
        if let Some(font) = td_font(fonts, &postscript_for(s)) {
            features.set("Font", E::Int(font));
        }
        features.set("FontSize", real(s.size_pt * k));
        features.set("FauxBold", E::Bool(s.faux_bold));
        features.set("FauxItalic", E::Bool(s.faux_italic));
        features.set("AutoLeading", E::Bool(s.leading_pt.is_none()));
        // An automatic leading's value is Photoshop's own (`.01` in the files seen): kept.
        if let Some(leading) = s.leading_pt {
            features.set("Leading", real(leading * k));
        }
        features.set("HorizontalScale", real(s.horizontal_scale));
        features.set("VerticalScale", real(s.vertical_scale));
        features.set("Tracking", E::Int(s.tracking.round() as i64));
        if s.tsume != 0.0 || features.get("Tsume").is_some() {
            features.set("Tsume", real(s.tsume));
        }
        features.set("AutoKern", E::Int(txt2_mode(s)));
        features.set("BaselineShift", real(s.baseline_shift_pt * k));
        features.set("FontCaps", E::Int(caps_code(s)));
        features.set("FontBaseline", E::Int(baseline_code(s)));
        // On keeps the position the file chose (a non-zero value), else the first one.
        for (key, on) in [("UnderlinePosition", s.underline), ("StrikethroughPosition", s.strikethrough)] {
            let kept = features.get(key).and_then(E::as_i64).filter(|v| *v != 0).unwrap_or(1);
            features.set(key, E::Int(if on { kept } else { 0 }));
        }
        features.set("Ligatures", E::Bool(s.ligatures));
        features.set("DiscretionaryLigatures", E::Bool(s.discretionary_ligatures));
        if let Some(paint @ E::Dict(_)) = features.get_mut("FillColor").and_then(|p| p.get_mut("Color")) {
            let (kind, values) = fill_color(&s.color);
            paint.set("Type", E::Int(kind));
            paint.set("Values", E::Array(values));
        }
        let feature = |tag: &str| flag_feature(s, tag);
        for (key, tag) in TD_FEATURES {
            features.set(key, E::Bool(feature(tag).unwrap_or(tag == "calt")));
        }
        let sets = (0..20).filter(|n| feature(&format!("ss{:02}", n + 1)) == Some(true)).fold(0i64, |m, n| m | 1 << n);
        features.set(TD_STYLISTIC_SETS, E::Int(sets));
        run.set("Length", E::Int(n));
        out.push(run);
    }
    let mut entry = entry.clone();
    entry.get_mut("Model")?.get_mut("StyleRun")?.set("RunArray", E::Array(out));
    Some(entry)
}

/// A `Txt2` font-list entry (`<< /0 << /99 /CoolTypeFont /0 << /0 name /2 type >> >> >>`).
fn txt2_font_entry(name: &str, kind: i64) -> E {
    E::Dict(vec![(
        "0".into(),
        E::Dict(vec![
            ("99".into(), E::Name("CoolTypeFont".into())),
            ("0".into(), E::Dict(vec![("0".into(), E::String(name.to_string())), ("2".into(), E::Int(kind))])),
        ]),
    )])
}

/// The index of the PostScript font `name` in a `Txt2` font list (`<< /0 << /99 /CoolTypeFont
/// /0 << /0 name /2 type >> >> >>` entries), appending it (shaped like the list's first entry)
/// when missing. An empty list gets a seeded CoolTypeFont entry only when `seed_empty` is set —
/// a PhotoCraft-native block (#10308); a file's own block keeps its `/0` as it was (#2374), so
/// `None` there, as before.
fn txt2_font(fonts: &mut Vec<E>, name: &str, seed_empty: bool) -> Option<i64> {
    let named = |f: &E| f.path(&["0", "0", "0"]).and_then(E::as_str) == Some(name);
    if let Some(i) = fonts.iter().position(named) {
        return i64::try_from(i).ok();
    }
    if fonts.is_empty() {
        if !seed_empty {
            return None;
        }
        fonts.push(txt2_font_entry(name, 0));
        return Some(0);
    }
    let mut entry = fonts.first()?.clone();
    let font = entry.get_mut("0")?.get_mut("0")?;
    let kind = font.get("2").cloned();
    *font = E::Dict(vec![("0".into(), E::String(name.to_string()))]);
    if let Some(kind) = kind {
        font.set("2", kind);
    }
    fonts.push(entry);
    i64::try_from(fonts.len() - 1).ok()
}

/// The highest text-object number honoured here (`TextIndex`, and the slot array [`build_txt2`]
/// sizes). PSD text objects are numbered densely from 0; a crafted file can name object
/// `i32::MAX`, and sizing the array by it would make every save allocate gigabytes.
pub const MAX_TEXT_INDEX: i32 = 0xFFFF;

/// The most slots without a layer that a block written from nothing fills with an empty text.
const MAX_FILLED_SLOTS: usize = 1024;

/// Whether `style` carries an OpenType setting that lives only in `Txt2` (EngineData has no field
/// for stylistic sets or the [`TXT2_FEATURES`] flags). Defaults that match a plain style do not
/// count: Contextual Alternates on (or absent), and the other flags off.
fn txt2_only_opentype(style: &CharStyle) -> bool {
    let on = |tag: &str| style.features.iter().any(|f| f.tag == tag && f.value > 0);
    let off = |tag: &str| style.features.iter().any(|f| f.tag == tag && f.value == 0);
    if (1..=20).any(|n| on(&format!("ss{n:02}"))) {
        return true;
    }
    for (_, tag) in TXT2_FEATURES {
        if tag == "calt" {
            if off("calt") {
                return true;
            }
        } else if on(tag) {
            return true;
        }
    }
    false
}

/// Whether the document `Txt2` block is needed for `objects`: a non-Metrics auto-kern mode
/// (`Optical`) is exclusive to `Txt2` — EngineData's `AutoKerning` cannot distinguish Metrics from
/// Optical — and so are Stylistic Sets and the other [`TXT2_FEATURES`] flags (#10308). A fresh
/// document of ordinary Metrics text with no such OpenType settings has nothing to put in the
/// block. Capitalized words kept whole (#29151) are only there too, and a paragraph's kinsoku set is
/// read from there alone (#31542).
/// Writing Photoshop's empty `<< /0 << >> >>` stub anyway makes some readers (Photopea)
/// fail (#3514); the export omits the block for such a document. Type on a path needs it too: its
/// path and range live only in the block's frame (see `psd_path`).
pub fn needs_txt2(objects: &[(i32, &TextLayer)]) -> bool {
    objects.iter().any(|(_, l)| {
        matches!(l.shape, TextShape::Path { .. })
            || l.paragraphs.iter().any(|p| !p.style.hyphenate_capitalized)
            || line_sets::needs_txt2(l)
            || l.char_runs().iter().any(|r| r.style.kerning == Kerning::Optical || txt2_only_opentype(&r.style))
    })
}

/// Whether reopening the older Photoshop's object `entry` alone gives `layer` back what only
/// `Txt2` holds (#23727): import reads no OpenType settings from these objects, and a character
/// without an `AutoKern` mode (its run has none, or the runs stop before it) reopens as EngineData
/// says (Metrics, or Off), never Optical.
fn td_reopens_txt2_only(layer: &TextLayer, entry: &E) -> bool {
    let runs = layer.char_runs();
    if runs.iter().any(|r| txt2_only_opentype(&r.style)) || layer.paragraphs.iter().any(|p| !p.style.hyphenate_capitalized) {
        return false;
    }
    let every_run_has_a_mode = entry.path(&["Model", "StyleRun", "RunArray"]).and_then(E::as_array).is_some_and(|file_runs| {
        !file_runs.is_empty()
            && file_runs.iter().all(|r| r.path(&["RunData", "StyleSheet", "Features", "AutoKern"]).and_then(E::as_i64).is_some())
            && td_runs_cover_optical(layer, file_runs)
    });
    every_run_has_a_mode || runs.iter().all(|r| !matches!(r.style.kerning, Kerning::Optical | Kerning::Off))
}

/// Whether the older Photoshop's runs `file_runs` (their `/Length`s, in UTF-16 units) reach the
/// last Optical character of `layer`: import gives a run's mode only to the characters it covers.
fn td_runs_cover_optical(layer: &TextLayer, file_runs: &[E]) -> bool {
    let covered =
        file_runs.iter().take(super::import::MAX_ENGINE_RUNS).map(|r| r.get("Length").and_then(E::as_i64).unwrap_or(0).max(0)).fold(0i64, i64::saturating_add);
    let mut at = 0usize;
    let mut optical_end = 0usize;
    for r in layer.char_runs() {
        at = at.saturating_add(r.len);
        if r.style.kerning == Kerning::Optical {
            optical_end = at;
        }
    }
    let Some(head) = layer.text.get(..optical_end.min(layer.text.len())) else { return false };
    i64::try_from(head.encode_utf16().count()).is_ok_and(|needed| covered >= needed)
}

/// The older Photoshop's entry `at` (#6971) refitted in place to the engine text `text` and to
/// `layer`'s character and paragraph styles, when it no longer says them. Returns whether the
/// entry changed, whether it now says everything about the layer (#23443), and whether a
/// paragraph-style edit could not be written into the entry (so any numbered fallback needs `/5`
/// paragraph runs).
fn td_refit_entry(
    entries: &mut [E],
    at: usize,
    layer: &TextLayer,
    text: &str,
    fonts: &mut Vec<E>,
    para_sheets: &[E],
    dpi: f32,
) -> Result<(bool, bool, bool), Txt2Error> {
    let (mut changed, mut matches, mut para_failed) = (false, true, false);
    // The entry's own text is the check, so a file a previous save left with a stale copy beside
    // a current `/1 /1` object is repaired here too.
    let stale = entries.get(at).is_some_and(|entry| entry.path(&["Model", "Text"]).and_then(E::as_str) != Some(text));
    let fixed = if stale {
        match entries.get(at) {
            Some(entry) => {
                let old_text = entry.path(&["Model", "Text"]).and_then(E::as_str);
                let para_plan = grouped_para_plan(old_text, entry.path(&["Model", "ParagraphRun", "RunArray"]).and_then(E::as_array), layer, "Length")?;
                match td_edited_object(entry, text, para_plan.as_deref()) {
                    Ok(edited) => Some(edited),
                    Err(EditObjectError::BudgetExceeded) => return Err(Txt2Error::ParagraphRunsNotRefitted),
                    Err(EditObjectError::Malformed) => None,
                }
            }
            None => None,
        }
    } else {
        None
    };
    let text_ok = !stale || fixed.is_some();
    match fixed {
        Some(fixed) => {
            if let Some(slot) = entries.get_mut(at) {
                *slot = fixed;
                changed = true;
            }
        }
        // Stale text the entry can't take: only the numbered object carries the edit.
        None => matches = !stale,
    }
    // And its character style, when it no longer says what the layer says: a style-only edit
    // (font, size, faux bold, …) left the old style here, and Photoshop reads it back.
    if let Some(entry) = entries.get_mut(at)
        && !td_style_matches(layer, entry, fonts, dpi)
    {
        match td_restyled(entry, layer, fonts, dpi) {
            Some(restyled) => {
                *entry = restyled;
                changed = true;
            }
            None => matches = false,
        }
    }
    // And its paragraph style, when a paragraph-only (or combined) edit changed alignment,
    // indents, spacing, auto-leading or hyphenation. Only rewrite paragraph lengths when the
    // entry already holds `text` (unchanged or accepted above); otherwise keep lengths consistent
    // with the stale `Model /Text` and let the numbered object carry the paragraph edit.
    if let Some(entry) = entries.get_mut(at)
        && !td_para_matches(layer, entry, para_sheets, dpi)
    {
        if !text_ok {
            matches = false;
            para_failed = true;
        } else {
            match td_restyled_para(entry, layer, dpi)? {
                Some(restyled) => {
                    *entry = restyled;
                    changed = true;
                }
                None => {
                    matches = false;
                    para_failed = true;
                }
            }
        }
    }
    if let Some(model) = entries.get_mut(at).and_then(|entry| entry.get_mut("Model")) {
        let spaced = super::spacing::set_older(model, layer);
        changed |= spaced.changed;
        matches &= spaced.complete;
    }
    if let Some(entry) = entries.get(at) {
        matches &= td_reopens_txt2_only(layer, entry);
    }
    Ok((changed, matches, para_failed))
}

/// A `/53` SimplePaint dictionary (`<< /99 /SimplePaint /0 << >> >>`) for a fresh style run.
fn simple_paint_dict() -> E {
    E::Dict(vec![("99".into(), E::Name("SimplePaint".into())), ("0".into(), E::dict())])
}

/// A minimal `Txt2` style run Photoshop will read: the shape [`txt2_style_runs`] fills from a
/// layer when the file has no template object to copy (a PhotoCraft-native document). Includes an
/// empty `/53` SimplePaint dict so the fill colour can be written.
fn minimal_txt2_style_run() -> E {
    let style = E::Dict(vec![("0".into(), E::Int(0)), ("11".into(), E::Int(1)), ("53".into(), simple_paint_dict())]);
    let data = E::Dict(vec![("0".into(), E::String(String::new())), ("6".into(), style)]);
    E::Dict(vec![("0".into(), E::Dict(vec![("0".into(), data)])), ("1".into(), E::Int(1))])
}

/// The hyphenation settings of `p` as the keys of a `Txt2` paragraph's properties (#29151).
fn txt2_hyphenation(p: &ParagraphStyle) -> [(&'static str, E); 7] {
    [
        ("9", E::Bool(p.hyphenate)),
        ("10", E::Int(i64::from(p.hyphenate_word_size))),
        ("11", E::Int(i64::from(p.hyphenate_after_first))),
        ("12", E::Int(i64::from(p.hyphenate_before_last))),
        ("13", E::Int(i64::from(p.hyphenate_limit))),
        ("14", real(p.hyphenation_zone)),
        ("15", E::Bool(p.hyphenate_capitalized)),
    ]
}

/// Sets the paragraph runs of the `Txt2` text model `model` (`/5 /0`, see
/// `import::apply_txt2_hyphenation`) to `layer`'s hyphenation settings. The reference reads them
/// from here when a file has the block. A run that already says them is left as it is; a key its
/// properties lack is no evidence of an edit, but for capitalized words, which are nowhere else in
/// the file. A run its paragraphs differ inside is split there; its copies are compacted when they
/// would be too large, and the settings are refused ([`Txt2Error::ParagraphRunTooLarge`]) when
/// they still are, or when the split would leave more runs than the import reads, rather than one
/// paragraph's settings written over the others. The run list is not left half written then.
///
/// Capitalized words kept whole are only in the paragraph runs. A model that has none (the bare
/// one a file with only the older Photoshop's objects gets, or one whose run list is empty) is
/// given them, or the setting would not be saved.
fn set_txt2_hyphenation(model: &mut E, layer: &TextLayer) -> Result<(), Txt2Error> {
    if holds_capitalized_off(layer) && !matches!(model.path(&["5", "0"]), Some(E::Array(runs)) if !runs.is_empty()) {
        let text = model.get("0").and_then(E::as_str).unwrap_or_default().to_string();
        let mut paragraphs = model.get("5").filter(|p| matches!(p, E::Dict(_))).cloned().unwrap_or_else(E::dict);
        paragraphs.set("0", default_paragraph_runs(&text));
        model.set("5", paragraphs);
    }
    // Each paragraph run's end in UTF-16 units of the engine text (its last `\r` belongs to the last run).
    let mut ends: Vec<(i64, [(&'static str, E); 7])> = Vec::new();
    let (mut byte, mut at) = (0usize, 0i64);
    for r in layer.paragraph_runs() {
        let end = byte.saturating_add(r.len).min(layer.text.len());
        at += layer.text.get(byte..end).map_or(0, utf16_len);
        byte = end;
        ends.push((at, txt2_hyphenation(&r.style)));
    }
    let Some(E::Array(runs)) = model.get_mut("5").and_then(|r| r.get_mut("0")) else { return Ok(()) };
    let default = txt2_hyphenation(&ParagraphStyle::default());
    let same = |a: &E, b: &E| match (a.as_f64(), b.as_f64()) {
        (Some(a), Some(b)) => (a - b).abs() <= 1e-3,
        _ => a.as_bool() == b.as_bool(),
    };
    let mut out = Vec::with_capacity(runs.len());
    // The import reads this many runs and no more: settings past them would be lost, so a run
    // list is not split beyond it (a list the file has longer is not made longer).
    let most_runs = super::import::MAX_ENGINE_RUNS.max(runs.len());
    let (mut start, mut first) = (0i64, 0usize);
    // The runs are read, not taken: a refusal below leaves the list as it was.
    for run in runs.iter() {
        let Some(len) = run.get("1").and_then(E::as_i64).filter(|n| *n >= 0) else {
            out.push(run.clone());
            continue;
        };
        let end = start.saturating_add(len);
        // The paragraphs in this run, neighbours with the same settings as one piece.
        while first + 1 < ends.len() && ends.get(first).is_some_and(|e| e.0 <= start) {
            first += 1;
        }
        let mut pieces: Vec<(i64, &[(&'static str, E); 7])> = Vec::new();
        for (i, (to, want)) in ends.iter().enumerate().skip(first) {
            let to = if i + 1 == ends.len() { end } else { (*to).min(end) };
            match pieces.last_mut().filter(|p| p.1 == want) {
                Some(p) => p.0 = to,
                None => pieces.push((to, want)),
            }
            if to >= end {
                break;
            }
        }
        // Each piece is a copy of the run: a run too large to copy that often is compacted (only
        // data no real file holds at that size is left out), else it cannot be split.
        let compacted;
        let template = if pieces.len() > 1 && !copies_fit_plus(run, pieces.len(), 16, 64) {
            let fits = compact(run, &["0", "0", "5"]).filter(|c| copies_fit_plus(c, pieces.len(), 16, 64));
            compacted = fits.ok_or(Txt2Error::ParagraphRunTooLarge)?;
            &compacted
        } else {
            run
        };
        let mut from = start;
        for (to, want) in pieces {
            let mut piece = template.clone();
            if to - from != len {
                piece.set("1", E::Int(to - from));
            }
            from = to;
            let props = piece.path(&["0", "0", "5"]);
            let agrees = want.iter().zip(&default).all(|((key, v), (_, d))| match props.map(|p| p.get(key)) {
                Some(Some(has)) => same(has, v),
                Some(None) if *key != "15" => true,
                _ => same(d, v),
            });
            if !agrees {
                set_paragraph_keys(&mut piece, want);
            }
            out.push(piece);
        }
        start = end;
    }
    if out.len() > most_runs {
        return Err(Txt2Error::ParagraphRunTooLarge);
    }
    *runs = out;
    Ok(())
}

/// Sets `keys` in the properties of the `Txt2` paragraph run `run` (`/0 /0 /5`), making the
/// dictionaries it lacks.
pub(super) fn set_paragraph_keys(run: &mut E, keys: &[(&'static str, E)]) {
    let child = |parent: &E, key: &str| parent.get(key).filter(|v| matches!(v, E::Dict(_))).cloned();
    let mut outer = child(run, "0").unwrap_or_else(E::dict);
    let mut sheet = child(&outer, "0").unwrap_or_else(|| E::Dict(vec![("0".into(), E::String(String::new()))]));
    let mut props = child(&sheet, "5").unwrap_or_else(E::dict);
    for (key, value) in keys {
        props.set(key, value.clone());
    }
    sheet.set("5", props);
    outer.set("0", sheet);
    run.set("0", outer);
}

/// The paragraph sheet of a PhotoCraft-native block's resources (`/0 /6 /0`). The reference refuses
/// to open a file whose block has no named sheet there, or no document settings (`/1 /0`) before its text
/// objects, and quits over a sheet without the values of a full one (#29151, measured).
fn native_paragraph_sheet() -> E {
    let int = |keys: &[&str], n: i64| keys.iter().map(|k| (k.to_string(), E::Int(n))).collect::<Vec<_>>();
    let default = ParagraphStyle::default();
    let mut props = int(&["0", "8", "22", "24", "25", "33", "37", "39", "41"], 0);
    props.extend(["1", "2", "3", "4", "5"].map(|k| (k.to_string(), real(0.0))));
    props.extend(int(&["6", "35"], 1));
    props.push(("7".into(), real(default.auto_leading)));
    props.extend(txt2_hyphenation(&default).map(|(k, v)| (k.to_string(), v)));
    props.push(("16".into(), real(0.5)));
    // Word spacing, letter spacing and glyph scaling: least, desired, most.
    for (key, spacing) in [("17", [0.8, 1.0, 1.33]), ("18", [0.0; 3]), ("19", [1.0; 3])] {
        props.push((key.into(), E::Array(spacing.map(real).to_vec())));
    }
    props.extend([("20".into(), E::Int(6)), ("31".into(), real(36.0)), ("34".into(), E::Int(7)), ("40".into(), E::Int(2)), ("23".into(), E::Bool(true))]);
    props.extend(["21", "26", "29", "38", "47"].map(|k| (k.to_string(), E::Bool(false))));
    props.extend(["27", "28", "36", "48"].map(|k| (k.to_string(), E::Name("nil".into()))));
    props.extend(["30", "32"].map(|k| (k.to_string(), E::dict())));
    props.push(("50".into(), E::Dict(vec![("99".into(), E::Name("SimpleCustomFeature".into()))])));
    E::Dict(vec![("0".into(), E::Dict(vec![("0".into(), E::String("Paragraph".into())), ("5".into(), E::Dict(props))]))])
}

/// One paragraph run per `\r`-terminated paragraph of `text` (lengths in UTF-16 code units), each
/// with the default hyphenation settings in its properties.
fn default_paragraph_runs(text: &str) -> E {
    let properties = txt2_hyphenation(&ParagraphStyle::default());
    // The import reads at most `MAX_ENGINE_RUNS` runs: the paragraphs past them share the last one.
    let mut lens: Vec<usize> = text.split_inclusive('\r').map(|p| p.encode_utf16().count()).collect();
    if lens.len() > super::import::MAX_ENGINE_RUNS {
        let tail: usize = lens.drain(super::import::MAX_ENGINE_RUNS - 1..).sum();
        lens.push(tail);
    }
    E::Array(
        lens.into_iter()
            .map(|n| {
                let mut run = E::Dict(vec![("1".into(), E::Int(i64::try_from(n).unwrap_or(i64::MAX)))]);
                set_paragraph_keys(&mut run, &properties);
                run
            })
            .collect(),
    )
}

/// Whether `block` is one PhotoCraft wrote from nothing: at every level it has only what such a save puts there, any other
/// has more. It holds only what the layers said at that save, and the reference reads the paragraph layout, the box and the
/// direction from it (#31542), so every save writes it anew. One of an earlier version, which had fonts but no paragraph
/// sheet, is refused by the reference and gets whole that way.
fn is_native(block: &E) -> bool {
    (block.path(&["0", "6", "0"]).is_some() || block.path(&["0", "1"]).is_some())
        && block.get("1").is_some()
        && block.path(&["98", "0"]).and_then(E::as_i64) == Some(14)
        && all_entries(block, |key, v| match key {
            "98" => all_entries(v, |k, v| k == "0" && is_scalar(v)),
            "0" => all_entries(v, is_native_resource),
            "1" => all_entries(v, |k, v| match k {
                "0" => all_entries(v, |k, v| k == "2" && v.as_i64() == Some(0)),
                "1" => all_items(v, is_native_object),
                _ => false,
            }),
            _ => false,
        })
}

/// Whether `v` is a dictionary and `holds` for each of its entries.
fn all_entries(v: &E, holds: impl Fn(&str, &E) -> bool) -> bool {
    matches!(v, E::Dict(items) if items.iter().all(|(k, v)| holds(k, v)))
}

/// Whether `v` is an array and `holds` for each of its items.
fn all_items(v: &E, holds: impl Fn(&E) -> bool) -> bool {
    v.as_array().is_some_and(|items| items.iter().all(holds))
}

/// Whether `v` is a number, a flag or a name: a value with nothing inside.
fn is_scalar(v: &E) -> bool {
    matches!(v, E::Int(_) | E::Real(_) | E::Bool(_) | E::Name(_))
}

/// Whether the entry `key` of the resources (`/0`) has only what a block written from nothing has there: the fonts, the
/// lists of the sets (names alone), the paragraph sheet and the frames.
fn is_native_resource(key: &str, v: &E) -> bool {
    match key {
        "1" => all_entries(v, |k, v| k == "0" && all_items(v, is_native_font)),
        "3" | "4" => all_entries(v, |k, v| match k {
            "0" => all_items(v, |set| all_entries(set, |k, v| k == "0" && all_entries(v, |k, v| k == "0" && v.as_str().is_some()))),
            "1" => all_items(v, |at| all_entries(at, |k, v| k == "0" && is_scalar(v))),
            _ => false,
        }),
        // The sheet is rebuilt as the native one: only exactly that one (as written, so reals round alike) loses nothing by
        // it. Another sheet, with word spacing of its own, say, keeps the file's block.
        "6" => all_entries(v, |k, v| k == "0" && matches!(v.as_array(), Some([sheet]) if ed::write(sheet) == ed::write(&native_paragraph_sheet()))),
        "8" => all_entries(v, |k, v| k == "0" && all_items(v, is_native_frame)),
        _ => false,
    }
}

/// Whether the font list entry `font` has only what [`txt2_font`] puts there.
fn is_native_font(font: &E) -> bool {
    all_entries(font, |k, v| {
        k == "0"
            && all_entries(v, |k, v| match k {
                "99" => v.as_str() == Some("CoolTypeFont"),
                "0" => all_entries(v, |k, v| match k {
                    "0" => v.as_str().is_some(),
                    "2" => v.as_i64() == Some(0),
                    _ => false,
                }),
                _ => false,
            })
    })
}

/// Whether the frame list entry `entry` has only what [`crate::psd_path::native_frame`] puts there.
fn is_native_frame(entry: &E) -> bool {
    let same = |a: &E, b: &E| ed::write(a) == ed::write(b);
    // The fixed options of a point frame and of a box.
    let options = |v: &E| {
        let boxed = crate::psd_path::native_frame(&TextShape::Box { x: 0.0, y: 0.0, width: 0.0, height: 0.0 }, false);
        [crate::psd_path::point_frame(), boxed].iter().any(|f| f.path(&["0", "2", "11"]).is_some_and(|o| same(o, v)))
    };
    all_entries(entry, |k, v| {
        k == "0"
            && all_entries(v, |k, v| match k {
                // The points of a box or a path.
                "1" => all_entries(v, |k, v| k == "0" && all_items(v, is_scalar)),
                "2" => all_entries(v, |k, v| match k {
                    "0" => is_scalar(v),
                    // Vertical type.
                    "1" => v.as_i64() == Some(2),
                    // A path is written in text space, so its matrix is the identity.
                    "2" => same(v, &E::Array([1.0, 0.0, 0.0, 1.0, 0.0, 0.0].map(real).to_vec())),
                    "6" => all_items(v, is_scalar),
                    "11" => options(v),
                    _ => false,
                }),
                _ => false,
            })
    })
}

/// Whether the text object `object` has only what [`fresh_text_object`], [`txt2_style_runs`] and the settings of its
/// paragraphs put there, or nothing (the slot of a deleted layer that was not filled).
fn is_native_object(object: &E) -> bool {
    all_entries(object, |k, v| match k {
        "0" => all_entries(v, |k, v| match k {
            "0" => v.as_str().is_some(),
            "5" => are_native_runs(v, "5", |k, v| NATIVE_PARAGRAPH_KEYS.contains(&k) && is_scalar(v)),
            "6" => are_native_runs(v, "6", is_native_style_entry),
            _ => false,
        }),
        // The view: the frame the object is drawn in.
        "1" => all_entries(v, |k, v| k == "0" && all_items(v, |frame| all_entries(frame, |k, v| k == "0" && is_scalar(v)))),
        _ => false,
    })
}

/// Whether the paragraph (`/5`) or style (`/6`) runs `list` of a text model have only a length and a sheet with an empty
/// name and, under `key`, properties that all `holds` for.
fn are_native_runs(list: &E, key: &str, holds: fn(&str, &E) -> bool) -> bool {
    let sheet = |sheet: &E| {
        all_entries(sheet, |k, v| match k {
            "0" => v.as_str() == Some(""),
            _ => k == key && all_entries(v, holds),
        })
    };
    all_entries(list, |k, v| {
        k == "0"
            && all_items(v, |run| {
                all_entries(run, |k, v| match k {
                    "0" => all_entries(v, |k, v| k == "0" && sheet(v)),
                    "1" => is_scalar(v),
                    _ => false,
                })
            })
    })
}

/// Whether the entry `key` of a style run's style is one [`txt2_style_runs`] writes on [`minimal_txt2_style_run`].
fn is_native_style_entry(key: &str, v: &E) -> bool {
    match key {
        // The fill colour.
        "53" => all_entries(v, |k, v| match k {
            "99" => v.as_str() == Some("SimplePaint"),
            "0" => all_entries(v, |k, v| match k {
                "0" => is_scalar(v),
                "1" => all_items(v, is_scalar),
                _ => false,
            }),
            _ => false,
        }),
        _ => {
            let written = matches!(key, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "11")
                || key == TXT2_TSUME
                || key == TXT2_STYLISTIC_SETS
                || TXT2_FEATURES.iter().any(|(feature, _)| *feature == key);
            written && is_scalar(v)
        }
    }
}

/// The paragraph keys a block written from nothing has.
const NATIVE_PARAGRAPH_KEYS: [&str; 16] = ["0", "1", "2", "3", "4", "5", "7", "9", "10", "11", "12", "13", "14", "15", "27", "28"];

/// Sets the alignment, indents, spacing and auto leading of `layer`'s paragraphs in the paragraph runs `runs` of the
/// engine text `text`, one per paragraph. The reference takes them from the block when a file has one, not from the
/// layer's own data (#31542, measured).
fn set_paragraph_layout(runs: &mut E, text: &str, layer: &TextLayer, k: f32) {
    const KEYS: [(&str, &str); 7] = [
        ("0", "Justification"),
        ("1", "FirstLineIndent"),
        ("2", "StartIndent"),
        ("3", "EndIndent"),
        ("4", "SpaceBefore"),
        ("5", "SpaceAfter"),
        ("7", "AutoLeading"),
    ];
    let E::Array(runs) = runs else { return };
    let paragraphs = layer.paragraph_runs();
    let (mut at, mut next, mut end) = (0usize, 0usize, 0usize);
    for (run, part) in runs.iter_mut().zip(text.split_inclusive('\r')) {
        // The paragraph run the text starts in; the last one also has the empty text after it.
        while end <= at && next < paragraphs.len() {
            end = end.saturating_add(paragraphs.get(next).map_or(0, |p| p.len));
            next += 1;
        }
        at = at.saturating_add(part.len());
        let Some(paragraph) = next.checked_sub(1).and_then(|i| paragraphs.get(i)) else { return };
        let props = paragraph_properties(&paragraph.style, k);
        let keys: Vec<_> = KEYS.iter().filter_map(|(key, name)| Some((*key, props.get(name)?.clone()))).collect();
        set_paragraph_keys(run, &keys);
    }
}

/// A text object with `layer`'s paragraph layout, a view naming frame `frame` and empty style runs, for a layer the
/// file's block has no object for and no template to copy (#10308, #7698). Style runs are filled
/// by [`txt2_style_runs`] next.
fn fresh_text_object(frame: usize, text: &str, layer: &TextLayer, dpi: f32) -> E {
    let frame = i64::try_from(frame).unwrap_or(0);
    let view = E::Dict(vec![("0".into(), E::Array(vec![E::Dict(vec![("0".into(), E::Int(frame))])]))]);
    // One paragraph run per `\r`-terminated paragraph (lengths in UTF-16 code units), as
    // `edited_object` refits them. The reference refuses a run without properties (#29151).
    let mut paragraphs = default_paragraph_runs(text);
    set_paragraph_layout(&mut paragraphs, text, layer, 72.0 / if dpi.is_finite() && dpi > 0.0 { dpi } else { 72.0 });
    let model = E::Dict(vec![
        ("0".into(), E::String(text.to_string())),
        ("5".into(), E::Dict(vec![("0".into(), paragraphs)])),
        ("6".into(), E::Dict(vec![("0".into(), E::Array(vec![]))])),
    ]);
    E::Dict(vec![("0".into(), model), ("1".into(), view)])
}

/// The document's `Txt2` block for `objects`: `(TextIndex, layer)` pairs, one text object each
/// at the slot its `TextIndex` names (see [`set_text_index`] and [`text_index`]; an unused slot of a
/// block PhotoCraft wrote holds an empty text, one of a file's own block stays an empty dictionary),
/// carrying the automatic kerning mode of every pair (`/11`: 0 manual, 1 metrics, 2 optical) — the one thing EngineData can't say (`AutoKerning true` covers Metrics
/// and Optical alike). PSD export writes this block for the type layers it writes `TySh` data
/// for; [`apply_txt2`] reads it back. Numbers outside `0..=`[`MAX_TEXT_INDEX`] are skipped: the
/// slot array is sized by real text objects, never by a file's numbers.
///
/// `previous` is the block this replaces. One PhotoCraft wrote ([`is_native`]) counts as no previous
/// block: it is rebuilt whole on every save, so it follows later edits. For a file's own block, a kept object — one whose text is
/// unchanged — keeps everything the file held beyond the two regenerated keys (its model's text
/// and style runs): Photoshop stores glyph pen positions under `/21 /1` there, and a save with
/// no text edit must not drop them. Its own style runs keep every style key too: only their
/// auto-kern mode is set (split where a mode changes inside a run). An edited object — the
/// file's object at that slot, its text changed — keeps the object too, with its text replaced
/// and its run arrays refitted to the new text (#6968: a bare stub crashed Photoshop); only its
/// glyph pen positions, which belong to the old text, are dropped. Everything
/// else the file's block held — the other keys beside the text objects, objects no layer names —
/// is kept, and a block whose content comes out unchanged is returned byte for byte (#2374:
/// Photoshop refused files whose `Txt2` an unedited save had stripped).
pub fn build_txt2(objects: &[(i32, &TextLayer)], previous: Option<&[u8]>) -> Vec<u8> {
    // A refused restyle keeps the file's block, with the hyphenation settings, spacing and sets brought up to date.
    build_txt2_at(objects, previous, 72.0).unwrap_or_else(|_| keep_txt2(objects, previous))
}

/// The block `previous` for a save that could not rewrite it ([`build_txt2_at`] refused): as it
/// was, but with the hyphenation settings (#29151), the spacing (#29156), the tsume and the kinsoku and mojikumi sets of
/// `objects`, in the numbered objects and (but for tsume and the sets) in the older Photoshop's (`/DocumentObjects
/// /TextObjects`). The layers' own type data is
/// written anew, and a block still holding the settings from before an edit would be read over
/// it. An object whose text is no longer its layer's is left as it is: the import ignores it too.
/// A layer whose settings cannot be written ([`Txt2Error::ParagraphRunTooLarge`]) is counted by
/// [`keep_txt2_counting`]; the other layers are brought up to date all the same.
pub fn keep_txt2(objects: &[(i32, &TextLayer)], previous: Option<&[u8]>) -> Vec<u8> {
    keep_txt2_counting(objects, previous).0
}

/// [`keep_txt2`], and the number of layers whose hyphenation settings the block could not take:
/// their paragraph runs lose the settings they held (the layer's own type data then says them
/// on reopen, but for capitalized words, which only the block can hold) instead of keeping the
/// values from before the edit. A layer that has no object in the block to take them (no block,
/// no object at its slot, or text the object no longer has) is counted when it keeps capitalized
/// words off, the one setting only the block can hold.
pub fn keep_txt2_counting(objects: &[(i32, &TextLayer)], previous: Option<&[u8]>) -> (Vec<u8>, usize) {
    let (block, counts) = keep_txt2_full(objects, previous);
    (block, counts.refused)
}

/// What a save could not write to the block, for the export to say so.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Txt2Counts {
    /// Layers whose hyphenation settings the block could not take ([`build_txt2_counting`]).
    pub refused: usize,
    /// Slots of a block PhotoCraft wrote from nothing that stay empty ([`build_txt2_full`]).
    pub unfilled: usize,
    /// Layers with a paragraph run that could not be split between paragraphs of different kinsoku or mojikumi (too large,
    /// or past what a save may copy): the run keeps no set in the block, and the layer's own data has them.
    pub sets_lost: usize,
}

/// [`keep_txt2_counting`], with the layers whose kinsoku or mojikumi the block could not take counted too.
pub fn keep_txt2_full(objects: &[(i32, &TextLayer)], previous: Option<&[u8]>) -> (Vec<u8>, Txt2Counts) {
    let Some(previous) = previous else {
        return (Vec::new(), Txt2Counts { refused: objects.iter().filter(|(_, l)| holds_capitalized_off(l)).count(), ..Txt2Counts::default() });
    };
    let (block, counts) = refresh_txt2_paragraphs(objects, previous);
    (block.unwrap_or_else(|| previous.to_vec()), counts)
}

/// Whether `layer` keeps capitalized words whole off in some paragraph, a setting only the shared
/// text block holds.
fn holds_capitalized_off(layer: &TextLayer) -> bool {
    layer.paragraphs.iter().any(|p| !p.style.hyphenate_capitalized)
}

/// [`keep_txt2`]'s block, or `None` when it would be `previous` itself, with the number of layers
/// whose settings could not be written, and of those whose sets could not.
fn refresh_txt2_paragraphs(objects: &[(i32, &TextLayer)], previous: &[u8]) -> (Option<Vec<u8>>, Txt2Counts) {
    let lost = || Txt2Counts { refused: objects.iter().filter(|(_, l)| holds_capitalized_off(l)).count(), ..Txt2Counts::default() };
    let Some(mut block) = parse_txt2(previous) else { return (None, lost()) };
    let before = block.clone();
    refresh_older_spacing(&mut block, objects);
    let mut line_sets = Txt2Sets::read(Some(&block));
    line_sets.plan(objects.iter().map(|(_, layer)| *layer));
    let Some(E::Array(slots)) = block.get_mut("1").and_then(|o| o.get_mut("1")) else {
        // Only the older objects (if any) were brought up to date.
        return match block {
            _ if block == before => (None, lost()),
            E::Dict(items) => (Some(ed::write_bare(&items)), lost()),
            _ => (None, lost()),
        };
    };
    let mut refused = 0;
    let mut sets_lost = 0;
    for (index, layer) in objects {
        let object = usize::try_from(*index).ok().and_then(|i| slots.get_mut(i));
        let Some((object, mut model)) = object.and_then(|o| o.get("0").cloned().map(|model| (o, model))) else {
            refused += usize::from(holds_capitalized_off(layer));
            continue;
        };
        let text = model.get("0").and_then(E::as_str).unwrap_or_default();
        if text.strip_suffix('\r').unwrap_or(text).replace('\r', "\n") != layer.text {
            refused += usize::from(holds_capitalized_off(layer));
        } else {
            // The tsume in the object's style runs is read over the layer's own (EngineData's), so an
            // edit of it is made here too, as in a rewritten block: a run that says another one is
            // given the layer's, or loses it where the layer's differs along the text.
            if let Some(E::Array(runs)) = model.get_mut("6").and_then(|r| r.get_mut("0"))
                && !style_runs_match(layer, runs.as_slice(), "1", &["0", "0", "6"], |s, style| same_tsume(style.get(TXT2_TSUME), s))
            {
                put_txt2_tsume(runs, uniform_tsume(layer));
            }
            // A refused layer leaves the other layers' objects alone, and its own settings are
            // taken out of the block rather than left to be read over the layer's new ones.
            // (A refusal leaves the run list as it was.)
            if set_txt2_hyphenation(&mut model, layer).is_err() {
                clear_txt2_hyphenation(&mut model);
                refused += 1;
            }
            let spaced = super::spacing::set_txt2(&mut model, layer);
            sets_lost += usize::from(line_sets.set(&mut model, layer));
            put_model(object, model, spaced.changed);
        }
    }
    line_sets.store(&mut block);
    let counts = Txt2Counts { refused, sets_lost, ..Txt2Counts::default() };
    match block {
        _ if block == before => (None, counts),
        E::Dict(items) => (Some(ed::write_bare(&items)), counts),
        _ => (None, counts),
    }
}

/// Gives the text object `object` its text model `model`; with `spacing_changed`, the pen positions laid out with the old
/// spacing no longer apply and go.
fn put_model(object: &mut E, model: E, spacing_changed: bool) {
    object.set("0", model);
    if spacing_changed && let E::Dict(entries) = object {
        entries.retain(|(key, _)| key != "21");
    }
}

/// Brings the spacing (#29156) of the older Photoshop's objects (`/DocumentObjects /TextObjects`) of `block` up to date
/// with `objects`, for a block that is kept. An entry whose text is no longer its layer's is left as it is, as the
/// numbered objects are: a reader ignores it too.
fn refresh_older_spacing(block: &mut E, objects: &[(i32, &TextLayer)]) {
    let Some(E::Array(entries)) = block.get_mut("DocumentObjects").and_then(|o| o.get_mut("TextObjects")) else { return };
    for (index, layer) in objects {
        let Some(entry) = usize::try_from(*index).ok().and_then(|i| entries.get_mut(i)) else { continue };
        let text = format!("{}\r", layer.text.replace('\n', "\r"));
        if entry.path(&["Model", "Text"]).and_then(E::as_str) == Some(text.as_str())
            && let Some(model) = entry.get_mut("Model")
        {
            super::spacing::set_older(model, layer);
        }
    }
}

/// The keys of a `Txt2` paragraph's hyphenation settings, as [`txt2_hyphenation`] writes them.
const TXT2_HYPHENATION_KEYS: [&str; 7] = ["9", "10", "11", "12", "13", "14", "15"];

/// Takes the hyphenation settings (`/9` to `/15`) out of the paragraph runs of the `Txt2` text
/// model `model`, so a reader falls back to the layer's own type data for them.
fn clear_txt2_hyphenation(model: &mut E) {
    let Some(E::Array(runs)) = model.get_mut("5").and_then(|r| r.get_mut("0")) else { return };
    for run in runs {
        let Some(E::Dict(props)) = run.get_mut("0").and_then(|r| r.get_mut("0")).and_then(|s| s.get_mut("5")) else { continue };
        props.retain(|(key, _)| !TXT2_HYPHENATION_KEYS.contains(&key.as_str()));
    }
}

/// Refits an existing non-stub `Txt2` slot to `text` and `layer`'s grouped paragraph runs,
/// returning `Ok(None)` when there is no slot or the object is malformed, and
/// [`Txt2Error::ParagraphRunsNotRefitted`] when refitting any run array exceeds the copy budget.
fn refit_existing_slot(slot: Option<&E>, layer: &TextLayer, text: &str) -> Result<Option<E>, Txt2Error> {
    let Some(o) = slot else { return Ok(None) };
    let old_text = o.path(&["0", "0"]).and_then(E::as_str);
    let para_plan = grouped_para_plan(old_text, o.path(&["0", "5", "0"]).and_then(E::as_array), layer, "1")?;
    let plan = para_plan.as_deref().map_or(ParaPlan::PerParagraph, ParaPlan::Selected);
    match edited_object_with_paras(o, text, plan) {
        Ok(edited) => Ok(Some(edited)),
        Err(EditObjectError::BudgetExceeded) => Err(Txt2Error::ParagraphRunsNotRefitted),
        Err(EditObjectError::Malformed) => Ok(None),
    }
}

/// Data retained from a viewless slot (`is_stub(o) && !all_stubs`) while repairing its missing
/// `/1` view from a framed sibling.
struct RepairedStub<'a> {
    /// Non-empty `/0 /5 /0` paragraph runs the viewless slot already owned.
    para_runs: Option<Vec<E>>,
    /// The viewless slot's pre-edit `/0 /0` text, for mapping edited paragraphs to original runs.
    old_text: Option<String>,
    /// The viewless slot's `/0 /6` style-runs dict when its text and non-bare character style runs
    /// already match the layer (so paragraph-only repair keeps custom keys like `/99`).
    kept_style: Option<&'a E>,
    /// First `/0 /6 /0` run of the viewless slot when it carries a `/53` paint dict (preferred as
    /// `txt2_style_runs` base when rebuilding character styles).
    style_base: Option<&'a E>,
}

impl<'a> RepairedStub<'a> {
    fn from_slot(slot: Option<&'a E>, all_stubs: bool, layer: &TextLayer, text: &str, fonts: &[E], dpi: f32) -> Self {
        let Some(o) = slot.filter(|o| is_stub(o) && !all_stubs) else {
            return Self { para_runs: None, old_text: None, kept_style: None, style_base: None };
        };
        let para_runs = o.path(&["0", "5", "0"]).and_then(E::as_array).filter(|r| !r.is_empty()).map(<[E]>::to_vec);
        let old_text = o.path(&["0", "0"]).and_then(E::as_str).map(str::to_owned);
        let style_runs = o.path(&["0", "6", "0"]).and_then(E::as_array).filter(|r| !r.is_empty());
        let has_own_style = style_runs.is_some_and(|runs| {
            runs.iter().all(|r| matches!(r.path(&["0", "0", "6"]), Some(E::Dict(_))))
                && runs.iter().any(|r| matches!(r.path(&["0", "0", "6"]), Some(E::Dict(items)) if items.iter().any(|(k, _)| k != "0" && k != "11")))
        });
        let covers_text = style_runs.is_some_and(|runs| {
            runs.iter().try_fold(0i64, |acc, r| acc.checked_add(r.get("1").and_then(E::as_i64).filter(|&n| n >= 0)?)) == Some(utf16_len(text))
        });
        let kept_style =
            (has_own_style && covers_text && old_text.as_deref() == Some(text) && o.get("0").is_some_and(|m| txt2_style_matches(layer, m, fonts, dpi)))
                .then(|| o.path(&["0", "6"]))
                .flatten();
        let style_base = style_runs.and_then(<[E]>::first).filter(|r| r.path(&["0", "0", "6", "53"]).is_some());
        Self { para_runs, old_text, kept_style, style_base }
    }

    fn take_para(&mut self) -> Option<(Vec<E>, Option<String>)> {
        self.para_runs.take().map(|runs| (runs, self.old_text.take()))
    }

    fn file_base(&self, object: &E, model: &E) -> Option<E> {
        (!is_stub(object)).then(|| self.style_base.cloned().or_else(|| model.path(&["6", "0"]).and_then(E::as_array).and_then(<[E]>::first).cloned())).flatten()
    }
}

/// [`build_txt2`] for a document of `dpi` (the style runs of new and edited objects carry sizes
/// in the document's points, as EngineData does). An error when a restyle would lose a style's
/// fill colour or preserved paragraph data ([`Txt2Error`]); nothing is written then.
pub fn build_txt2_at(objects: &[(i32, &TextLayer)], previous: Option<&[u8]>, dpi: f32) -> Result<Vec<u8>, Txt2Error> {
    build_txt2_counting(objects, previous, dpi).map(|(block, _)| block)
}

/// Gives each empty slot of a PhotoCraft-native block the object of an empty text. It is the slot of a deleted layer,
/// whose number no layer has now, and the reference can refuse a block with an empty slot (#29964). More than
/// [`MAX_FILLED_SLOTS`] of them (a layer numbered far past the others) stay empty, to bound the copies: the number of slots
/// left empty in a block of ours is returned, for the export to say so ([`build_txt2_full`]).
fn fill_empty_slots(slots: &mut [E], native: bool, fonts: &mut Vec<E>, dpi: f32) -> Result<usize, Txt2Error> {
    let empty = |slot: &E| matches!(slot, E::Dict(items) if items.is_empty());
    if !native {
        return Ok(0);
    }
    let vacant = slots.iter().filter(|s| empty(s)).count();
    if vacant > MAX_FILLED_SLOTS {
        return Ok(vacant);
    }
    let blank = TextLayer::default();
    for (at, slot) in slots.iter_mut().enumerate().filter(|(_, s)| empty(s)) {
        let mut object = fresh_text_object(at, "\r", &blank, dpi);
        if let (Some(model), Some(runs)) = (object.get_mut("0"), txt2_style_runs(&blank, &minimal_txt2_style_run(), fonts, dpi, true)?) {
            model.set("6", E::Dict(vec![("0".into(), E::Array(runs))]));
        }
        *slot = object;
    }
    Ok(0)
}

/// Updates each unshared frame in `outer /0 /8 /0` to match its layer's shape, dropping stale
/// `/21` pen positions when a box frame becomes point text.
fn update_frame_shapes(outer: &mut E, slots: &mut [E], frame_shapes: Vec<(usize, usize, &TextLayer)>, native: bool) {
    let mut claims: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for frame in slots.iter().filter_map(|object| object_frame(object, true)) {
        *claims.entry(frame).or_default() += 1;
    }
    if let Some(E::Array(frames)) = outer.get_mut("0").and_then(|v| v.get_mut("8")).and_then(|v| v.get_mut("0")) {
        for (slot, frame, layer) in frame_shapes {
            let shape = &layer.shape;
            if claims.get(&frame) != Some(&1) {
                continue;
            }
            if let Some(entry) = frames.get_mut(frame) {
                if native {
                    *entry = crate::psd_path::native_frame(shape, layer.orientation == Orientation::Vertical);
                    continue;
                }
                let box_to_point =
                    matches!(shape, TextShape::Point) && entry.get("0").is_some_and(|frame| crate::psd_path::frame_kind(frame) == crate::psd_path::BOX_FRAME);
                crate::psd_path::update_frame(entry, shape);
                if box_to_point && let Some(E::Dict(object)) = slots.get_mut(slot) {
                    // Pen positions laid out in the old paragraph rectangle no longer apply.
                    object.retain(|(key, _)| key != "21");
                }
            }
        }
    }
}

/// [`build_txt2_at`], and the number of layers whose hyphenation settings the block could not take
/// ([`Txt2Error::ParagraphRunTooLarge`]): their objects are written without those settings, the
/// other layers' as usual, so one layer's refusal never costs another its object (Optical
/// kerning and the other settings only the block holds). The settings are then read from the
/// layer's own type data on reopen, but for capitalized words, which only the block can hold.
pub fn build_txt2_counting(objects: &[(i32, &TextLayer)], previous: Option<&[u8]>, dpi: f32) -> Result<(Vec<u8>, usize), Txt2Error> {
    build_txt2_full(objects, previous, dpi).map(|(block, counts)| (block, counts.refused))
}

/// [`build_txt2_counting`], and what else the block could not take ([`Txt2Counts`]): the number of slots of a block
/// PhotoCraft wrote from nothing that stay empty because more than [`MAX_FILLED_SLOTS`] of them were vacant (a layer numbered
/// far past the others), which the reference can refuse (#29964), 0 for a file's own block; and the number of layers
/// whose kinsoku or mojikumi a paragraph run could not carry.
pub fn build_txt2_full(objects: &[(i32, &TextLayer)], previous: Option<&[u8]>, dpi: f32) -> Result<(Vec<u8>, Txt2Counts), Txt2Error> {
    let mut refused = 0usize;
    let mut sets_lost = 0usize;
    let prev = previous.and_then(parse_txt2).filter(|p| !is_native(p));
    let prev_objects: &[E] = prev.as_ref().and_then(|p| p.path(&["1", "1"]).and_then(E::as_array)).unwrap_or(&[]);
    let mut slots: Vec<E> = prev_objects.to_vec();
    // The older Photoshop's objects (#6971): named keys at `/DocumentObjects /TextObjects`
    // instead of the numbered `/1 /1`, one entry per layer by `TextIndex` position (the same
    // numbering the slots take), its text under `Model /Text` and its run lengths under `/Length`.
    // Photoshop re-renders a type layer from this copy when the file has one, so an edit that
    // left the old text here showed the old text back on reopen. The entries are only ever edited
    // in place, never grown: a layer the block has no entry for has no stale copy to fix.
    let mut td: Option<Vec<E>> = prev.as_ref().and_then(|p| p.path(&["DocumentObjects", "TextObjects"])).and_then(E::as_array).map(<[E]>::to_vec);
    let mut td_changed = false;
    // The legacy block's font list (`DocumentResources /FontSet /Resources`), which its style runs index.
    let mut td_fonts: Vec<E> =
        prev.as_ref().and_then(|p| p.path(&["DocumentResources", "FontSet", "Resources"])).and_then(E::as_array).map(<[E]>::to_vec).unwrap_or_default();
    let td_fonts_before = td_fonts.len();
    let mut fonts: Vec<E> = prev.as_ref().and_then(|p| p.path(&["0", "1", "0"]).and_then(E::as_array)).map(<[E]>::to_vec).unwrap_or_default();
    let fonts_before = fonts.len();
    // A PhotoCraft-native block: the document had no `Txt2` of its own, or its block is one PhotoCraft wrote
    // ([`is_native`]; it counts as no previous block and is rebuilt whole, #10308). Only such a
    // block gets the fresh objects, minimal style runs, seeded font list and frame
    // list below, and an empty text in each unused slot (up to [`MAX_FILLED_SLOTS`] of them); a file's own block (Photoshop's, any era) is written as before (#2374, #7698).
    let native = prev.is_none();
    let mut line_sets = Txt2Sets::read(prev.as_ref());
    line_sets.plan(objects.iter().map(|(_, layer)| *layer));
    let seed_empty = native;
    // Looked up once per save, not per layer: a crafted block with many objects must not cost
    // a pass over all of them for every type layer.
    let all_stubs = prev_objects.iter().all(is_stub);
    // A template is copied once per new layer, so a large one is skipped (the stub is written).
    // Skip `/5` during eligibility checking because fresh/repaired objects replace `/5` immediately.
    let template =
        prev_objects.iter().rev().find(|o| names_one_frame(o) && fits(o, &mut { TEMPLATE_NODES }) && edited_object_with_paras(o, "\r", ParaPlan::Skip).is_ok());
    let td_para_sheets: &[E] =
        prev.as_ref().and_then(|p| p.path(&["DocumentResources", "ParagraphSheetSet", "Resources"])).and_then(E::as_array).unwrap_or(&[]);
    let para_sheets: &[E] = prev.as_ref().and_then(|p| p.path(&["0", "6", "0"])).and_then(E::as_array).unwrap_or(&[]);
    let para_sheet_ref = fresh_para_sheet_ref(prev.as_ref(), template);
    // The frame each written object is drawn in, with its layer's shape (type on a path lives
    // only in the frame, #7962).
    let mut frame_shapes: Vec<(usize, usize, &TextLayer)> = Vec::new();
    // A new or rebuilt object must not be drawn in a frame another object is drawn in: the two
    // layers would share one shape. The frames the file's objects name are taken; a free one is
    // found past the frame list and the slots (`pad_frames` adds it).
    let frame_count = prev.as_ref().and_then(|p| p.path(&["0", "8", "0"])).and_then(E::as_array).map(<[E]>::len);
    let mut taken: std::collections::HashSet<usize> = prev_objects.iter().filter_map(|o| object_frame(o, true)).collect();
    let slot_count =
        objects.iter().filter_map(|(i, _)| usize::try_from(*i).ok().filter(|_| (0..=MAX_TEXT_INDEX).contains(i))).map(|i| i + 1).max().unwrap_or(0);
    let mut next_free = frame_count.unwrap_or(0).max(prev_objects.len()).max(slot_count);
    // The frame list grows only for the frames handed out here, never for a frame number an
    // object the file kept names past its list.
    let mut frames_needed = 0usize;
    // Whether every layer has an entry in the older Photoshop's list (#23443), and whether every
    // such entry says what the layer says or was rewritten to (a mismatch an entry can't take, or
    // a Txt2-only setting it can't give back, needs the numbered objects): see below.
    let mut all_in_td = true;
    let mut td_all_match = true;
    for (index, layer) in objects {
        if !(0..=MAX_TEXT_INDEX).contains(index) {
            continue;
        }
        let text = format!("{}\r", layer.text.replace('\n', "\r"));
        let modes = txt2_mode_runs(layer);
        let at = *index as usize;
        all_in_td &= td.as_ref().is_some_and(|entries| entries.get(at).is_some());
        // The older Photoshop's copy of this object (#6971), refitted like the numbered one below.
        let mut td_para_failed = false;
        if let Some(entries) = td.as_mut() {
            let (changed, matches, para_failed) = td_refit_entry(entries, at, layer, &text, &mut td_fonts, td_para_sheets, dpi)?;
            td_changed |= changed;
            td_all_match &= matches;
            td_para_failed = para_failed;
        }
        // A stub an earlier save wrote beside Photoshop's objects counts as no object at all, so
        // its missing view is repaired from a framed sibling (below); capture any `/5` paragraph
        // runs and matching non-bare `/6` character runs the viewless object already owned so frame
        // repair updates them in place instead of replacing them from the sibling.
        let mut repaired_stub = RepairedStub::from_slot(prev_objects.get(at), all_stubs, layer, &text, &fonts, dpi);
        let slot = prev_objects.get(at).filter(|o| !is_stub(o) || all_stubs);
        let text_matches = slot.and_then(|o| o.path(&["0", "0"])).and_then(E::as_str) == Some(text.as_str());
        let style_matches = text_matches && slot.and_then(|o| o.get("0")).is_some_and(|m| txt2_style_matches(layer, m, &fonts, dpi));
        let has_para = slot.and_then(|o| o.path(&["0", "5", "0"]).and_then(E::as_array)).is_some_and(|runs| !runs.is_empty());
        let para_matches =
            text_matches && !(td_para_failed && !has_para) && slot.and_then(|o| o.get("0")).is_some_and(|m| txt2_para_matches(layer, m, para_sheets, dpi));
        // Kept only while its style runs still say what the layer says (#8415): Photoshop reads
        // the character style from them, so a style-only edit (font, faux bold, size, …) must
        // restyle the object the way an edited one is, or the file's old style shows on reopen.
        // A paragraph-only edit (text and character style unchanged, paragraph changed) keeps the
        // object and its character style runs intact via `with_modes`, only stripping stale `/21`
        // pen positions and syncing paragraph runs so unmodeled keys in later character runs
        // survive and an oversized fill-colour dict is never restyled.
        let kept = (style_matches && para_matches).then_some(()).and(slot);
        let para_only = (style_matches && !para_matches).then_some(()).and(slot);
        // An edited object (#6968): the file's object at this slot with its text or style changed.
        // It keeps the file's structure — paragraph runs (grouped by style/source run so merged
        // bullet lists stay merged), the view naming its frame, the rest — with every run array
        // refitted to the new text. If refitting an existing object's `/5` paragraph runs exceeds
        // the copy budget, refuse rather than degrading the slot to a stub without warning.
        let edited = if kept.is_none() && para_only.is_none() { refit_existing_slot(slot, layer, &text)? } else { None };
        // A new object (#7698): a layer the file's block has no object for (a type layer added
        // here) takes the shape of one of the file's own objects, refitted the same way, with its
        // view naming its own frame. A bare stub beside Photoshop's objects, its slot without a
        // frame in `/0 /8 /0`, made Photoshop and Photopea refuse the file. A slot whose object
        // can't be refitted keeps the frame that object was drawn in.
        let fresh = (kept.is_none() && para_only.is_none() && edited.is_none())
            .then(|| {
                // Without a template, only a PhotoCraft-native block gets a fresh object; a file's
                // block keeps the stub it always got.
                if template.is_none() && !native {
                    return None;
                }
                let own = slot.and_then(|o| object_frame(o, true)).filter(|f| frame_count.is_some_and(|n| *f < n));
                let frame = match own {
                    Some(f) => f,
                    None if (frame_count.is_some() || template.is_none()) && taken.contains(&at) => {
                        while taken.contains(&next_free) {
                            next_free += 1;
                        }
                        if next_free > MAX_TEXT_INDEX as usize { at } else { next_free }
                    }
                    None => at,
                };
                // Prefer a file object as template (#7698); otherwise an object of the layer's own with a
                // view naming its own frame so a PhotoCraft-native Txt2 still opens (#10308).
                let object = match template {
                    Some(template) => new_object(template, frame, &text)?,
                    None => fresh_text_object(frame, &text, layer, dpi),
                };
                taken.insert(frame);
                frames_needed = frames_needed.max(frame.saturating_add(1));
                Some(object)
            })
            .flatten();
        let stub_style_kept = repaired_stub.kept_style.is_some();
        let reuse = kept.is_some() || para_only.is_some() || edited.is_some() || stub_style_kept;
        let keep_style_runs = kept.is_some() || para_only.is_some() || stub_style_kept;
        let is_edited = edited.is_some() || para_only.is_some();
        let is_fresh = fresh.is_some();
        let mut object = kept.or(para_only).cloned().or(edited).or(fresh).unwrap_or_else(E::dict);
        if para_only.is_some()
            && let E::Dict(items) = &mut object
        {
            items.retain(|(k, _)| k != "21");
        }
        let mut model = object.get("0").cloned().filter(|m| matches!(m, E::Dict(_))).unwrap_or_else(E::dict);
        if let Some(stub_6) = repaired_stub.kept_style {
            model.set("6", stub_6.clone());
        }
        // When an uneditable legacy `ParagraphRun` could not take a paragraph edit and the
        // selected slot has no `/5` paragraph data (new or existing numbered stub), populate `/5`
        // without rebuilding `/6`, while keeping ordinary bare stubs free of native `/5`
        // scaffolding (#10308).
        // A native block's `fresh_text_object` already writes clean `/5` runs using only
        // `NATIVE_PARAGRAPH_KEYS` so `is_native` stays true across saves (#31542).
        let para_sync = ParaSync::choose(&model, repaired_stub.take_para(), is_fresh && !native, td_para_failed, is_edited, para_sheet_ref);
        sync_txt2_para_runs(&mut model, layer, dpi, para_sync)?;
        // A new or edited object takes the layer's own style: Photoshop reads the character style
        // from these runs, so the template's (or the old text's) would show, and come back on
        // reopen. They are built on one of the object's own runs, every key Photoshop wrote kept;
        // without a template run, a minimal base is filled the same way (#10308).
        let styled = if keep_style_runs {
            None
        } else {
            let file_base = repaired_stub.file_base(&object, &model);
            match file_base.or_else(|| native.then(minimal_txt2_style_run)) {
                Some(base) => txt2_style_runs(layer, &base, &mut fonts, dpi, seed_empty)?,
                None => None,
            }
        };
        // The file's own runs, moved out of the model (it gets the runs written below), so keeping
        // them copies nothing.
        let file_runs = if reuse && styled.is_none() {
            model
                .get_mut("6")
                .and_then(|r| r.get_mut("0"))
                .and_then(|r| match std::mem::replace(r, E::Array(Vec::new())) {
                    E::Array(runs) => Some(runs),
                    other => {
                        *r = other;
                        None
                    }
                })
                .and_then(|runs| with_modes(runs, &modes))
                .map(|mut runs| {
                    if !keep_style_runs {
                        put_txt2_tsume(&mut runs, uniform_tsume(layer));
                    }
                    runs
                })
        } else {
            None
        };
        let runs = styled.or(file_runs).unwrap_or_else(|| {
            modes
                .iter()
                .map(|&(mode, len)| {
                    // `<< /0 << /0 << /0 () /6 << /0 0 /11 mode >> >> >> /1 len >>`.
                    let style = E::Dict(vec![("0".into(), E::Int(0)), ("11".into(), E::Int(mode))]);
                    let data = E::Dict(vec![("0".into(), E::String(String::new())), ("6".into(), style)]);
                    E::Dict(vec![("0".into(), E::Dict(vec![("0".into(), data)])), ("1".into(), E::Int(len as i64))])
                })
                .collect()
        });
        model.set("0", E::String(text));
        // A layer whose settings the block cannot take does not stop the others: its object is
        // written all the same, without the settings (a reader then takes them from the layer's
        // own type data), and the layer is counted.
        if set_txt2_hyphenation(&mut model, layer).is_err() {
            clear_txt2_hyphenation(&mut model);
            refused += 1;
        }
        // After the hyphenation, which gives a model without paragraph runs the ones it needs for capitalized words; the
        // spacing gives them itself when a paragraph's ranges are not the defaults.
        let spaced = super::spacing::set_txt2(&mut model, layer);
        sets_lost += usize::from(line_sets.set(&mut model, layer));
        match model.get_mut("6") {
            Some(style_run @ E::Dict(_)) => style_run.set("0", E::Array(runs)),
            _ => model.set("6", E::Dict(vec![("0".into(), E::Array(runs))])),
        }
        put_model(&mut object, model, spaced.changed);
        if let Some(frame) = object_frame(&object, true) {
            frame_shapes.push((at, frame, layer));
        }
        if slots.len() <= at {
            slots.resize(at + 1, E::dict());
        }
        if let Some(slot) = slots.get_mut(at) {
            *slot = object;
        }
    }
    let unfilled = fill_empty_slots(&mut slots, native, &mut fonts, dpi)?;
    // The outer dictionary keeps whatever the block held (`/98` version, block extras, …), and
    // `/1` whatever it holds beside the text objects. A PhotoCraft-native block gets a frame list
    // (`/0 /8 /0`) so each object's view can name a frame (#10308, #7698); a file's block is never
    // given a frame list it didn't have (#2374), and a `/0` only for a set picked for a paragraph.
    let mut outer = prev.clone().unwrap_or_else(|| {
        E::Dict(vec![
            ("98".into(), E::Dict(vec![("0".into(), E::Int(14))])),
            ("0".into(), E::Dict(vec![("8".into(), E::Dict(vec![("0".into(), E::Array(vec![]))]))])),
        ])
    });
    pad_frames(&mut outer, slots.len().max(frames_needed));
    // A frame follows its layer's shape. Never rewrite a shared frame: unexported objects kept
    // from the input block can still use it.
    update_frame_shapes(&mut outer, &mut slots, frame_shapes, native);
    // Write the font list whenever it grew. Create `/0/1` only in a PhotoCraft-native block;
    // otherwise leave the file's `/0` alone (#2374).
    if fonts.len() != fonts_before
        && let Some(doc @ E::Dict(_)) = outer.get_mut("0")
    {
        match doc.get_mut("1") {
            Some(list @ E::Dict(_)) => list.set("0", E::Array(fonts)),
            _ if seed_empty => {
                doc.set("1", E::Dict(vec![("0".into(), E::Array(fonts))]));
            }
            _ => {}
        }
    }
    line_sets.store(&mut outer);
    if native && let Some(doc @ E::Dict(_)) = outer.get_mut("0") {
        doc.set("6", E::Dict(vec![("0".into(), E::Array(vec![native_paragraph_sheet()]))]));
    }
    // A file's block that holds only the older Photoshop's objects (no numbered `/1 /1`) gets no
    // numbered list while those objects still say everything about every layer (text, style and
    // auto-kern mode): an unedited save then writes the block back byte for byte (#23443). An
    // edit, or a layer with no older entry, still gets the numbered objects it always got.
    let older_only = !native && prev.as_ref().is_some_and(|p| p.path(&["1", "1"]).is_none()) && td.is_some() && all_in_td && td_all_match && !td_changed;
    if !older_only {
        match outer.get_mut("1") {
            Some(objs @ E::Dict(_)) => objs.set("1", E::Array(slots)),
            _ if native => outer.set("1", E::Dict(vec![("0".into(), E::Dict(vec![("2".into(), E::Int(0))])), ("1".into(), E::Array(slots))])),
            _ => outer.set("1", E::Dict(vec![("1".into(), E::Array(slots))])),
        }
    }
    // The older Photoshop's objects, whatever the loop fixed in them (an untouched list is left
    // exactly as the file has it, so the byte-for-byte return below still holds).
    if td_changed
        && let Some(entries) = td
        && let Some(objects @ E::Dict(_)) = outer.get_mut("DocumentObjects")
    {
        objects.set("TextObjects", E::Array(entries));
        if td_fonts.len() != td_fonts_before
            && let Some(set @ E::Dict(_)) = outer.get_mut("DocumentResources").and_then(|r| r.get_mut("FontSet"))
        {
            set.set("Resources", E::Array(td_fonts));
        }
    }
    // Nothing changed: the file's own bytes (writing them back would re-encode strings and numbers).
    if let (Some(bytes), Some(p)) = (previous, &prev)
        && *p == outer
    {
        return Ok((bytes.to_vec(), Txt2Counts { refused, unfilled, sets_lost }));
    }
    let block = match outer {
        E::Dict(items) => ed::write_bare(&items),
        // Unreachable: `parse_txt2` and the fallback above both yield a dictionary.
        _ => ed::write_bare(&[]),
    };
    Ok((block, Txt2Counts { refused, unfilled, sets_lost }))
}

/// The largest EngineData `AntiAlias` number a platform-mode file keeps; the named modes are 0-4.
const MAX_PLATFORM_ANTIALIAS: f64 = 255.0;

/// Updates (or creates) an EngineData tree for `layer`.
pub fn build_engine_data(layer: &TextLayer, template: Option<E>, dpi: f32) -> E {
    let k = 72.0 / if dpi.is_finite() && dpi > 0.0 { dpi } else { 72.0 };
    let fresh = || E::Dict(vec![("EngineDict".into(), E::dict()), ("ResourceDict".into(), E::dict())]);
    // The template comes from the PSD: it may not be a dictionary or may lack `EngineDict`.
    let mut e = match template {
        Some(t @ E::Dict(_)) => t,
        _ => fresh(),
    };
    if !matches!(e.get("EngineDict"), Some(E::Dict(_))) {
        e.set("EngineDict", E::dict());
    }
    let runs = layer.char_runs();
    let paras = layer.paragraph_runs();
    let text = layer.text.replace('\n', "\r");
    let ed_text = format!("{text}\r");

    // Fonts: keep the template's font list and append new PostScript names.
    let mut fonts: Vec<String> = e
        .path(&["ResourceDict", "FontSet"])
        .and_then(E::as_array)
        .map(|a| a.iter().map(|f| f.get("Name").and_then(E::as_str).unwrap_or("").to_string()).collect())
        .unwrap_or_default();
    let mut font_index = |ps: String| match fonts.iter().position(|f| *f == ps) {
        Some(i) => i,
        None => {
            fonts.push(ps);
            fonts.len() - 1
        }
    };
    let old_style = template_runs(&e, "StyleRun");
    let old_para = template_runs(&e, "ParagraphRun");
    let shift = OffsetMap::new(e.path(&["EngineDict", "Editor", "Text"]).and_then(E::as_str), &ed_text);
    // The template's starts are offsets in the old text: one inside a surrogate pair of the new
    // text can't be a cut, or the importer would read that run as a whole character.
    let mut pair_halves = Vec::new();
    let mut at = 0i64;
    for c in ed_text.chars() {
        if c.len_utf16() == 2 {
            pair_halves.push(at + 1);
        }
        at += c.len_utf16() as i64;
    }
    // Each output run is a model run piece: its model data and the template run it keeps keys from.
    let mut datas = Vec::new();
    let mut pieces = Vec::new();
    let mut at16 = 0i64;
    for (ri, pair, n) in pair_runs(&ed_text, &runs) {
        let Some(r) = runs.get(ri) else { continue };
        let fi = font_index(postscript_for(&r.style));
        let mut data = style_sheet_data(&r.style, fi, k);
        data.set("AutoKerning", E::Bool(pair.0));
        data.set("Kerning", E::Int(pair.1));
        // Keys the model doesn't hold (language, stroke, no-break, ...) stay as the run at the
        // same place had them, so a model run splits where the template's runs do; an OpenType
        // key the model leaves out means off, so it goes.
        let end = at16 + n as i64;
        let (old_at, old_end) = (shift.old_of(at16), shift.old_of(end));
        let first = old_style.partition_point(|(start, _)| *start <= old_at);
        let cuts = old_style[first..]
            .iter()
            .map(|(start, _)| *start)
            .take_while(|s| *s < old_end)
            .map(|s| shift.new_of(s))
            .filter(|s| *s > at16 && *s < end && pair_halves.binary_search(s).is_err());
        let mut from = at16;
        for to in cuts.chain([end]) {
            if to <= from && to != end {
                continue;
            }
            pieces.push((datas.len(), run_index(&old_style, shift.old_of(from)), from == at16, to - from));
            from = to;
        }
        datas.push(data);
        at16 = end;
    }
    let (sruns, slens) = style_runs(&datas, pieces, &old_style);
    // Paragraphs keep the keys of the template paragraph their text starts in.
    let mut para_at = Vec::with_capacity(paras.len());
    let mut at = 0usize;
    let mut at16 = 0i64;
    for (i, p) in paras.iter().enumerate() {
        let piece = &text[at..at + p.len];
        at += p.len;
        let mut n = utf16_len(piece);
        if i + 1 == paras.len() {
            n += 1;
        }
        para_at.push((run_index(&old_para, shift.old_of(at16)), n));
        at16 += n;
    }
    let old_props: Vec<_> = old_para.iter().map(|(_, r)| r.path(&["ParagraphSheet", "Properties"])).collect();
    let old_props = affordable(&old_props, para_at.iter().map(|p| p.0));
    let old_adj: Vec<_> = old_para.iter().map(|(_, r)| r.get("Adjustments")).collect();
    let old_adj = affordable(&old_adj, para_at.iter().map(|p| p.0));
    let resources = e.get("ResourceDict").or_else(|| e.get("DocumentResources"));
    let mut sets = LineSets::read(resources);
    let normal = resources.and_then(|r| r.get("TheNormalParagraphSheet")).and_then(E::as_i64).and_then(|i| usize::try_from(i).ok());
    let sheets = resources.and_then(|r| r.get("ParagraphSheetSet")).and_then(E::as_array).unwrap_or_default();
    let normal_props = normal.and_then(|i| sheets.get(i)).or(sheets.first()).and_then(|s| s.get("Properties"));
    let mut pruns = Vec::new();
    let mut plens = Vec::new();
    for (p, (old, n)) in paras.iter().zip(para_at) {
        // Composer and `LeadingType` aren't in the model (nor are the kinsoku and mojikumi sets, nor the spacing):
        // the paragraph the text came from keeps them.
        let adj = old.and_then(|i| old_adj.get(i)).and_then(Option::as_ref).cloned().unwrap_or_else(default_paragraph_adjustments);
        let old = old.and_then(|i| old_props.get(i)).and_then(Option::as_ref);
        let mut props = paragraph_properties(&p.style, k);
        // `LeadingType` 0 is only our default for a paragraph that has none.
        if let (E::Dict(items), Some(_)) = (&mut props, old.and_then(|o| o.get("LeadingType"))) {
            items.retain(|(key, _)| key != "LeadingType");
        }
        let mut props = over(old, props, &[]);
        sets.set(&mut props, &p.style, &[normal_props]);
        pruns.push(E::Dict(vec![
            ("ParagraphSheet".into(), E::Dict(vec![("DefaultStyleSheet".into(), E::Int(0)), ("Properties".into(), props)])),
            ("Adjustments".into(), adj),
        ]));
        plens.push(E::Int(n));
    }

    let Some(dict) = e.get_mut("EngineDict") else {
        return fresh();
    };
    let mut editor = dict.get("Editor").cloned().unwrap_or_else(E::dict);
    editor.set("Text", E::String(ed_text));
    dict.set("Editor", editor);
    let mut pr = dict.get("ParagraphRun").cloned().unwrap_or_else(E::dict);
    if pr.get("DefaultRunData").is_none() {
        pr.set(
            "DefaultRunData",
            E::Dict(vec![
                ("ParagraphSheet".into(), E::Dict(vec![("DefaultStyleSheet".into(), E::Int(0)), ("Properties".into(), E::dict())])),
                ("Adjustments".into(), default_paragraph_adjustments()),
            ]),
        );
    }
    pr.set("RunArray", E::Array(pruns));
    pr.set("RunLengthArray", E::Array(plens));
    if pr.get("IsJoinable").is_none() {
        pr.set("IsJoinable", E::Int(1));
    }
    dict.set("ParagraphRun", pr);
    let mut sr = dict.get("StyleRun").cloned().unwrap_or_else(E::dict);
    if sr.get("DefaultRunData").is_none() {
        sr.set("DefaultRunData", E::Dict(vec![("StyleSheet".into(), E::Dict(vec![("StyleSheetData".into(), E::dict())]))]));
    }
    sr.set("RunArray", E::Array(sruns));
    sr.set("RunLengthArray", E::Array(slens));
    if sr.get("IsJoinable").is_none() {
        sr.set("IsJoinable", E::Int(2));
    }
    dict.set("StyleRun", sr);
    let antialias = match layer.antialias {
        AntiAlias::None => 0,
        AntiAlias::Crisp => 1,
        AntiAlias::Strong => 2,
        AntiAlias::Smooth => 3,
        AntiAlias::Sharp => 4,
        // The platform modes have no number of their own here that we know; the `AntA`
        // descriptor carries the exact mode. A platform-mode file keeps its own number (7 in the
        // corpora); otherwise Smooth is the closest.
        AntiAlias::Windows | AntiAlias::WindowsLcd => dict
            .get("AntiAlias")
            .and_then(E::as_f64)
            .filter(|n| n.is_finite() && n.fract() == 0.0 && (5.0..=MAX_PLATFORM_ANTIALIAS).contains(n))
            .map_or(3, |n| n as i64),
    };
    dict.set("AntiAlias", E::Int(antialias));
    dict.set("UseFractionalGlyphWidths", E::Bool(layer.fractional_widths));
    let (shape_type, box_bounds) = match &layer.shape {
        // Type on a path: the path goes into the layer's `Txt2` frame ([`build_txt2`], #7962),
        // which only a file that already has a `Txt2` object for the layer gets; EngineData
        // keeps it as point text, one line for readers (and files) without that frame.
        TextShape::Point | TextShape::Path { .. } => (0, None),
        TextShape::Box { x, y, width, height } => (1, Some([*x, *y, x + width, y + height])),
        // PSD area type is not written yet: the layer saves as paragraph text over the path's
        // bounds, so Photoshop opens it with the same text wrapping in a rectangle.
        TextShape::Area { path } => match crate::area::path_bounds(path) {
            Some((x0, y0, x1, y1)) => (1, Some([x0 as f32, y0 as f32, x1 as f32, y1 as f32])),
            None => (0, None),
        },
    };
    let mut photoshop = E::Dict(vec![("ShapeType".into(), E::Int(shape_type))]);
    match box_bounds {
        None => photoshop.set("PointBase", E::Array(vec![real(0.0), real(0.0)])),
        Some(b) => photoshop.set("BoxBounds", E::Array(b.iter().map(|v| real(*v)).collect())),
    }
    photoshop.set(
        "Base",
        E::Dict(vec![
            ("ShapeType".into(), E::Int(shape_type)),
            ("TransformPoint0".into(), E::Array(vec![real(1.0), real(0.0)])),
            ("TransformPoint1".into(), E::Array(vec![real(0.0), real(1.0)])),
            ("TransformPoint2".into(), E::Array(vec![real(0.0), real(0.0)])),
        ]),
    );
    // EngineData writing direction and procession, as Photoshop writes vertical type: 2 and 1
    // (horizontal: 0 and 0). The descriptor's `Ornt` agrees.
    let writing = if layer.orientation == Orientation::Vertical { 2 } else { 0 };
    let child = E::Dict(vec![
        ("ShapeType".into(), E::Int(shape_type)),
        ("Procession".into(), E::Int(i64::from(writing == 2))),
        ("Lines".into(), E::Dict(vec![("WritingDirection".into(), E::Int(writing)), ("Children".into(), E::Array(vec![]))])),
        ("Cookie".into(), E::Dict(vec![("Photoshop".into(), photoshop)])),
    ]);
    dict.set(
        "Rendered",
        E::Dict(vec![
            ("Version".into(), E::Int(1)),
            ("Shapes".into(), E::Dict(vec![("WritingDirection".into(), E::Int(writing)), ("Children".into(), E::Array(vec![child]))])),
        ]),
    );

    for key in ["ResourceDict", "DocumentResources"] {
        if key == "DocumentResources" && e.get(key).is_none() {
            // A copy of the finished `ResourceDict` has the sets. Without one, the paragraphs' indices need their lists here.
            let copy = e.get("ResourceDict").cloned();
            let mut rd = copy.clone().unwrap_or_else(E::dict);
            if copy.is_none() {
                sets.store(&mut rd);
            }
            e.set(key, rd);
            continue;
        }
        let Some(rd) = e.get_mut(key) else { continue };
        let fontset = font_set(&fonts, rd.get("FontSet"));
        rd.set("FontSet", fontset);
        sets.store(rd);
        if rd.get("StyleSheetSet").is_none() {
            let base = runs.first().map(|r| r.style.clone()).unwrap_or_default();
            rd.set(
                "StyleSheetSet",
                E::Array(vec![E::Dict(vec![("Name".into(), E::String("Normal RGB".into())), ("StyleSheetData".into(), style_sheet_data(&base, 0, k))])]),
            );
        }
        if rd.get("ParagraphSheetSet").is_none() {
            rd.set(
                "ParagraphSheetSet",
                E::Array(vec![E::Dict(vec![
                    ("Name".into(), E::String("Normal RGB".into())),
                    ("DefaultStyleSheet".into(), E::Int(0)),
                    ("Properties".into(), paragraph_properties(&ParagraphStyle::default(), k)),
                ])]),
            );
        }
        for (k2, v) in [("TheNormalStyleSheet", 0), ("TheNormalParagraphSheet", 0)] {
            if rd.get(k2).is_none() {
                rd.set(k2, E::Int(v));
            }
        }
    }
    e
}

/// The template's runs of `EngineDict/<key>`, each with its UTF-16 start offset. A template
/// whose lengths don't pair up with its runs (missing, short, not numbers or not positive) gives
/// no runs: its starts can't be trusted to say which run covers a place.
fn template_runs(e: &E, key: &str) -> Vec<(i64, E)> {
    let runs = e.path(&["EngineDict", key, "RunArray"]).and_then(E::as_array).unwrap_or_default();
    let lens = e.path(&["EngineDict", key, "RunLengthArray"]).and_then(E::as_array).unwrap_or_default();
    if runs.len() != lens.len() {
        return Vec::new();
    }
    let mut at = 0i64;
    let mut out = Vec::with_capacity(runs.len());
    for (r, n) in runs.iter().zip(lens) {
        let Some(n) = n.as_f64().filter(|n| n.is_finite() && *n >= 1.0) else {
            return Vec::new();
        };
        out.push((at, r.clone()));
        at = at.saturating_add(n as i64);
    }
    out
}

/// Maps UTF-16 offsets between the template's text and the new text, which differ by one edit:
/// the common prefix and suffix line up, and the changed middle maps position by position
/// (clamped to the other side's middle).
struct OffsetMap {
    prefix: i64,
    suffix: i64,
    old_len: i64,
    new_len: i64,
}

impl OffsetMap {
    /// A template without text maps every offset to itself.
    fn new(old: Option<&str>, new: &str) -> Self {
        let new: Vec<u16> = new.encode_utf16().collect();
        let old: Vec<u16> = old.map_or_else(|| new.clone(), |o| o.encode_utf16().collect());
        let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
        let room = old.len().min(new.len()) - prefix;
        let suffix = old.iter().rev().zip(new.iter().rev()).take(room).take_while(|(a, b)| a == b).count();
        Self { prefix: prefix as i64, suffix: suffix as i64, old_len: old.len() as i64, new_len: new.len() as i64 }
    }

    fn old_of(&self, new: i64) -> i64 {
        if new >= self.new_len - self.suffix {
            new + self.old_len - self.new_len
        } else if new <= self.prefix {
            new
        } else {
            self.prefix + (new - self.prefix).min(self.old_len - self.prefix - self.suffix)
        }
    }

    fn new_of(&self, old: i64) -> i64 {
        if old >= self.old_len - self.suffix {
            old + self.new_len - self.old_len
        } else if old <= self.prefix {
            old
        } else {
            self.prefix + (old - self.prefix).min(self.new_len - self.prefix - self.suffix)
        }
    }
}

/// The output style runs and their lengths for `pieces` (the index of the model data in `datas`,
/// the template run it keeps keys from, whether it starts a model run, and its UTF-16 length);
/// adjacent pieces of one model run that come out the same merge.
fn style_runs(datas: &[E], pieces: Vec<(usize, Option<usize>, bool, i64)>, old_style: &[(i64, E)]) -> (Vec<E>, Vec<E>) {
    let sheets: Vec<_> = old_style.iter().map(|(_, r)| r.path(&["StyleSheet", "StyleSheetData"])).collect();
    let sheets = affordable(&sheets, pieces.iter().map(|p| p.1));
    let mut sruns = Vec::new();
    let mut slens = Vec::new();
    for (di, old, starts_model_run, len) in pieces {
        let (Some(data), old) = (datas.get(di), old.and_then(|i| sheets.get(i)).and_then(Option::as_ref)) else { continue };
        let run = E::Dict(vec![("StyleSheet".into(), E::Dict(vec![("StyleSheetData".into(), over(old, data.clone(), &OPENTYPE_KEYS.map(|(key, _)| key)))]))]);
        match (sruns.last(), slens.last_mut()) {
            (Some(last), Some(E::Int(n))) if *last == run && !starts_model_run => *n += len,
            _ => {
                sruns.push(run);
                slens.push(E::Int(len));
            }
        }
    }
    (sruns, slens)
}

/// The index of the template run covering UTF-16 offset `at` (the last one past the old text's end).
fn run_index(runs: &[(i64, E)], at: i64) -> Option<usize> {
    let i = runs.partition_point(|(start, _)| *start <= at);
    (!runs.is_empty()).then(|| i.saturating_sub(1))
}

/// The template values `uses` copies (by index, one copy per output run), as many as fit the copy
/// budget: whole, else with their oversized values compacted out, else none (the output then has
/// the model's keys alone, as before the template's keys were kept).
fn affordable(values: &[Option<&E>], uses: impl Iterator<Item = Option<usize>> + Clone) -> Vec<Option<E>> {
    let fit = |vs: &[Option<E>]| all_copies_fit(uses.clone().flatten().filter_map(|i| vs.get(i).and_then(Option::as_ref)));
    let whole: Vec<Option<E>> = values.iter().map(|v| v.cloned()).collect();
    if fit(&whole) {
        return whole;
    }
    let small: Vec<Option<E>> = values.iter().map(|v| v.and_then(|v| compact(v, &[]))).collect();
    if fit(&small) {
        return small;
    }
    vec![None; values.len()]
}

/// `model` over `old`: `old`'s keys, minus `drop`, then every key of `model` (in `old`'s order
/// for keys both have). `old` that isn't a dictionary adds nothing.
fn over(old: Option<&E>, model: E, drop: &[&str]) -> E {
    let Some(E::Dict(items)) = old else { return model };
    let mut out = E::Dict(items.iter().filter(|(k, _)| !drop.contains(&k.as_str())).cloned().collect());
    if let E::Dict(model) = model {
        for (k, v) in model {
            out.set(&k, v);
        }
    }
    out
}

/// The anti-aliasing mode for EngineData's `AntiAlias` number, as Photoshop writes it: 0 None,
/// 1 Crisp, 2 Strong, 3 Smooth, 4 Sharp. Other numbers (platform modes) are left to `AntA`.
pub(super) fn engine_antialias(n: f64) -> Option<AntiAlias> {
    Some(match n as i64 {
        0 => AntiAlias::None,
        1 => AntiAlias::Crisp,
        2 => AntiAlias::Strong,
        3 => AntiAlias::Smooth,
        4 => AntiAlias::Sharp,
        _ => return None,
    })
}

/// Builds the `TySh` block for `layer`, patching its current `psd_raw` when present.
/// `ink` is the layer's rendered bounds in text space (for `bounds`/`boundingBox`). `None` when
/// the block can't be written (see [`super::write_tysh`]): the layer then has no `TySh`, as for an
/// unreadable one, and PSD export writes it as pixels with a warning.
pub fn build_tysh(layer: &TextLayer, dpi: f32, ink: Option<[f32; 4]>) -> Option<Vec<u8>> {
    let old = layer.psd_raw.as_deref().and_then(|d| parse_tysh(d));
    let template = old.as_ref().and_then(|t| engine_data(&t.text));
    let e = build_engine_data(layer, template, dpi);
    let mut text = old.as_ref().map(|t| t.text.clone()).unwrap_or_else(|| Descriptor::new("TxLr"));
    let set = |d: &mut Descriptor, key: &str, v: D| match d.items.iter_mut().find(|(k, _)| k.is(key)) {
        Some(e) => e.1 = v,
        None => d.items.push((Id::new(key), v)),
    };
    set(&mut text, "Txt ", D::Text(UnicodeString::new_nul(&layer.text.replace('\n', "\r"))));
    if text.get("textGridding").is_none() {
        set(&mut text, "textGridding", enumv("textGridding", "None"));
    }
    set(&mut text, "Ornt", enumv("Ornt", if layer.orientation == Orientation::Vertical { "Vrtc" } else { "Hrzn" }));
    set(
        &mut text,
        "AntA",
        enumv(
            "Annt",
            match layer.antialias {
                AntiAlias::None => "Anno",
                AntiAlias::Sharp => "antiAliasSharp",
                AntiAlias::Crisp => "AnCr",
                AntiAlias::Strong => "AnSt",
                AntiAlias::Smooth => "AnSm",
                AntiAlias::Windows => "antiAliasPlatformGray",
                AntiAlias::WindowsLcd => "antiAliasPlatformLCD",
            },
        ),
    );
    if text.get("TxMP").is_none() {
        set(&mut text, "TxMP", D::Boolean(false));
    }
    let area = match &layer.shape {
        TextShape::Area { path } => crate::area::path_bounds(path).map(|(x0, y0, x1, y1)| [x0 as f32, y0 as f32, x1 as f32, y1 as f32]),
        _ => None,
    };
    let [l, t, r, b] = match (&layer.shape, area, ink) {
        (&TextShape::Box { x, y, width, height }, _, _) => [x, y, x + width, y + height],
        (_, Some(a), _) => a,
        (_, _, Some(i)) => i,
        _ => [0.0; 4],
    };
    let rect = |cls: &str| {
        D::Descriptor(
            Descriptor::new(cls)
                .with("Left", D::UnitFloat { unit: *b"#Pnt", value: f64::from(l) })
                .with("Top ", D::UnitFloat { unit: *b"#Pnt", value: f64::from(t) })
                .with("Rght", D::UnitFloat { unit: *b"#Pnt", value: f64::from(r) })
                .with("Btom", D::UnitFloat { unit: *b"#Pnt", value: f64::from(b) }),
        )
    };
    set(&mut text, "bounds", rect("bounds"));
    set(&mut text, "boundingBox", rect("boundingBox"));
    set(&mut text, "EngineData", D::RawData(ed::write(&e)));
    write_dynamic(&mut text, layer.dynamic);
    let warp = match (&layer.warp, old.as_ref().and_then(|o| o.warp.clone())) {
        (Some(w), _) => Some(
            // A Cylinder has its seven values in place of the bend (measured, #28577).
            match w.values.as_slice() {
                values if values.is_empty() || !crate::warp::is_cylinder(w) => {
                    Descriptor::new("warp").with("warpStyle", enumv("warpStyle", &w.style)).with("warpValue", D::Double(f64::from(w.value)))
                }
                values => Descriptor::new("warp")
                    .with("warpStyle", enumv("warpStyle", &w.style))
                    .with("warpValues", D::List(values.iter().copied().map(D::Double).collect())),
            }
            .with("warpPerspective", D::Double(f64::from(w.horizontal_distortion)))
            .with("warpPerspectiveOther", D::Double(f64::from(w.vertical_distortion)))
            .with("warpRotate", enumv("Ornt", if w.horizontal { "Hrzn" } else { "Vrtc" })),
        ),
        (None, Some(old)) if enum_value(&old, "warpStyle").as_deref() == Some("warpNone") => Some(old),
        _ => None,
    };
    // Photoshop's trailing bounds: zeros for unwarped type, the text-space bounds when warped.
    let warped = warp.as_ref().is_some_and(|w| enum_value(w, "warpStyle").is_some_and(|s| s != "warpNone"));
    let bounds = if warped { [l, t, r, b] } else { [0.0; 4] };
    write_tysh(&TySh { transform: layer.transform, text, warp, bounds })
}

/// [`build_tysh`] for a layer whose pixels stay as they are: with the bounds of its present type data, which were measured
/// with the font the pixels show. `None` without such data.
pub fn rebuild_tysh(layer: &TextLayer, dpi: f32) -> Option<Vec<u8>> {
    let old = parse_tysh(layer.psd_raw.as_deref()?)?;
    let mut new = parse_tysh(&build_tysh(layer, dpi, None)?)?;
    for key in ["bounds", "boundingBox"] {
        let kept = old.text.items.iter().find(|(k, _)| k.is(key));
        // The new ones are empty, as nothing was measured.
        new.text.items.retain(|(k, _)| !k.is(key) || kept.is_some());
        if let (Some((_, kept)), Some((_, value))) = (kept, new.text.items.iter_mut().find(|(k, _)| k.is(key))) {
            *value = kept.clone();
        }
    }
    new.bounds = old.bounds;
    write_tysh(&new)
}

/// Writes `dynamic` as the type descriptor's `textDynamic*` keys. Keys that already read as
/// `dynamic` stay as they are (offsets and key order included), and so do malformed keys on a
/// layer without a layout; a layer whose layout was turned off keeps only
/// `textDynamicMagicPath = false`.
fn write_dynamic(text: &mut Descriptor, dynamic: Option<DynamicText>) {
    let dynamic = dynamic.map(DynamicText::normalized);
    let read = dynamic_text(text);
    if read == dynamic {
        return;
    }
    let items = match dynamic {
        Some(d) => dynamic_items(text, d, read.map(|r| r.layout) == Some(d.layout)),
        None => vec![(Id::new("textDynamicMagicPath"), D::Boolean(false))],
    };
    text.items.retain(|(k, _)| !k.as_bytes().starts_with(DYNAMIC_PREFIX.as_bytes()));
    text.items.extend(items);
}

/// The `textDynamic*` keys of `d`, in the order the reference application writes them. The path
/// offsets come from `old` when it has the same layout (`same_layout`), else 0 and the end
/// offset a new conversion gets.
fn dynamic_items(old: &Descriptor, d: DynamicText, same_layout: bool) -> Vec<(Id, D)> {
    // A value written from an f32 setting, without the f32's binary noise (0.37, not 0.370000005).
    let number = |v: f32| D::Double((f64::from(v) * 1e6).round() / 1e6);
    let key = |k: &str, v: D| (Id::new(k), v);
    let convert = DYNAMIC_LAYOUTS.iter().find(|(l, _)| *l == d.layout).map_or("textDynamicToBlockType", |(_, v)| *v);
    let mut items = vec![key("textDynamicConvert", enumv("textDynamicConvert", convert))];
    if d.layout.is_path() {
        let (alignment, to) =
            DYNAMIC_POSITIONS.iter().find(|(p, _, _)| *p == d.position).map_or(("textDynamicPathAlignmentHorizontalOrCenter", "Top"), |(_, a, t)| (*a, *t));
        let offset = |k: &str| if same_layout { old.get(k).cloned() } else { None };
        let end = if d.layout == DynamicLayout::Circle { 3.94 } else { 2.0 };
        items.extend([
            key("textDynamicPathAlignment", enumv("textDynamicPathAlignment", alignment)),
            key("textDynamicPathDirection", enumv("textDynamicPathDirection", if d.reverse { "CounterClockwise" } else { "Clockwise" })),
            key("textDynamicPathAlignTo", enumv("textDynamicPathAlignTo", to)),
            key("textDynamicPathStartOffset", offset("textDynamicPathStartOffset").unwrap_or(D::Double(0.0))),
            key("textDynamicPathEndOffset", offset("textDynamicPathEndOffset").unwrap_or(D::Double(end))),
        ]);
    } else {
        // A line gap below zero was read as zero: when the line spacing is untouched, keep what the file stores.
        let kept = old
            .get("textDynamicLineGap")
            .filter(|v| same_layout && dnum(Some(*v)).is_some_and(|g| g.is_finite() && (g as f32).max(DynamicText::LINE_SPACING_MIN) == d.line_spacing));
        items.push(key("textDynamicLineGap", kept.cloned().unwrap_or_else(|| number(d.line_spacing))));
        items.push(key("textDynamicWordGapV2", number(d.word_spacing)));
    }
    items.push(key("textDynamicMagicPath", D::Boolean(true)));
    items
}

#[cfg(test)]
mod copy_budget_tests {
    use super::{CharStyle, E, ParagraphStyle, TextLayer, td_restyled, txt2_style_runs};
    use photocraft_doc::text::{ParagraphRun, TextRun};

    /// A style edit on a layer whose template holds an oversized value still writes the layer's
    /// style (from the compacted template), rather than giving up and keeping the old runs.
    #[test]
    fn an_oversized_template_still_takes_the_new_style() {
        let style = E::Dict(vec![("1".into(), E::Real(12.0)), ("99".into(), E::String("x".repeat(1 << 20)))]);
        let base = E::Dict(vec![("0".into(), E::Dict(vec![("0".into(), E::Dict(vec![("6".into(), style)]))])), ("1".into(), E::Int(1))]);
        // 100 single-letter runs alternating sizes: 100 copies of 1 MiB are past the budget.
        let text = "ab".repeat(50);
        let runs = (0..100).map(|i| TextRun { len: 1, style: CharStyle { size_pt: if i % 2 == 0 { 30.0 } else { 40.0 }, ..Default::default() } }).collect();
        let layer = TextLayer { text, runs, ..Default::default() };
        let out = txt2_style_runs(&layer, &base, &mut Vec::new(), 72.0, false).unwrap().expect("styled runs");
        assert!(out.len() >= 100);
        assert!(out.iter().all(|r| r.path(&["0", "0", "6", "99"]).is_none()));
        let size = |r: &E| {
            r.path(&["0", "0", "6", "1"]).and_then(|v| match v {
                E::Real(f) => Some(*f),
                E::Int(i) => Some(*i as f64),
                _ => None,
            })
        };
        assert_eq!(size(&out[0]), Some(30.0));
        assert_eq!(size(&out[1]), Some(40.0));
    }

    /// A template whose fill-colour dictionary is past the copy budget cannot be restyled without
    /// losing the colour: refused, not written colourless.
    #[test]
    fn an_oversized_fill_colour_refuses_the_restyle() {
        let paint = E::Dict(vec![("0".into(), E::Dict(vec![("99".into(), E::String("x".repeat(1 << 20)))]))]);
        let style = E::Dict(vec![("1".into(), E::Real(12.0)), ("53".into(), paint)]);
        let base = E::Dict(vec![("0".into(), E::Dict(vec![("0".into(), E::Dict(vec![("6".into(), style)]))])), ("1".into(), E::Int(1))]);
        let text = "ab".repeat(50);
        let runs = (0..100).map(|i| TextRun { len: 1, style: CharStyle { size_pt: if i % 2 == 0 { 30.0 } else { 40.0 }, ..Default::default() } }).collect();
        let layer = TextLayer { text, runs, ..Default::default() };
        assert_eq!(txt2_style_runs(&layer, &base, &mut Vec::new(), 72.0, false), Err(super::Txt2Error::FillColourDropped));
    }

    /// A paragraph run holding an oversized value, split for paragraphs whose settings differ, is
    /// copied compacted: every paragraph keeps its own settings, none takes another's.
    #[test]
    fn an_oversized_paragraph_run_still_takes_each_paragraphs_settings() {
        let props = E::Dict(vec![("9".into(), E::Bool(false)), ("99".into(), E::String("x".repeat(1 << 20)))]);
        let data = E::Dict(vec![("0".into(), E::String(String::new())), ("5".into(), props)]);
        let run = E::Dict(vec![("0".into(), E::Dict(vec![("0".into(), data)])), ("1".into(), E::Int(200))]);
        let mut model = E::Dict(vec![("5".into(), E::Dict(vec![("0".into(), E::Array(vec![run]))]))]);
        // 100 paragraphs alternating Hyphenate: 100 copies of 1 MiB are past the budget.
        let paragraphs = (0..100).map(|i| ParagraphRun { len: 2, style: ParagraphStyle { hyphenate: i % 2 == 0, ..Default::default() } }).collect();
        let layer = TextLayer { text: "a\n".repeat(100), paragraphs, ..Default::default() };
        super::set_txt2_hyphenation(&mut model, &layer).expect("the run is compacted");
        let Some(E::Array(runs)) = model.path(&["5", "0"]) else { panic!("paragraph runs") };
        assert_eq!(runs.len(), 100);
        for (i, r) in runs.iter().enumerate() {
            assert_eq!(r.path(&["0", "0", "5", "9"]).and_then(E::as_bool), Some(i % 2 == 0), "paragraph {i}");
            assert!(r.path(&["0", "0", "5", "99"]).is_none());
        }
    }

    /// The legacy `TextObjects` copy: an oversized fill-colour dictionary is not compacted away, so
    /// the entry is left with the colour the file has instead of a colourless restyle.
    #[test]
    fn an_oversized_legacy_fill_colour_keeps_the_entry() {
        let colour = E::Dict(vec![("Color".into(), E::Dict(vec![("Pad".into(), E::String("x".repeat(1 << 20)))]))]);
        let features = E::Dict(vec![("FillColor".into(), colour)]);
        let run = E::Dict(vec![("RunData".into(), E::Dict(vec![("StyleSheet".into(), E::Dict(vec![("Features".into(), features)]))]))]);
        let entry = E::Dict(vec![("Model".into(), E::Dict(vec![("StyleRun".into(), E::Dict(vec![("RunArray".into(), E::Array(vec![run]))]))]))]);
        let text = "ab".repeat(50);
        let runs = (0..100).map(|i| TextRun { len: 1, style: CharStyle { size_pt: if i % 2 == 0 { 30.0 } else { 40.0 }, ..Default::default() } }).collect();
        let layer = TextLayer { text, runs, ..Default::default() };
        assert_eq!(td_restyled(&entry, &layer, &mut Vec::new(), 72.0), None);
    }
}
